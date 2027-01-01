//! A cached message's source (its `.eml.zst`), read for the handlers that need all of it: the raw message, its
//! attachments and inline images. One mail can make that work large (tens of MB to decompress and parse, and a
//! page asks once per inline image), and the process is shared by every user, so:
//! - it runs on the blocking pool, never on the async workers, at most `JOBS` at a time across the process (a
//!   burst of requests waits its turn instead of multiplying the memory);
//! - nothing decompresses past `MAX_EML_BYTES`;
//! - the last messages read stay decompressed for `CACHE_TTL`, at most `CACHE_BYTES` in all, so the requests of
//!   one opened mail (its images, the Range requests of its cut parts) decompress it once.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::Semaphore;

/// The most a cached message may decompress to. It must not be below the largest message the sync stores (none
/// is larger than its server allows; the sync's own cap on a downloaded message is below this), or such a
/// message could no longer be read.
pub(crate) const MAX_EML_BYTES: u64 = 256 << 20;

/// How many sources are read (decompressed, then parsed by the caller) at once, across the process. Each may hold
/// up to `MAX_EML_BYTES` decompressed besides its compressed bytes and what the caller makes of it.
const JOBS: usize = 2;

/// How many decompressed bytes the cache keeps in all: one message of any size the sync stores fits.
const CACHE_BYTES: usize = MAX_EML_BYTES as usize;

/// How long a decompressed message stays cached: long enough for a page to load its images.
const CACHE_TTL: Duration = Duration::from_secs(30);

static RUNNING: Semaphore = Semaphore::const_new(JOBS);

#[derive(Debug)]
pub(crate) enum SourceError {
    /// no cached source at that path
    Missing,
    /// the file could not be read
    Read(std::io::Error),
    /// not zstd, or corrupt
    Decompress(std::io::Error),
    /// it decompresses to more than the cap
    TooLarge,
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(f, "no cached source"),
            Self::Read(e) => write!(f, "read: {e}"),
            Self::Decompress(e) => write!(f, "decompress: {e}"),
            Self::TooLarge => write!(f, "decompresses to more than {MAX_EML_BYTES} bytes"),
        }
    }
}

/// `compressed` decompressed, unless that is more than `cap` bytes: decoding stops there, so no more than
/// `cap + 1` bytes are ever held.
pub(crate) fn decompress_capped(compressed: &[u8], cap: u64) -> Result<Vec<u8>, SourceError> {
    let mut out = Vec::new();
    zstd::stream::read::Decoder::new(compressed)
        .map_err(SourceError::Decompress)?
        .take(cap + 1)
        .read_to_end(&mut out)
        .map_err(SourceError::Decompress)?;
    if out.len() as u64 > cap {
        return Err(SourceError::TooLarge);
    }
    Ok(out)
}

/// Runs `f` over the decompressed source at `path` on the blocking pool, `JOBS` at a time.
pub(crate) async fn with_source<T: Send + 'static>(
    path: PathBuf,
    f: impl FnOnce(&[u8]) -> T + Send + 'static,
) -> Result<T, SourceError> {
    // never closed, so acquiring cannot fail
    let permit = RUNNING
        .acquire()
        .await
        .map_err(|e| SourceError::Read(std::io::Error::other(e)))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let raw = load(&path, MAX_EML_BYTES)?;
        Ok(f(&raw))
    })
    .await
    .map_err(|e| SourceError::Read(std::io::Error::other(e)))?
}

/// As `with_source`, past the cache: for work through many messages, which would push out the one being read.
pub(crate) async fn with_source_once<T: Send + 'static>(
    path: PathBuf,
    f: impl FnOnce(&[u8]) -> T + Send + 'static,
) -> Result<T, SourceError> {
    let permit = RUNNING
        .acquire()
        .await
        .map_err(|e| SourceError::Read(std::io::Error::other(e)))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let compressed = std::fs::read(&path).map_err(read_error)?;
        Ok(f(&decompress_capped(&compressed, MAX_EML_BYTES)?))
    })
    .await
    .map_err(|e| SourceError::Read(std::io::Error::other(e)))?
}

/// The file a cache entry was read from: a source rewritten (a message stored again under its UID) is another.
#[derive(PartialEq, Eq)]
struct FileId {
    path: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
}

struct Entry {
    file: FileId,
    raw: Arc<Vec<u8>>,
    used: Instant,
}

/// The cached sources, the most recently used last. Keyed by path, which names the account: the handlers reach a
/// path only through the user's own account.
static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());

fn load(path: &Path, cap: u64) -> Result<Arc<Vec<u8>>, SourceError> {
    let meta = std::fs::metadata(path).map_err(read_error)?;
    let file = FileId {
        path: path.to_owned(),
        len: meta.len(),
        modified: meta.modified().ok(),
    };
    let now = Instant::now();
    {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|e| now.duration_since(e.used) < CACHE_TTL);
        if let Some(i) = cache.iter().position(|e| e.file == file) {
            let mut entry = cache.remove(i);
            entry.used = now;
            let raw = entry.raw.clone();
            cache.push(entry);
            return Ok(raw);
        }
    }
    let compressed = std::fs::read(path).map_err(read_error)?;
    let raw = Arc::new(decompress_capped(&compressed, cap)?);
    drop(compressed);
    if raw.len() <= CACHE_BYTES {
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.retain(|e| e.file.path != file.path);
        let mut total: usize = cache.iter().map(|e| e.raw.len()).sum::<usize>() + raw.len();
        while total > CACHE_BYTES && !cache.is_empty() {
            total -= cache.remove(0).raw.len();
        }
        cache.push(Entry {
            file,
            raw: raw.clone(),
            used: now,
        });
    }
    Ok(raw)
}

fn read_error(e: std::io::Error) -> SourceError {
    if e.kind() == std::io::ErrorKind::NotFound {
        SourceError::Missing
    } else {
        SourceError::Read(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompression_stops_at_the_cap() {
        let cap = 1 << 20;
        let fits = zstd::encode_all(vec![b'a'; cap].as_slice(), 3).unwrap();
        assert_eq!(decompress_capped(&fits, cap as u64).unwrap().len(), cap);
        // a few KB compressed, 64 MiB decompressed: refused once the cap is passed, never held whole
        let bomb = zstd::encode_all(vec![0u8; 64 << 20].as_slice(), 19).unwrap();
        assert!(bomb.len() < 64 << 10);
        assert!(matches!(
            decompress_capped(&bomb, cap as u64),
            Err(SourceError::TooLarge)
        ));
        assert!(matches!(
            decompress_capped(b"not zstd", cap as u64),
            Err(SourceError::Decompress(_))
        ));
    }

    #[tokio::test]
    async fn a_rewritten_source_is_read_again() {
        let dir = std::env::temp_dir().join(format!("caley-source-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("1.eml.zst");
        let read = |path: &PathBuf| with_source(path.clone(), |raw| raw.to_vec());

        assert!(matches!(read(&path).await, Err(SourceError::Missing)));
        std::fs::write(&path, zstd::encode_all(&b"first"[..], 3).unwrap()).unwrap();
        assert_eq!(read(&path).await.unwrap(), b"first");
        assert_eq!(read(&path).await.unwrap(), b"first");
        std::fs::write(&path, zstd::encode_all(&b"the second"[..], 3).unwrap()).unwrap();
        assert_eq!(read(&path).await.unwrap(), b"the second");
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(read(&path).await, Err(SourceError::Missing)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
