use anyhow::{Context, bail};
use chrono::Utc;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{Client, Method};
use tokio::sync::OnceCell;
use url::Url;
use uuid::Uuid;

use crate::public_net::{ServerPolicy, read_text_limited, refusal};
use crate::version;

pub(crate) mod generation;
pub(crate) mod itip;
pub(crate) mod parsing;
pub(crate) mod pin;
pub mod tasks;
pub mod types;
pub(crate) mod windows_tz;

#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod pin_tests;

pub use generation::{
    StartForm, add_exdate, add_recurrence_override, generate_ical_event, generate_new_uid,
    master_start_form, split_vcalendar_into_events, update_vcalendar_event,
};
pub use parsing::preview_events_from_raw_ical;
pub(crate) use parsing::{extract_ctag_and_token, extract_hrefs, unescape_ical_text};

pub use types::{Alarm, Attendee, Calendar, Event, PartStat, RecurrenceInfo, SyncResult};

/// The resource name (one path segment, without extension) Caley gives a new calendar object or
/// contact: its UID when that is a conservative name (letters, digits, `-`, `_`, `@`, `.` not first, at
/// most 128), else the SHA-256 of the UID in hex. A UID from a file or an invite cannot name another
/// path (`..`, `/`, `?`, `#`, `%`); the same UID always names the same resource. The UID inside the
/// object stays as it is.
pub fn resource_name(uid: &str) -> String {
    let plain = !uid.is_empty()
        && uid.len() <= 128
        && !uid.starts_with('.')
        && uid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'@' | b'.'));
    if plain {
        uid.to_owned()
    } else {
        use sha2::{Digest, Sha256};
        Sha256::digest(uid.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

/// Where a new calendar object with `uid` goes in `calendar_href` (an existing one keeps the href the
/// server gave it: `cached_events.href`).
pub fn new_event_href(calendar_href: &str, uid: &str) -> String {
    format!(
        "{}/{}.ics",
        calendar_href.trim_end_matches('/'),
        resource_name(uid)
    )
}

/// URL path segment for a new calendar: the lowercased name with non-alphanumerics
/// replaced by `-`, plus a random suffix so repeated names don't collide.
fn calendar_slug(name: &str) -> String {
    let raw_slug: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let raw_slug = raw_slug.trim_matches('-').to_string();
    let suffix = &Uuid::new_v4().to_string()[..8];
    if raw_slug.is_empty() {
        suffix.to_string()
    } else {
        format!("{raw_slug}-{suffix}")
    }
}

/// `s` as XML character data: `&`, `<` and `>` escaped (`&` first).
fn xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The answer of a DAV server that refused a request.
#[derive(Debug)]
pub(crate) struct Answered {
    pub what: &'static str,
    pub status: reqwest::StatusCode,
}

impl std::fmt::Display for Answered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} returned {}", self.what, self.status)
    }
}

impl std::error::Error for Answered {}

/// The components a new calendar collection takes (its `supported-calendar-component-set`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Components {
    pub events: bool,
    pub tasks: bool,
}

impl Components {
    /// VEVENT only: a calendar.
    pub const EVENTS: Components = Components {
        events: true,
        tasks: false,
    };
    /// VTODO only: a task list.
    pub const TASKS: Components = Components {
        events: false,
        tasks: true,
    };
    /// both (a collection that names no component set)
    pub const BOTH: Components = Components {
        events: true,
        tasks: true,
    };
}

/// The `<C:comp>` lines of a MKCALENDAR body (VEVENT when `components` names neither).
fn mkcalendar_comps(components: Components) -> String {
    let components = if components.events || components.tasks {
        components
    } else {
        Components::EVENTS
    };
    [(components.events, "VEVENT"), (components.tasks, "VTODO")]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, comp)| format!("        <C:comp name=\"{comp}\"/>\n"))
        .collect()
}

/// What a PUT may overwrite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precondition<'a> {
    /// anything (no condition)
    Any,
    /// nothing: a new object (`If-None-Match: *`)
    New,
    /// the object with this ETag (as stored: without its quotes; `If-Match`)
    Matches(&'a str),
}

impl<'a> Precondition<'a> {
    /// `Matches` a stored ETag; `Any` without one or for a weak one (`W/…`, which `If-Match` never matches).
    pub fn matching(etag: Option<&'a str>) -> Self {
        match etag.map(str::trim) {
            Some(e) if !e.is_empty() && !e.starts_with("W/") => Precondition::Matches(e),
            _ => Precondition::Any,
        }
    }

    pub(crate) fn add_to(self, headers: &mut HeaderMap) {
        let (name, value) = match self {
            Precondition::Any => return,
            Precondition::New => (reqwest::header::IF_NONE_MATCH, "*".to_owned()),
            Precondition::Matches(etag) => (reqwest::header::IF_MATCH, format!("\"{etag}\"")),
        };
        if let Ok(value) = HeaderValue::from_str(&value) {
            headers.insert(name, value);
        }
    }
}

/// The server answered 412 to a conditional write: the object changed (or appeared) since its ETag was read.
#[derive(Debug)]
pub struct PreconditionFailed;

impl std::fmt::Display for PreconditionFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the object changed on the server (412 Precondition Failed)")
    }
}

impl std::error::Error for PreconditionFailed {}

/// Whether `e` is a [`PreconditionFailed`].
pub fn is_precondition_failed(e: &anyhow::Error) -> bool {
    e.downcast_ref::<PreconditionFailed>().is_some()
}

/// A response's ETag as the cache stores them (quotes trimmed), if it has one.
fn response_etag(headers: &HeaderMap) -> Option<String> {
    headers
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().trim_matches('"').to_owned())
        .filter(|v| !v.is_empty())
}

/// What a DAV server's answers may make the process hold, and how long it may keep a request waiting: one account's
/// server must not exhaust the memory or the tasks every user shares. Limits no real server reaches.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DavLimits {
    /// an answer read
    pub max_response: usize,
    /// waiting for the next bytes of an answer
    pub read_timeout: Duration,
    /// a whole request, the answer read
    pub timeout: Duration,
}

impl DavLimits {
    pub(crate) const DEFAULT: DavLimits = DavLimits {
        // a REPORT of a large calendar or address book, embedded photos included, is tens of MB
        max_response: 128 * 1024 * 1024,
        read_timeout: Duration::from_secs(120),
        timeout: Duration::from_secs(600),
    };
}

/// An error answer's text, kept for the message.
pub(crate) const MAX_DAV_ERROR_BYTES: usize = 64 * 1024;
/// Connecting.
const DAV_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub struct CalDavClient {
    client: Client,
    base_url: String,
    username: String,
    password: String,
    /// Where the `.well-known/caldav` and `.well-known/carddav` discovery led (`pin::well_known_target`),
    /// asked once per client: the servers besides the account URL's that credentials may go to.
    well_known: Arc<[OnceCell<Option<Url>>; 2]>,
    /// where the account's server may be (`ALLOW_PRIVATE_SERVERS`): checked for every request, beneath the pin
    servers: ServerPolicy,
    /// the largest answer read (`DavLimits`)
    max_response: usize,
    pub demo_mode: bool,
}

/// The `.well-known` services a DAV account is discovered by.
#[derive(Clone, Copy)]
pub(crate) enum Service {
    CalDav,
    CardDav,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Service::CalDav => "caldav",
            Service::CardDav => "carddav",
        }
    }
}

impl CalDavClient {
    pub fn new(
        base_url: String,
        username: String,
        password: String,
        servers: &ServerPolicy,
    ) -> anyhow::Result<Self> {
        Self::with_limits(base_url, username, password, servers, DavLimits::DEFAULT)
    }

    /// `new` with other limits.
    pub(crate) fn with_limits(
        base_url: String,
        username: String,
        password: String,
        servers: &ServerPolicy,
        limits: DavLimits,
    ) -> anyhow::Result<Self> {
        // redirects are followed by `send` (the pin), names resolved to the addresses `servers` allows
        let client = Client::builder()
            .connect_timeout(DAV_CONNECT_TIMEOUT)
            .read_timeout(limits.read_timeout)
            .timeout(limits.timeout)
            .dns_resolver(servers.resolver())
            .user_agent(version::USER_AGENT)
            .use_preconfigured_tls(crate::imap_client::tls_config())
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            username,
            password,
            well_known: Arc::default(),
            servers: servers.clone(),
            max_response: limits.max_response,
            demo_mode: false,
        })
    }

    pub fn demo() -> Self {
        Self {
            client: Client::new(),
            base_url: String::new(),
            username: String::new(),
            password: String::new(),
            well_known: Arc::default(),
            servers: ServerPolicy::default(),
            max_response: DavLimits::DEFAULT.max_response,
            demo_mode: true,
        }
    }

    /// Where `service`'s `.well-known` URL led on the account's server (`pin::well_known_target`), asked
    /// once; `None` when it does not redirect (or not to a server credentials may go to).
    async fn well_known_target(&self, service: Service) -> Option<Url> {
        self.well_known[service as usize]
            .get_or_init(|| async {
                let well_known =
                    Url::parse(&format!("{}/.well-known/{}", self.base_url, service.name()))
                        .ok()?;
                self.servers.check_before_request(&well_known).await.ok()?;
                let resp = self
                    .client
                    .get(well_known.clone())
                    .basic_auth(&self.username, Some(&self.password))
                    .send()
                    .await
                    .ok()?;
                if !resp.status().is_redirection() {
                    return None;
                }
                let location = resp.headers().get(LOCATION)?.to_str().ok()?;
                pin::well_known_target(&well_known, location)
            })
            .await
            .clone()
    }

    /// Where discovery of `service` starts: where its `.well-known` URL led, else the account URL.
    pub(crate) async fn start_url_for(&self, service: Service) -> String {
        match self.well_known_target(service).await {
            Some(url) => url.as_str().trim_end_matches('/').to_string(),
            None => self.base_url.clone(),
        }
    }

    /// The servers a request to `url` may go to: the account URL's, and where the `.well-known`
    /// discovery led when `url` is not on the account URL's (asked then, once).
    async fn servers_for(&self, url: &Url) -> Vec<Url> {
        let mut servers: Vec<Url> = Url::parse(&self.base_url).into_iter().collect();
        if !servers.iter().any(|s| pin::same_server(s, url)) {
            for service in [Service::CalDav, Service::CardDav] {
                servers.extend(self.well_known_target(service).await);
            }
        }
        servers
    }

    /// Sends `method` to `url` with the account's credentials, following redirects (at most 5) on the
    /// account's servers only (`pin`): a URL or a redirect elsewhere is an error, and nothing (no
    /// credentials) is sent there.
    pub(crate) async fn send(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: Option<&str>,
        what: &str,
    ) -> anyhow::Result<reqwest::Response> {
        let mut url = Url::parse(url).with_context(|| format!("{what}: invalid URL {url:?}"))?;
        let servers = self.servers_for(&url).await;
        if !servers.iter().any(|s| pin::same_server(s, &url)) {
            bail!(
                "{what} to {}, which is not the account's server: refused",
                url.host_str().unwrap_or("?")
            );
        }
        for _ in 0..5 {
            // the address beneath the name: each URL before it is requested (the resolver checks it again when
            // connecting)
            self.servers.check_before_request(&url).await?;
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .headers(headers.clone())
                .basic_auth(&self.username, Some(&self.password));
            if let Some(body) = body {
                request = request.body(body.to_owned());
            }
            let resp = match request.send().await {
                Ok(resp) => resp,
                // the policy's refusal as it is, so that the account dialog shows it
                Err(e) => match refusal(&e) {
                    Some(refused) => return Err(refused.into()),
                    None => return Err(e).with_context(|| format!("{what} request failed")),
                },
            };
            if !resp.status().is_redirection() {
                return Ok(resp);
            }
            let Some(location) = resp.headers().get(LOCATION) else {
                bail!("{what} redirect without Location header");
            };
            let location = location.to_str()?.to_owned();
            let servers = match url.join(&location) {
                Ok(next) => self.servers_for(&next).await,
                Err(_) => servers.clone(),
            };
            url = pin::redirect_target(&url, &location, &servers, what)?;
        }
        bail!("too many redirects for {what}")
    }

    pub async fn calendars(&self) -> anyhow::Result<Vec<Calendar>> {
        if self.demo_mode {
            return Ok(vec![]);
        }
        let start_url = self.start_url().await;
        let home_sets = self.discover_calendar_home_sets(&start_url).await?;
        let mut all = Vec::new();
        for hs in &home_sets {
            if let Ok(cals) = self.find_calendars_in_home_set(hs).await {
                all.extend(cals);
            }
        }
        Ok(all)
    }

    pub async fn get_display_name(&self) -> anyhow::Result<Option<String>> {
        if self.demo_mode {
            return Ok(Some("Demo User".to_string()));
        }
        let start_url = self.start_url().await;
        let principal_body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:">
  <prop>
    <current-user-principal/>
  </prop>
</propfind>"#;
        let xml = self.propfind(&start_url, "0", principal_body).await?;
        let principal_hrefs = parsing::extract_hrefs(&xml, "current-user-principal")?;
        let Some(principal_url) = principal_hrefs
            .first()
            .and_then(|h| pin::resolve_href(&start_url, h))
        else {
            return Ok(None);
        };
        let display_body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:">
  <prop>
    <displayname/>
  </prop>
</propfind>"#;
        let display_xml = self.propfind(&principal_url, "0", display_body).await?;
        Ok(parsing::extract_text_prop(&display_xml, "displayname"))
    }

    async fn start_url(&self) -> String {
        self.start_url_for(Service::CalDav).await
    }

    async fn discover_calendar_home_sets(&self, start_url: &str) -> anyhow::Result<Vec<String>> {
        let principal_body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:">
  <prop>
    <current-user-principal/>
  </prop>
</propfind>"#;

        let xml = self.propfind(start_url, "0", principal_body).await?;

        let principal_url = match parsing::extract_hrefs(&xml, "current-user-principal") {
            Ok(hrefs) if !hrefs.is_empty() => pin::resolve_href(start_url, &hrefs[0])
                .context("the current-user-principal is not on the account's server")?,
            _ => start_url.to_owned(),
        };
        let home_body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:">
  <prop>
    <calendar-home-set xmlns="urn:ietf:params:xml:ns:caldav"/>
  </prop>
</propfind>"#;

        let home_xml = self.propfind(&principal_url, "0", home_body).await?;
        let hrefs = parsing::extract_hrefs(&home_xml, "calendar-home-set").with_context(|| {
            format!("calendar-home-set not found in response from {principal_url}")
        })?;
        let home_sets: Vec<String> = hrefs
            .iter()
            .filter_map(|h| pin::resolve_href(&principal_url, h))
            .collect();
        if home_sets.is_empty() {
            bail!("no calendar-home-set on the account's server");
        }
        Ok(home_sets)
    }

    async fn find_calendars_in_home_set(
        &self,
        home_set_url: &str,
    ) -> anyhow::Result<Vec<Calendar>> {
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:" xmlns:APPLE="http://apple.com/ns/ical/" xmlns:C="urn:ietf:params:xml:ns:caldav" xmlns:CS="http://calendarserver.org/ns/" xmlns:OC="http://owncloud.org/ns">
  <prop>
    <resourcetype/>
    <displayname/>
    <APPLE:calendar-color/>
    <C:supported-calendar-component-set/>
    <current-user-privilege-set/>
    <owner/>
    <current-user-principal/>
    <invite/>
    <CS:invite/>
    <OC:invite/>
  </prop>
</propfind>"#;

        let xml = self.propfind(home_set_url, "1", body).await?;
        parsing::parse_all_calendars(&xml, home_set_url)
    }

    pub(crate) async fn propfind(
        &self,
        url: &str,
        depth: &str,
        body: &str,
    ) -> anyhow::Result<String> {
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("depth"),
            HeaderValue::from_str(depth)?,
        );
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml"));
        let resp = self
            .send(
                Method::from_bytes(b"PROPFIND")?,
                url,
                headers,
                Some(body),
                "PROPFIND",
            )
            .await?;
        let status = resp.status();
        if !status.is_success() && status.as_u16() != 207 {
            return Err(Answered {
                what: "PROPFIND",
                status,
            }
            .into());
        }
        read_text_limited(resp, self.max_response)
            .await
            .context("failed to read PROPFIND response")
    }

    pub(crate) async fn report(&self, url: &str, body: &str) -> anyhow::Result<String> {
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("depth"),
            HeaderValue::from_static("1"),
        );
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml"));
        let resp = self
            .send(
                Method::from_bytes(b"REPORT")?,
                url,
                headers,
                Some(body),
                "REPORT",
            )
            .await?;
        let status = resp.status();
        if !status.is_success() && status.as_u16() != 207 {
            return Err(Answered {
                what: "REPORT",
                status,
            }
            .into());
        }
        read_text_limited(resp, self.max_response)
            .await
            .context("failed to read REPORT response")
    }

    /// PUTs the calendar object at `event_href` (`new_event_href`, or the href it has) under `condition`:
    /// the object's new ETag when the server says it (else `None`: the next sync reads it), or
    /// [`PreconditionFailed`] when the server answers 412.
    pub async fn put_event(
        &self,
        event_href: &str,
        ical_data: &str,
        condition: Precondition<'_>,
    ) -> anyhow::Result<Option<String>> {
        self.put_event_with(event_href, ical_data, condition, HeaderMap::new())
            .await
    }

    /// `put_event` with `extra` headers besides the content type.
    pub async fn put_event_with(
        &self,
        event_href: &str,
        ical_data: &str,
        condition: Precondition<'_>,
        extra: HeaderMap,
    ) -> anyhow::Result<Option<String>> {
        if self.demo_mode {
            return Ok(None);
        }
        let mut headers = extra;
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/calendar; charset=utf-8"),
        );
        condition.add_to(&mut headers);
        let resp = self
            .send(Method::PUT, event_href, headers, Some(ical_data), "PUT")
            .await?;
        let status = resp.status();
        if status == reqwest::StatusCode::PRECONDITION_FAILED {
            return Err(PreconditionFailed.into());
        }
        if !status.is_success() {
            let text = read_text_limited(resp, MAX_DAV_ERROR_BYTES)
                .await
                .unwrap_or_default();
            bail!("PUT returned {status}: {text}");
        }
        Ok(response_etag(resp.headers()))
    }

    /// DELETEs the calendar object at `event_href`, `If-Match` its `etag` when given (and strong):
    /// [`PreconditionFailed`] when the server answers 412.
    pub async fn delete_event(&self, event_href: &str, etag: Option<&str>) -> anyhow::Result<()> {
        if self.demo_mode {
            return Ok(());
        }
        let mut headers = HeaderMap::new();
        Precondition::matching(etag).add_to(&mut headers);
        let resp = self
            .send(Method::DELETE, event_href, headers, None, "DELETE")
            .await?;
        let status = resp.status();
        if status == reqwest::StatusCode::PRECONDITION_FAILED {
            return Err(PreconditionFailed.into());
        }
        if !status.is_success() {
            bail!("DELETE returned {status}");
        }
        Ok(())
    }

    /// Whether the server exchanges invitations and answers for its users by itself (RFC 6638 2:
    /// `calendar-auto-schedule` in the `DAV` header of the calendar); `false` when it does not say.
    pub async fn schedules_itself(&self, calendar_href: &str) -> bool {
        if self.demo_mode {
            return false;
        }
        match self
            .send(
                Method::OPTIONS,
                calendar_href,
                HeaderMap::new(),
                None,
                "OPTIONS",
            )
            .await
        {
            Ok(resp) => resp
                .headers()
                .get_all("dav")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(','))
                .any(|class| class.trim().eq_ignore_ascii_case("calendar-auto-schedule")),
            Err(e) => {
                eprintln!("OPTIONS of a calendar failed: {e}");
                false
            }
        }
    }

    pub async fn get_event(&self, event_href: &str) -> anyhow::Result<String> {
        Ok(self.get_event_tagged(event_href).await?.0)
    }

    /// `get_event` with the object's ETag, when the server sends one (quotes trimmed, as sync stores them).
    pub async fn get_event_tagged(
        &self,
        event_href: &str,
    ) -> anyhow::Result<(String, Option<String>)> {
        let resp = self
            .send(Method::GET, event_href, HeaderMap::new(), None, "GET")
            .await?;
        let status = resp.status();
        if !status.is_success() {
            bail!("GET returned {status}");
        }
        let etag = response_etag(resp.headers());
        let body = read_text_limited(resp, self.max_response)
            .await
            .context("failed to read GET response")?;
        Ok((body, etag))
    }

    /// Expand raw iCalendar text into `Event` structs for a date range.
    pub fn events_from_raw_ical(
        raw_ical: &str,
        start: chrono::NaiveDate,
        end: chrono::NaiveDate,
    ) -> Vec<Event> {
        parsing::parse_and_expand_events(raw_ical, start, end)
    }

    /// Fetch every calendar object (VEVENTs, VTODOs, …) of a calendar without a time-range filter; the event
    /// cache skips objects without a VEVENT (`db::replace_calendar_events`).
    pub async fn fetch_all_raw(
        &self,
        calendar_href: &str,
    ) -> anyhow::Result<Vec<(String, String, String)>> {
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:prop>
    <d:getetag/>
    <c:calendar-data/>
  </d:prop>
  <c:filter>
    <c:comp-filter name="VCALENDAR"/>
  </c:filter>
</c:calendar-query>"#;
        let xml = self.report(calendar_href, body).await?;
        parsing::extract_events_with_hrefs(&xml, calendar_href)
    }

    /// PROPFIND for `getctag` (Apple) and `sync-token` (RFC 6578).
    pub async fn get_ctag_and_token(
        &self,
        calendar_href: &str,
    ) -> anyhow::Result<(Option<String>, Option<String>)> {
        let body = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/">
  <d:prop>
    <cs:getctag/>
    <d:sync-token/>
  </d:prop>
</d:propfind>"#;
        let xml = self.propfind(calendar_href, "0", body).await?;
        Ok(parsing::extract_ctag_and_token(&xml))
    }

    /// RFC 6578 sync-collection REPORT.
    pub async fn sync_collection(
        &self,
        calendar_href: &str,
        sync_token: Option<&str>,
    ) -> anyhow::Result<SyncResult> {
        if self.demo_mode {
            return Ok(SyncResult {
                new_token: "demo-token".into(),
                changed: vec![],
                deleted: vec![],
            });
        }
        let token_val = sync_token.unwrap_or("");
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<d:sync-collection xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">
  <d:sync-token>{token_val}</d:sync-token>
  <d:sync-level>1</d:sync-level>
  <d:prop>
    <d:getetag/>
    <c:calendar-data/>
  </d:prop>
</d:sync-collection>"#
        );
        let xml = self.report(calendar_href, &body).await?;
        parsing::extract_sync_result(&xml, calendar_href)
    }

    /// Register a BitFire WebDAV Push subscription.
    pub async fn register_push(
        &self,
        calendar_href: &str,
        callback_url: &str,
        p256dh: &str,
        auth: &str,
    ) -> anyhow::Result<Option<i64>> {
        if self.demo_mode {
            return Ok(None);
        }
        let expires_at_default = Utc::now().timestamp() + 86400;
        let expires_str = chrono::DateTime::from_timestamp(expires_at_default, 0)
            .unwrap()
            .format("%a, %d %b %Y %H:%M:%S GMT")
            .to_string();

        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8" ?>
<push-register xmlns="https://bitfire.at/webdav-push" xmlns:D="DAV:">
  <subscription>
    <web-push-subscription>
      <push-resource>{callback_url}</push-resource>
      <content-encoding>aes128gcm</content-encoding>
      <subscription-public-key type="p256dh">{p256dh}</subscription-public-key>
      <auth-secret>{auth}</auth-secret>
    </web-push-subscription>
  </subscription>
  <trigger>
    <content-update>
      <D:depth>infinity</D:depth>
    </content-update>
  </trigger>
  <expires>{expires_str}</expires>
</push-register>"#
        );

        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/xml"));
        let resp = self
            .send(
                Method::POST,
                calendar_href,
                headers,
                Some(&body),
                "push-register POST",
            )
            .await?;

        let status = resp.status();
        if status.as_u16() == 405 || status.as_u16() == 501 || status.as_u16() == 404 {
            return Ok(None);
        }
        if status.is_client_error() {
            let body_text = read_text_limited(resp, MAX_DAV_ERROR_BYTES)
                .await
                .unwrap_or_default();
            bail!("push-register rejected ({status}): {body_text}");
        }
        if !status.is_success() && status.as_u16() != 201 {
            bail!("push-register returned {status}");
        }

        let xml = read_text_limited(resp, MAX_DAV_ERROR_BYTES)
            .await
            .unwrap_or_default();
        let expires_at = parsing::extract_push_expiry(&xml).unwrap_or(expires_at_default);
        Ok(Some(expires_at))
    }

    /// Creates a calendar collection (MKCALENDAR) for `components` in the account's first calendar home: its URL.
    pub async fn create_calendar(
        &self,
        name: &str,
        color: Option<&str>,
        components: Components,
    ) -> anyhow::Result<String> {
        if self.demo_mode {
            // Demo mode: no MKCALENDAR; the caller caches the calendar locally.
            return Ok(format!("/calendars/demo/{}/", calendar_slug(name)));
        }
        let start = self.start_url().await;
        let home_sets = self.discover_calendar_home_sets(&start).await?;
        let home = home_sets
            .into_iter()
            .next()
            .ok_or_else(|| anyhow::anyhow!("No calendar-home-set found"))?;
        let slug = calendar_slug(name);

        let calendar_url = format!("{}/{}/", home.trim_end_matches('/'), slug);

        let color_prop = color
            .map(|c| {
                format!(
                    "      <APPLE:calendar-color>{}</APPLE:calendar-color>\n",
                    xml_text(c)
                )
            })
            .unwrap_or_default();

        let escaped_name = xml_text(name);
        let comps = mkcalendar_comps(components);
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<C:mkcalendar xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"
              xmlns:APPLE="http://apple.com/ns/ical/">
  <D:set>
    <D:prop>
      <D:displayname>{escaped_name}</D:displayname>
{color_prop}      <C:supported-calendar-component-set>
{comps}      </C:supported-calendar-component-set>
    </D:prop>
  </D:set>
</C:mkcalendar>"#
        );

        let method = Method::from_bytes(b"MKCALENDAR").context("invalid method MKCALENDAR")?;
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/xml; charset=utf-8"),
        );
        let resp = self
            .send(method, &calendar_url, headers, Some(&body), "MKCALENDAR")
            .await?;

        match resp.status().as_u16() {
            200 | 201 => Ok(calendar_url),
            403 => bail!("Calendar creation forbidden — server does not allow MKCALENDAR"),
            405 => bail!("Calendar creation not supported by this server (405)"),
            s => {
                let text = read_text_limited(resp, MAX_DAV_ERROR_BYTES)
                    .await
                    .unwrap_or_default();
                bail!("MKCALENDAR returned {s}: {text}")
            }
        }
    }

    /// Renames the collection at `href` (its `displayname`) and, when given, sets its colour (Apple's
    /// `calendar-color`) with one PROPPATCH. RFC 4918 applies a PROPPATCH whole or not at all: any propstat that is not
    /// 2xx is an error.
    pub async fn update_calendar(
        &self,
        href: &str,
        name: &str,
        color: Option<&str>,
    ) -> anyhow::Result<()> {
        if self.demo_mode {
            return Ok(());
        }
        let color_prop = color
            .map(|c| {
                format!(
                    "      <APPLE:calendar-color>{}</APPLE:calendar-color>\n",
                    xml_text(c)
                )
            })
            .unwrap_or_default();
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<D:propertyupdate xmlns:D="DAV:" xmlns:APPLE="http://apple.com/ns/ical/">
  <D:set>
    <D:prop>
      <D:displayname>{}</D:displayname>
{color_prop}    </D:prop>
  </D:set>
</D:propertyupdate>"#,
            xml_text(name)
        );
        let method = Method::from_bytes(b"PROPPATCH").context("invalid method PROPPATCH")?;
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/xml; charset=utf-8"),
        );
        let resp = self
            .send(method, href, headers, Some(&body), "PROPPATCH")
            .await?;
        let status = resp.status();
        let text = read_text_limited(resp, MAX_DAV_ERROR_BYTES)
            .await
            .unwrap_or_default();
        if !status.is_success() {
            bail!("PROPPATCH returned {status}: {text}");
        }
        if let Some(refused) = parsing::failed_propstat(&text) {
            bail!("PROPPATCH refused: {refused}");
        }
        Ok(())
    }

    /// DELETEs the collection at `href` with everything in it.
    pub async fn delete_calendar(&self, href: &str) -> anyhow::Result<()> {
        if self.demo_mode {
            return Ok(());
        }
        let resp = self
            .send(Method::DELETE, href, HeaderMap::new(), None, "DELETE")
            .await?;
        let status = resp.status();
        // 404: gone already, which is what was asked for
        if status.is_success() || status == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        let text = read_text_limited(resp, MAX_DAV_ERROR_BYTES)
            .await
            .unwrap_or_default();
        bail!("DELETE returned {status}: {text}")
    }
}

#[cfg(test)]
mod demo_tests {
    use super::*;

    /// `reqwest::Client::new()` needs the rustls provider that `main` installs.
    fn demo_client() -> CalDavClient {
        let _ = rustls::crypto::ring::default_provider().install_default();
        CalDavClient::demo()
    }

    #[test]
    fn calendar_slug_sanitizes_and_suffixes() {
        let slug = calendar_slug("Side Project!");
        let (base, suffix) = slug.rsplit_once('-').unwrap();
        assert_eq!(base, "side-project");
        assert_eq!(suffix.len(), 8);
        assert_eq!(calendar_slug("!!!").len(), 8);
        assert_ne!(calendar_slug("Work"), calendar_slug("Work"));
    }

    #[tokio::test]
    async fn demo_writes_are_stubbed() {
        let client = demo_client();
        let href = client
            .create_calendar("Side Project", Some("#123456"), Components::EVENTS)
            .await
            .expect("demo create_calendar must succeed without MKCALENDAR");
        assert!(href.starts_with("/calendars/demo/side-project-"), "{href}");
        assert!(href.ends_with('/'));
        let event = new_event_href(&href, "uid-1");
        client
            .put_event(
                &event,
                "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n",
                Precondition::New,
            )
            .await
            .unwrap();
        client.delete_event(&event, Some("etag")).await.unwrap();
    }

    /// A UID names one resource in the calendar and nothing else.
    #[test]
    fn resource_names_stay_in_the_collection() {
        let cal = "https://dav.example/remote.php/dav/calendars/alice/personal/";
        assert_eq!(
            new_event_href(cal, "040000008200E00074C5B7101A82E008@example.com"),
            "https://dav.example/remote.php/dav/calendars/alice/personal/040000008200E00074C5B7101A82E008@example.com.ics"
        );
        for uid in [
            "../other/victim",
            "../../../files/alice/Documents/report.docx?",
            "x#frag",
            "%2e%2e/%2e%2e/files/alice/a.txt?",
            "..",
            ".hidden",
            "a b",
            "caf\u{e9}",
            "",
        ] {
            let href = new_event_href(cal, uid);
            let url = reqwest::Url::parse(&href).unwrap();
            assert_eq!(url.query(), None, "{uid:?}");
            assert_eq!(url.fragment(), None, "{uid:?}");
            let name = url
                .path()
                .strip_prefix("/remote.php/dav/calendars/alice/personal/")
                .unwrap();
            assert!(
                !name.contains('/') && !name.contains('%'),
                "{uid:?}: {name}"
            );
            assert_eq!(name.len(), 64 + 4, "{uid:?}");
            assert_eq!(href, new_event_href(cal, uid), "stable");
        }
    }
}
