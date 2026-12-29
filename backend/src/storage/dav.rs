//! The WebDAV client of a file storage: listing a folder, reading a file, and writing one as it comes in. Its
//! credentials go to the storage's own server only, as a CalDAV account's do (`caldav/pin.rs`), on addresses
//! `ServerPolicy` allows. Paths are segments below the storage's URL (`parse_path`), never a URL from a request.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use quick_xml::events::Event;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Client, Method, Response};
use url::Url;

use crate::caldav::pin;
use crate::public_net::{ServerPolicy, read_text_limited, refusal};

/// A folder listing read.
const MAX_LISTING_BYTES: usize = 32 << 20;
/// Entries of a folder shown; what comes after is left out.
const MAX_ENTRIES: usize = 10_000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Waiting for the next bytes of an answer.
const READ_TIMEOUT: Duration = Duration::from_secs(120);
/// An upload on which nothing moves: the storage may take long to put a large file away once it has all of it.
const UPLOAD_STALLED: Duration = Duration::from_secs(20 * 60);

/// Why a storage did not do what was asked.
#[derive(Debug)]
pub(crate) enum DavError {
    /// what the storage answered
    Status(StatusCode),
    /// no answer, one that could not be read, or a server `ServerPolicy` does not allow: for the user as it is
    Failed(String),
}

impl std::fmt::Display for DavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DavError::Status(status) => write!(f, "the storage answered {status}"),
            DavError::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for DavError {}

impl From<anyhow::Error> for DavError {
    fn from(e: anyhow::Error) -> Self {
        DavError::Failed(e.to_string())
    }
}

impl DavError {
    pub(crate) fn is_missing(&self) -> bool {
        matches!(
            self,
            DavError::Status(StatusCode::NOT_FOUND | StatusCode::GONE)
        )
    }
}

/// A file or folder of a listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: Option<u64>,
    /// when it was changed last, in seconds
    pub modified: Option<i64>,
}

/// The segments of a path below a storage's URL (`Library/Folder`, '' its root); `None` for one that could mean
/// anything else than a file or folder below it.
pub(crate) fn parse_path(path: &str) -> Option<Vec<String>> {
    let segments: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let fine = path.len() <= 4096
        && segments.iter().all(|s| {
            s != "." && s != ".." && !s.contains('\\') && !s.chars().any(char::is_control)
        });
    fine.then_some(segments)
}

pub(crate) struct Dav {
    client: Client,
    /// without a limit on waiting for the answer, which comes only after the whole file (`put` has its own)
    uploads: Client,
    base: Url,
    username: String,
    password: String,
    servers: ServerPolicy,
}

impl Dav {
    pub(crate) fn new(
        base_url: &str,
        username: &str,
        password: &str,
        servers: &ServerPolicy,
    ) -> Result<Self, DavError> {
        let base = Url::parse(base_url.trim())
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
            .filter(|u| u.query().is_none() && u.fragment().is_none())
            .ok_or_else(|| DavError::Failed("not a web address".into()))?;
        // redirects are followed by `send`, on the storage's own server
        let builder = || {
            Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .dns_resolver(servers.resolver())
                .user_agent(crate::version::USER_AGENT)
                .use_preconfigured_tls(crate::imap_client::tls_config())
                .redirect(reqwest::redirect::Policy::none())
        };
        let failed = |e: reqwest::Error| DavError::Failed(e.to_string());
        Ok(Self {
            client: builder()
                .read_timeout(READ_TIMEOUT)
                .build()
                .map_err(failed)?,
            uploads: builder().build().map_err(failed)?,
            base,
            username: username.to_owned(),
            password: password.to_owned(),
            servers: servers.clone(),
        })
    }

    /// The address of `path`; a folder's ends in `/`, which servers redirect to otherwise.
    fn url(&self, path: &[String], folder: bool) -> Url {
        let mut url = self.base.clone();
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty().extend(path);
            if folder {
                segments.push("");
            }
        }
        url
    }

    /// Sends a request without a body or with a small one, following redirects on the storage's own server only.
    async fn send(
        &self,
        method: &str,
        mut url: Url,
        headers: HeaderMap,
        body: &'static str,
    ) -> Result<(Url, Response), DavError> {
        let method = Method::from_bytes(method.as_bytes()).expect("a method's name");
        for _ in 0..5 {
            self.check(&url).await?;
            let response = self
                .client
                .request(method.clone(), url.clone())
                .headers(headers.clone())
                .basic_auth(&self.username, Some(&self.password))
                .body(body)
                .send()
                .await
                .map_err(request_failed)?;
            if !response.status().is_redirection() || response.status() == StatusCode::NOT_MODIFIED
            {
                return Ok((url, response));
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|l| l.to_str().ok())
                .ok_or(DavError::Status(response.status()))?;
            url = pin::redirect_target(
                &url,
                location,
                std::slice::from_ref(&self.base),
                "the storage",
            )?;
        }
        Err(DavError::Failed("too many redirects".into()))
    }

    async fn check(&self, url: &Url) -> Result<(), DavError> {
        self.servers
            .check_before_request(url)
            .await
            .map_err(|e| DavError::Failed(e.to_string()))
    }

    async fn propfind(
        &self,
        path: &[String],
        folder: bool,
        depth: &'static str,
    ) -> Result<(Url, Vec<Found>), DavError> {
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("depth"),
            HeaderValue::from_static(depth),
        );
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml"));
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:"><prop><resourcetype/><getcontentlength/><getlastmodified/></prop></propfind>"#;
        let (url, response) = self
            .send("PROPFIND", self.url(path, folder), headers, body)
            .await?;
        match response.status().as_u16() {
            207 => {}
            // an ordinary web page: no WebDAV here
            200..300 => return Err(DavError::Status(StatusCode::METHOD_NOT_ALLOWED)),
            _ => return Err(DavError::Status(response.status())),
        }
        let xml = read_text_limited(response, MAX_LISTING_BYTES).await?;
        Ok((url, parse_multistatus(&xml)?))
    }

    /// The storage's URL as its server has it (a redirect to https, say), once it has answered a listing of its root:
    /// what is kept, since an upload cannot follow a redirect.
    pub(crate) async fn connect(&self) -> Result<Url, DavError> {
        let (url, _) = self.propfind(&[], true, "1").await?;
        Ok(url)
    }

    /// What is in a folder, unsorted.
    pub(crate) async fn list(&self, path: &[String]) -> Result<Vec<Entry>, DavError> {
        let (url, found) = self.propfind(path, true, "1").await?;
        let own = decoded_path(&url);
        Ok(found
            .into_iter()
            .filter_map(|f| {
                let at = decoded_path(&url.join(&f.href).ok()?);
                // the folder itself is listed too, and nothing else than what is directly in it counts
                let name = at
                    .strip_prefix(own.as_slice())
                    .and_then(|rest| match rest {
                        [name] => Some(name.clone()),
                        _ => None,
                    })?;
                // (a name `parse_path` would refuse could not be asked for)
                (parse_path(&name)?.len() == 1).then_some(Entry {
                    name,
                    folder: f.folder,
                    size: f.size,
                    modified: f.modified,
                })
            })
            .take(MAX_ENTRIES)
            .collect())
    }

    /// Whether `path` is a folder, and a file's size.
    pub(crate) async fn stat(&self, path: &[String]) -> Result<(bool, Option<u64>), DavError> {
        let (_, found) = self.propfind(path, false, "0").await?;
        found
            .first()
            .map(|f| (f.folder, f.size))
            .ok_or_else(|| DavError::Failed("the storage's answer names nothing".into()))
    }

    /// Makes the folders of `path` that are not there.
    pub(crate) async fn ensure_folder(&self, path: &[String]) -> Result<(), DavError> {
        for depth in 1..=path.len() {
            let folder = &path[..depth];
            match self.stat(folder).await {
                Ok((true, _)) => continue,
                Ok((false, _)) => {
                    return Err(DavError::Failed(format!(
                        "{} is a file, not a folder",
                        folder.join("/")
                    )));
                }
                Err(e) if e.is_missing() => self.make_folder(folder).await?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    pub(crate) async fn make_folder(&self, path: &[String]) -> Result<(), DavError> {
        let (_, response) = self
            .send("MKCOL", self.url(path, true), HeaderMap::new(), "")
            .await?;
        succeeded(&response)
    }

    /// A file, or the part of it a `Range` names; the answer as it is, its body not read.
    pub(crate) async fn get(
        &self,
        path: &[String],
        range: Option<&HeaderValue>,
    ) -> Result<Response, DavError> {
        let mut headers = HeaderMap::new();
        // the bytes as they are stored: their length is what the reader is told
        headers.insert(
            reqwest::header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
        if let Some(range) = range {
            headers.insert(reqwest::header::RANGE, range.clone());
        }
        let (_, response) = self.send("GET", self.url(path, false), headers, "").await?;
        match response.status() {
            StatusCode::OK | StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE => {
                Ok(response)
            }
            status => Err(DavError::Status(status)),
        }
    }

    /// Writes a new file of `size` bytes as they come in, none of it kept here, and checks what arrived.
    pub(crate) async fn put<S, E>(
        &self,
        path: &[String],
        size: u64,
        body: S,
    ) -> Result<(), DavError>
    where
        S: Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: Into<Box<dyn std::error::Error + Send + Sync>> + 'static,
    {
        let url = self.url(path, false);
        self.check(&url).await?;
        let started = Instant::now();
        let moved = Arc::new(AtomicU64::new(0));
        let mark = Arc::clone(&moved);
        let body = body.inspect(move |_| {
            mark.store(started.elapsed().as_secs(), Ordering::Relaxed);
        });
        let request = self
            .uploads
            .put(url)
            .basic_auth(&self.username, Some(&self.password))
            .header(CONTENT_TYPE, "application/octet-stream")
            // said here, since a stream's length is not known: many servers take no body without one
            .header(CONTENT_LENGTH, size)
            .body(reqwest::Body::wrap_stream(body))
            .send();
        let stalled = async {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                let still = started
                    .elapsed()
                    .as_secs()
                    .saturating_sub(moved.load(Ordering::Relaxed));
                if still > UPLOAD_STALLED.as_secs() {
                    break;
                }
            }
        };
        let response = tokio::select! {
            response = request => response.map_err(request_failed)?,
            () = stalled => return Err(DavError::Failed("the upload stopped moving".into())),
        };
        succeeded(&response)?;
        match self.stat(path).await? {
            (false, Some(stored)) if stored != size => Err(DavError::Failed(format!(
                "the storage kept {stored} of {size} bytes"
            ))),
            _ => Ok(()),
        }
    }

    /// Deletes a file or a folder with what is in it; one that is gone is fine.
    pub(crate) async fn delete(&self, path: &[String], folder: bool) -> Result<(), DavError> {
        // (the storage's root is never what is meant)
        if path.is_empty() {
            return Err(DavError::Failed("nothing named to delete".into()));
        }
        let (_, response) = self
            .send("DELETE", self.url(path, folder), HeaderMap::new(), "")
            .await?;
        match succeeded(&response) {
            Err(e) if e.is_missing() => Ok(()),
            other => other,
        }
    }
}

fn succeeded(response: &Response) -> Result<(), DavError> {
    // (207: a DELETE that left something)
    if response.status().is_success() && response.status().as_u16() != 207 {
        Ok(())
    } else {
        Err(DavError::Status(response.status()))
    }
}

/// A request that got no answer; the policy's refusal in its own words, which say what to set.
fn request_failed(e: reqwest::Error) -> DavError {
    DavError::Failed(match refusal(&e) {
        Some(refused) => refused.to_string(),
        None if e.is_timeout() => "the storage did not answer in time".into(),
        // (without its URL, which reqwest's own words would hold)
        None => format!("the storage cannot be reached: {}", e.without_url()),
    })
}

/// A URL's path as decoded segments, a trailing `/` aside.
fn decoded_path(url: &Url) -> Vec<String> {
    url.path_segments()
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .map(|s| {
            percent_encoding::percent_decode_str(s)
                .decode_utf8_lossy()
                .into_owned()
        })
        .collect()
}

/// One `response` of a multistatus.
#[derive(Default)]
struct Found {
    href: String,
    folder: bool,
    size: Option<u64>,
    modified: Option<i64>,
}

fn parse_multistatus(xml: &str) -> Result<Vec<Found>, DavError> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut found = Vec::new();
    let mut current: Option<Found> = None;
    let mut text = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                text.clear();
                match e.local_name().as_ref() {
                    "response" => current = Some(Found::default()),
                    "collection" => {
                        if let Some(f) = &mut current {
                            f.folder = true;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "collection" => {
                if let Some(f) = &mut current {
                    f.folder = true;
                }
            }
            Ok(Event::Text(t)) => text.push_str(&t),
            Ok(Event::CData(t)) => text.push_str(&t),
            Ok(Event::GeneralRef(r)) => text.push_str(&crate::xml_util::resolve_ref(&r)),
            Ok(Event::End(e)) => {
                let value = text.trim();
                match (e.local_name().as_ref(), &mut current) {
                    ("response", _) => found.extend(current.take()),
                    ("href", Some(f)) if f.href.is_empty() => f.href = value.to_owned(),
                    ("getcontentlength", Some(f)) => f.size = value.parse().ok().or(f.size),
                    ("getlastmodified", Some(f)) => {
                        f.modified = chrono::DateTime::parse_from_rfc2822(value)
                            .ok()
                            .map(|d| d.timestamp())
                            .or(f.modified);
                    }
                    _ => {}
                }
                text.clear();
            }
            Ok(Event::Eof) => return Ok(found),
            Ok(_) => {}
            Err(e) => {
                return Err(DavError::Failed(format!(
                    "the storage's answer is no WebDAV: {e}"
                )));
            }
        }
    }
}
