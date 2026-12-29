use anyhow::{Context, bail};
use quick_xml::Reader;
use quick_xml::events::Event as XmlEvent;
use reqwest::Method;
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};

use crate::caldav::parsing::resolve_url;
use crate::caldav::pin::resolve_href;
use crate::caldav::{
    CalDavClient, Precondition, PreconditionFailed, Service, extract_ctag_and_token, extract_hrefs,
};
use crate::xml_util::resolve_ref;

mod vcard;
pub use vcard::{build_vcard, edit_vcard, parse_vcard};

#[derive(Serialize, Clone)]
pub struct Addressbook {
    pub href: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, utoipa::ToSchema)]
pub struct TypedEntry {
    pub value: String,
    pub type_label: String,
    /// a name of the user's own ("Front desk"), shown in place of the type (Apple's `X-ABLabel`); left out
    /// for none
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, utoipa::ToSchema)]
pub struct AddressEntry {
    pub street: String,
    pub city: String,
    pub region: String,
    pub postal: String,
    pub country: String,
    pub type_label: String,
}

/// What the contact form holds.
#[derive(Serialize, Deserialize, Clone, Default, utoipa::ToSchema)]
pub struct ContactValues {
    pub fn_name: String,
    pub emails: Vec<TypedEntry>,
    pub phones: Vec<TypedEntry>,
    pub addresses: Vec<AddressEntry>,
    pub org: String,
    /// a company, not a person
    #[serde(default)]
    pub company: bool,
}

pub struct ContactFields {
    pub uid: String,
    pub values: ContactValues,
    pub photo: Option<String>,
}

pub struct CardSyncResult {
    pub new_token: String,
    pub changed: Vec<(String, String, String)>, // (href, etag, raw_vcard)
    pub deleted: Vec<String>,
}

// ── Discovery ─────────────────────────────────────────────────────────────────

pub async fn discover_addressbooks(client: &CalDavClient) -> anyhow::Result<Vec<Addressbook>> {
    let start_url = client.start_url_for(Service::CardDav).await;

    // Step 1: find current-user-principal
    let principal_body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:">
  <prop>
    <current-user-principal/>
  </prop>
</propfind>"#;

    let principal_xml = client.propfind(&start_url, "0", principal_body).await?;

    let principal_url = match extract_hrefs(&principal_xml, "current-user-principal") {
        Ok(hrefs) if !hrefs.is_empty() => resolve_href(&start_url, &hrefs[0])
            .context("the current-user-principal is not on the account's server")?,
        _ => start_url.clone(),
    };

    // Step 2: find addressbook-home-set
    let home_body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <prop>
    <card:addressbook-home-set/>
  </prop>
</propfind>"#;

    let home_xml = client.propfind(&principal_url, "0", home_body).await?;

    let home_hrefs = extract_hrefs(&home_xml, "addressbook-home-set")
        .with_context(|| "addressbook-home-set not found")?;

    let mut all = Vec::new();
    let mut failure = None;
    for home_url in home_hrefs
        .iter()
        .filter_map(|h| resolve_href(&principal_url, h))
    {
        match find_addressbooks_in_home(client, &home_url).await {
            Ok(books) => all.extend(books),
            Err(e) => failure = Some(e),
        }
    }
    match failure {
        Some(e) if all.is_empty() => Err(e),
        _ => Ok(all),
    }
}

async fn find_addressbooks_in_home(
    client: &CalDavClient,
    home_url: &str,
) -> anyhow::Result<Vec<Addressbook>> {
    let body = r#"<?xml version="1.0" encoding="utf-8"?>
<propfind xmlns="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <prop>
    <displayname/>
    <resourcetype/>
  </prop>
</propfind>"#;
    let xml = client.propfind(home_url, "1", body).await?;
    parse_addressbooks(&xml, home_url)
}

fn parse_addressbooks(xml: &str, base_url: &str) -> anyhow::Result<Vec<Addressbook>> {
    let mut reader = Reader::from_str(xml);

    let base_resolved = resolve_url(base_url, "");
    let mut books = Vec::new();
    let mut current_href: Option<String> = None;
    let mut current_name: Option<String> = None;
    let mut is_addressbook = false;
    let mut in_href = false;
    let mut in_displayname = false;
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            XmlEvent::Start(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "href" => {
                        in_href = true;
                        current_href = Some(String::new());
                    }
                    "displayname" => {
                        in_displayname = true;
                        current_name = Some(String::new());
                    }
                    "addressbook" => is_addressbook = true,
                    _ => {}
                }
            }
            XmlEvent::Empty(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                if local == "addressbook" {
                    is_addressbook = true;
                }
            }
            XmlEvent::Text(e) => {
                let text = e.xml10_content();
                if in_href {
                    current_href.get_or_insert_default().push_str(&text);
                } else if in_displayname {
                    current_name.get_or_insert_default().push_str(&text);
                }
            }
            XmlEvent::GeneralRef(r) => {
                let text = resolve_ref(&r);
                if in_href {
                    current_href.get_or_insert_default().push_str(&text);
                } else if in_displayname {
                    current_name.get_or_insert_default().push_str(&text);
                }
            }
            XmlEvent::End(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "href" => in_href = false,
                    "displayname" => in_displayname = false,
                    "response" => {
                        if is_addressbook {
                            if let Some(resolved) = current_href
                                .as_deref()
                                .map(str::trim)
                                .filter(|h| !h.is_empty())
                                .and_then(|href| resolve_href(base_url, href))
                            {
                                if resolved.trim_end_matches('/')
                                    != base_resolved.trim_end_matches('/')
                                {
                                    let name = current_name
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|n| !n.is_empty())
                                        .map(str::to_string)
                                        .unwrap_or_else(|| {
                                            resolved
                                                .trim_end_matches('/')
                                                .rsplit('/')
                                                .next()
                                                .unwrap_or("Contacts")
                                                .to_string()
                                        });
                                    books.push(Addressbook {
                                        href: resolved,
                                        name,
                                    });
                                }
                            }
                        }
                        current_href = None;
                        current_name = None;
                        is_addressbook = false;
                    }
                    _ => {}
                }
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    Ok(books)
}

// ── Sync / fetch ──────────────────────────────────────────────────────────────

pub async fn get_addressbook_ctag_and_token(
    client: &CalDavClient,
    href: &str,
) -> anyhow::Result<(Option<String>, Option<String>)> {
    let body = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:cs="http://calendarserver.org/ns/">
  <d:prop>
    <cs:getctag/>
    <d:sync-token/>
  </d:prop>
</d:propfind>"#;
    let xml = client.propfind(href, "0", body).await?;
    Ok(extract_ctag_and_token(&xml))
}

pub async fn fetch_all_raw_contacts(
    client: &CalDavClient,
    addressbook_href: &str,
) -> anyhow::Result<Vec<(String, String, String)>> {
    let body = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <d:prop>
    <d:getetag/>
    <card:address-data/>
  </d:prop>
</d:propfind>"#;
    let xml = client.propfind(addressbook_href, "1", body).await?;
    extract_contacts_with_hrefs(&xml, addressbook_href)
}

pub async fn sync_addressbook_collection(
    client: &CalDavClient,
    addressbook_href: &str,
    sync_token: Option<&str>,
) -> anyhow::Result<CardSyncResult> {
    let token_val = sync_token.unwrap_or("");
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<d:sync-collection xmlns:d="DAV:" xmlns:card="urn:ietf:params:xml:ns:carddav">
  <d:sync-token>{token_val}</d:sync-token>
  <d:sync-level>1</d:sync-level>
  <d:prop>
    <d:getetag/>
    <card:address-data/>
  </d:prop>
</d:sync-collection>"#
    );
    let xml = client.report(addressbook_href, &body).await?;
    extract_card_sync_result(&xml, addressbook_href)
}

fn extract_contacts_with_hrefs(
    xml: &str,
    base_url: &str,
) -> anyhow::Result<Vec<(String, String, String)>> {
    let mut reader = Reader::from_str(xml);

    let mut results = Vec::new();
    let mut in_response = false;
    let mut in_href = false;
    let mut in_etag = false;
    let mut in_address_data = false;
    let mut current_href = String::new();
    let mut current_etag = String::new();
    let mut current_vcard = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            XmlEvent::Start(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "response" => {
                        in_response = true;
                        current_href.clear();
                        current_etag.clear();
                        current_vcard.clear();
                    }
                    "href" if in_response => in_href = true,
                    "getetag" => in_etag = true,
                    "address-data" => {
                        in_address_data = true;
                        current_vcard.clear();
                    }
                    _ => {}
                }
            }
            XmlEvent::Text(e) => {
                let text = e.xml10_content();
                if in_address_data {
                    current_vcard.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                }
            }
            XmlEvent::GeneralRef(r) => {
                let text = resolve_ref(&r);
                if in_address_data {
                    current_vcard.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                }
            }
            XmlEvent::End(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "href" => in_href = false,
                    "getetag" => in_etag = false,
                    "address-data" => in_address_data = false,
                    "response" => {
                        let href = (!current_href.is_empty())
                            .then(|| resolve_href(base_url, current_href.trim()))
                            .flatten();
                        if let Some(href) = href.filter(|_| !current_vcard.is_empty()) {
                            results.push((
                                href,
                                current_etag.trim().trim_matches('"').to_string(),
                                current_vcard.trim().to_string(),
                            ));
                        }
                        in_response = false;
                    }
                    _ => {}
                }
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    Ok(results)
}

fn extract_card_sync_result(xml: &str, base_url: &str) -> anyhow::Result<CardSyncResult> {
    let mut reader = Reader::from_str(xml);

    let mut new_token = String::new();
    let mut changed = Vec::new();
    let mut deleted = Vec::new();

    let mut depth: usize = 0;
    let mut in_response = false;
    let mut in_sync_token_top = false;
    let mut in_href = false;
    let mut in_etag = false;
    let mut in_address_data = false;
    let mut in_status = false;

    let mut current_href = String::new();
    let mut current_etag = String::new();
    let mut current_vcard = String::new();
    let mut current_status = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf)? {
            XmlEvent::Start(e) => {
                depth += 1;
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "sync-token" if depth == 2 => in_sync_token_top = true,
                    "response" => {
                        in_response = true;
                        current_href.clear();
                        current_etag.clear();
                        current_vcard.clear();
                        current_status.clear();
                    }
                    "href" if in_response => in_href = true,
                    "getetag" => in_etag = true,
                    "address-data" => {
                        in_address_data = true;
                        current_vcard.clear();
                    }
                    "status" => in_status = true,
                    _ => {}
                }
            }
            XmlEvent::Text(e) => {
                let text = e.xml10_content();
                if in_sync_token_top {
                    new_token.push_str(&text);
                } else if in_address_data {
                    current_vcard.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                } else if in_status {
                    current_status.push_str(&text);
                }
            }
            XmlEvent::GeneralRef(r) => {
                let text = resolve_ref(&r);
                if in_sync_token_top {
                    new_token.push_str(&text);
                } else if in_address_data {
                    current_vcard.push_str(&text);
                } else if in_href {
                    current_href.push_str(&text);
                } else if in_etag {
                    current_etag.push_str(&text);
                } else if in_status {
                    current_status.push_str(&text);
                }
            }
            XmlEvent::End(e) => {
                let lname = e.local_name();
                let local = lname.into_inner();
                match local {
                    "sync-token" => in_sync_token_top = false,
                    "href" => in_href = false,
                    "getetag" => in_etag = false,
                    "address-data" => in_address_data = false,
                    "status" => in_status = false,
                    "response" => {
                        match resolve_href(base_url, current_href.trim()) {
                            Some(href) if current_status.contains("404") => deleted.push(href),
                            Some(href) if !current_vcard.is_empty() => changed.push((
                                href,
                                current_etag.trim().trim_matches('"').to_string(),
                                current_vcard.trim().to_string(),
                            )),
                            _ => {}
                        }
                        in_response = false;
                    }
                    _ => {}
                }
                depth = depth.saturating_sub(1);
            }
            XmlEvent::Eof => break,
            _ => {}
        }
    }
    Ok(CardSyncResult {
        new_token: new_token.trim().to_string(),
        changed,
        deleted,
    })
}

// ── CRUD ──────────────────────────────────────────────────────────────────────

/// PUTs the card at `contact_href` under `condition`: its new ETag when the server says it, or
/// [`PreconditionFailed`] when the server answers 412.
pub async fn put_contact(
    client: &CalDavClient,
    contact_href: &str,
    raw_vcard: &str,
    condition: Precondition<'_>,
) -> anyhow::Result<Option<String>> {
    if client.demo_mode {
        // Demo mode: no CardDAV server; the caller updates the local cache only.
        return Ok(None);
    }
    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/vcard; charset=utf-8"),
    );
    condition.add_to(&mut headers);
    let resp = client
        .send(
            Method::PUT,
            contact_href,
            headers,
            Some(raw_vcard),
            "PUT contact",
        )
        .await?;
    let status = resp.status();
    if status == reqwest::StatusCode::PRECONDITION_FAILED {
        return Err(PreconditionFailed.into());
    }
    if !status.is_success() {
        let text = crate::public_net::read_text_limited(resp, crate::caldav::MAX_DAV_ERROR_BYTES)
            .await
            .unwrap_or_default();
        bail!("PUT contact returned {status}: {text}");
    }
    let new_etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.trim().trim_matches('"').to_string());
    Ok(new_etag)
}

pub async fn delete_contact(client: &CalDavClient, contact_href: &str) -> anyhow::Result<()> {
    if client.demo_mode {
        return Ok(());
    }
    let resp = client
        .send(
            Method::DELETE,
            contact_href,
            HeaderMap::new(),
            None,
            "DELETE contact",
        )
        .await?;
    let status = resp.status();
    if !status.is_success() {
        bail!("DELETE contact returned {status}");
    }
    Ok(())
}

// ── vCards ────────────────────────────────────────────────────────────────────

/// A photo (as stored: a `data:` URL, base64) at most this long; a real one is some KB to a few
/// hundred.
pub const MAX_PHOTO_BYTES: usize = 4 * 1024 * 1024;

/// `parse_vcard` for a card from the server, `None` (logged) when the parser panics on it: the sync
/// stores the address book's other cards.
pub fn parse_server_vcard(raw: &str) -> Option<ContactFields> {
    let parse = || {
        #[cfg(test)]
        assert!(!raw.contains("X-CALEY-TEST-PANIC"), "a test's panic");
        parse_vcard(raw)
    };
    std::panic::catch_unwind(parse)
        .inspect_err(|_| eprintln!("[contacts] skipping a vCard that cannot be read"))
        .ok()
}

/// Where a contact with `uid` goes in the addressbook when it has no href of its own (a new one): a
/// single path segment from the UID (`caldav::resource_name`).
pub fn contact_href(addressbook_href: &str, uid: &str) -> String {
    format!(
        "{}/{}.vcf",
        addressbook_href.trim_end_matches('/'),
        crate::caldav::resource_name(uid)
    )
}

#[cfg(test)]
mod demo_tests {
    use super::*;

    /// `reqwest::Client::new()` needs the rustls provider that `main` installs.
    fn demo_client() -> CalDavClient {
        let _ = rustls::crypto::ring::default_provider().install_default();
        CalDavClient::demo()
    }

    // The demo client has no base URL, so any real HTTP request would fail;
    // these succeeding proves demo mode never touches the network.
    #[tokio::test]
    async fn demo_put_contact_is_stubbed() {
        let client = demo_client();
        let etag = put_contact(
            &client,
            "/addressbooks/demo/contacts/x.vcf",
            "BEGIN:VCARD\r\nEND:VCARD\r\n",
            Precondition::New,
        )
        .await
        .expect("demo put_contact must not hit the network");
        assert_eq!(etag, None);
    }

    #[tokio::test]
    async fn demo_delete_contact_is_stubbed() {
        let client = demo_client();
        delete_contact(&client, "/addressbooks/demo/contacts/x.vcf")
            .await
            .expect("demo delete_contact must not hit the network");
    }
}
