//! The demo's storage: a fixed tree of small text files, no server. What is uploaded is read and dropped (the demo would be
//! a file host for anyone otherwise); its link works, and gives a text that says so.

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use sqlx::SqlitePool;

use super::dav::{DavError, Entry};
use axum::http::StatusCode;

/// Path and text of each file; the folders are those they are in.
const FILES: &[(&str, &str)] = &[
    (
        "Documents/Offer Acme Corp.txt",
        "Offer for Acme Corp\n\nWebsite relaunch, 12 days.\n",
    ),
    (
        "Documents/Contracts/Lease 2026.txt",
        "Lease agreement\n\nValid from 1 January 2026.\n",
    ),
    (
        "Documents/Contracts/Insurance.txt",
        "Insurance policy\n\nNo. 4711-08\n",
    ),
    (
        "Photos/Lake Garda/List of photos.txt",
        "01 Harbour\n02 Monte Baldo\n03 Ferry\n",
    ),
    (
        "Meeting notes.txt",
        "Board meeting\n\n1. Budget\n2. Hiring\n",
    ),
];

/// 1 October 2026
const MODIFIED: i64 = 1_790_812_800;

pub(super) fn list(path: &[String]) -> Result<Vec<Entry>, DavError> {
    let mut entries: Vec<Entry> = Vec::new();
    for (file, text) in FILES {
        let segments: Vec<&str> = file.split('/').collect();
        if segments.len() <= path.len() || !path.iter().zip(&segments).all(|(a, b)| a == b) {
            continue;
        }
        let name = segments[path.len()];
        let folder = segments.len() > path.len() + 1;
        if !entries.iter().any(|e| e.name == name) {
            entries.push(Entry {
                name: name.to_owned(),
                folder,
                size: (!folder).then_some(text.len() as u64),
                modified: Some(MODIFIED),
            });
        }
    }
    if entries.is_empty() && !path.is_empty() {
        return Err(DavError::Status(StatusCode::NOT_FOUND));
    }
    Ok(entries)
}

pub(super) fn file(path: &[String]) -> Result<Bytes, DavError> {
    let path = path.join("/");
    FILES
        .iter()
        .find(|(file, _)| *file == path)
        .map(|(_, text)| Bytes::from_static(text.as_bytes()))
        .ok_or(DavError::Status(StatusCode::NOT_FOUND))
}

/// What the link of a file "uploaded" gives.
pub(super) const DOWNLOAD: &str =
    "This is Caley's demo: files sent as links are not kept, so there is only this text.\n";

pub(super) async fn drain<S, E>(size: u64, body: S) -> Result<(), DavError>
where
    S: Stream<Item = Result<Bytes, E>> + Send,
{
    let mut body = std::pin::pin!(body);
    let mut read = 0;
    while let Some(piece) = body.next().await {
        read += piece
            .map_err(|_| DavError::Failed("the upload broke off".into()))?
            .len() as u64;
    }
    if read == size {
        Ok(())
    } else {
        Err(DavError::Failed("the upload broke off".into()))
    }
}

pub(crate) async fn seed(
    pool: &SqlitePool,
    storage_id: &str,
    user_id: &str,
    key: &[u8; 32],
) -> anyhow::Result<()> {
    let secret = |text: &str| crate::crypto::encrypt(text, key);
    sqlx::query(
        "INSERT INTO storages (storage_id, user_id, display_name, base_url, username, password, link_folder, created_at)
         VALUES (?, ?, 'Cloud', ?, ?, ?, 'Mail attachments', ?)
         ON CONFLICT (storage_id) DO UPDATE SET base_url = excluded.base_url, username = excluded.username,
            password = excluded.password",
    )
    .bind(storage_id)
    .bind(user_id)
    .bind(secret("https://cloud.demo.example/dav/")?)
    .bind(secret("demo")?)
    .bind(secret("demo")?)
    .bind(super::now())
    .execute(pool)
    .await?;
    Ok(())
}
