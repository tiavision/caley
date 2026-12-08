use std::time::Duration;

use quick_xml::Reader;
use quick_xml::events::Event as XmlEvent;

use crate::public_net::{ServerPolicy, read_limited, read_text_limited};

/// An autodiscovery answer read (a config file of a few KB, a JMAP session): larger ones are not one.
const MAX_DISCOVERY_BYTES: usize = 1024 * 1024;

pub struct AutodiscoverResult {
    pub provider_name: Option<String>,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_use_tls: bool,
    pub imap_username: String,
    pub smtp_host: String,
    pub smtp_port: u16,
}

/// The domain of an address, when it is a host name and nothing else: no port, path, user, query or address
/// literal (the URLs below are built from it). Lowercase ASCII (IDNA), without a trailing dot.
pub(crate) fn email_domain(email: &str) -> Option<String> {
    let (_, domain) = email.trim().rsplit_once('@')?;
    let domain = domain.trim_end_matches('.');
    if domain.is_empty()
        || domain.contains(|c: char| {
            c.is_whitespace() || matches!(c, ':' | '/' | '\\' | '@' | '?' | '#' | '%' | '[' | ']')
        })
    {
        return None;
    }
    match url::Host::parse(domain).ok()? {
        url::Host::Domain(d) if d.contains('.') && !d.starts_with('.') && !d.contains("..") => {
            Some(d.to_ascii_lowercase())
        }
        _ => None,
    }
}

pub async fn autodiscover(
    email: &str,
    client: &reqwest::Client,
    servers: &ServerPolicy,
) -> Option<AutodiscoverResult> {
    let domain = email_domain(email)?;

    let urls = [
        format!("https://autoconfig.thunderbird.net/v1.1/{domain}"),
        format!("https://autoconfig.{domain}/mail/config-v1.1.xml"),
        format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml"),
        format!("http://autoconfig.{domain}/mail/config-v1.1.xml"),
    ];

    for url in &urls {
        if let Some(result) = try_url(url, email, client, servers).await {
            return Some(result);
        }
    }
    None
}

/// The JMAP session URL of an address's domain, if it has one (RFC 8620 §2.2: `/.well-known/jmap` on the domain, then
/// on `mail.` and `jmap.` of it). A server that answers it with a session, or asks to sign in, is taken.
pub async fn discover_jmap(
    email: &str,
    client: &reqwest::Client,
    servers: &ServerPolicy,
) -> Option<String> {
    let domain = email_domain(email)?;
    for host in [
        domain.clone(),
        format!("mail.{domain}"),
        format!("jmap.{domain}"),
    ] {
        let url = format!("https://{host}/.well-known/jmap");
        if is_jmap_session(&url, client, servers).await {
            return Some(url);
        }
    }
    None
}

async fn is_jmap_session(url: &str, client: &reqwest::Client, servers: &ServerPolicy) -> bool {
    if !allowed(url, servers).await {
        return false;
    }
    let Ok(resp) = client
        .get(url)
        .header("accept", "application/json")
        .timeout(Duration::from_secs(5))
        .send()
        .await
    else {
        return false;
    };
    let status = resp.status().as_u16();
    let path = resp.url().path().to_owned();
    let body = read_limited(resp, MAX_DISCOVERY_BYTES)
        .await
        .unwrap_or_default();
    looks_like_jmap(status, &path, &body)
}

/// Whether an answer to `/.well-known/jmap` (after redirects) is a JMAP server's: a session resource, or a 401 from
/// a path that still names JMAP (a 401 anywhere else is a server asking to sign in for everything).
fn looks_like_jmap(status: u16, final_path: &str, body: &[u8]) -> bool {
    match status {
        200 => serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .is_some_and(|v| v.get("apiUrl").is_some()),
        401 => final_path.contains("jmap"),
        _ => false,
    }
}

async fn try_url(
    url: &str,
    email: &str,
    client: &reqwest::Client,
    servers: &ServerPolicy,
) -> Option<AutodiscoverResult> {
    if !allowed(url, servers).await {
        return None;
    }
    let resp = client
        .get(url)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let text = read_text_limited(resp, MAX_DISCOVERY_BYTES).await.ok()?;
    parse_autoconfig_xml(&text, email)
}

/// Whether `url` may be asked (`ServerPolicy::check_before_request`: behind a proxy the resolver does not see it).
async fn allowed(url: &str, servers: &ServerPolicy) -> bool {
    match url::Url::parse(url) {
        Ok(url) => servers.check_before_request(&url).await.is_ok(),
        Err(_) => false,
    }
}

fn substitute(template: &str, email: &str) -> String {
    let local = email.split('@').next().unwrap_or("");
    let domain = email.split('@').nth(1).unwrap_or("");
    template
        .replace("%EMAILADDRESS%", email)
        .replace("%EMAILLOCALPART%", local)
        .replace("%EMAILDOMAIN%", domain)
}

fn parse_autoconfig_xml(xml: &str, email: &str) -> Option<AutodiscoverResult> {
    let mut reader = Reader::from_str(xml);

    let mut buf = Vec::new();

    // Fields we collect
    let mut provider_name: Option<String> = None;
    let mut imap_host: Option<String> = None;
    let mut imap_port: Option<u16> = None;
    let mut imap_use_tls: bool = true;
    let mut imap_username_tpl: Option<String> = None;
    let mut smtp_host: Option<String> = None;
    let mut smtp_port: Option<u16> = None;

    // Parser state
    let mut in_incoming_imap = false;
    let mut in_outgoing_smtp = false;
    let mut current_tag: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf).ok()? {
            XmlEvent::Start(e) => {
                let name = e.local_name().into_inner().to_ascii_lowercase();
                match name.as_str() {
                    "incomingserver" => {
                        let is_imap = e.attributes().flatten().any(|a| {
                            a.key.local_name().into_inner() == "type"
                                && a.value.eq_ignore_ascii_case("imap")
                        });
                        if is_imap && imap_host.is_none() {
                            in_incoming_imap = true;
                        }
                    }
                    "outgoingserver" => {
                        let is_smtp = e.attributes().flatten().any(|a| {
                            a.key.local_name().into_inner() == "type"
                                && a.value.eq_ignore_ascii_case("smtp")
                        });
                        if is_smtp && smtp_host.is_none() {
                            in_outgoing_smtp = true;
                        }
                    }
                    tag => {
                        current_tag = Some(tag.to_string());
                    }
                }
            }
            XmlEvent::Text(e) => {
                let text = e.xml10_content().trim().to_string();
                if text.is_empty() {
                    continue;
                }
                match current_tag.as_deref() {
                    Some("displayname") if !in_incoming_imap && !in_outgoing_smtp => {
                        if provider_name.is_none() {
                            provider_name = Some(text);
                        }
                    }
                    Some("hostname") if in_incoming_imap => {
                        imap_host = Some(text);
                    }
                    Some("port") if in_incoming_imap => {
                        imap_port = text.parse().ok();
                    }
                    Some("sockettype") if in_incoming_imap => {
                        imap_use_tls = text.eq_ignore_ascii_case("ssl");
                    }
                    Some("loginname" | "username") if in_incoming_imap => {
                        if imap_username_tpl.is_none() {
                            imap_username_tpl = Some(text);
                        }
                    }
                    Some("hostname") if in_outgoing_smtp => {
                        smtp_host = Some(text);
                    }
                    Some("port") if in_outgoing_smtp => {
                        smtp_port = text.parse().ok();
                    }
                    _ => {}
                }
            }
            XmlEvent::End(e) => {
                let name = e.local_name().into_inner().to_ascii_lowercase();
                match name.as_str() {
                    "incomingserver" => in_incoming_imap = false,
                    "outgoingserver" => in_outgoing_smtp = false,
                    _ => {}
                }
                current_tag = None;
            }
            XmlEvent::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    let imap_host = imap_host?;
    let imap_port = imap_port?;
    let smtp_host = smtp_host.unwrap_or_else(|| imap_host.clone());
    let smtp_port = smtp_port.unwrap_or(587);
    let imap_username = substitute(
        imap_username_tpl.as_deref().unwrap_or("%EMAILADDRESS%"),
        email,
    );
    let provider_name = provider_name.map(|n| substitute(&n, email));

    Some(AutodiscoverResult {
        provider_name,
        imap_host,
        imap_port,
        imap_use_tls,
        imap_username,
        smtp_host,
        smtp_port,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// URLs are built from the domain: a host name and nothing else.
    #[test]
    fn the_domain_is_a_host_name() {
        assert_eq!(
            email_domain("a@Mail.Example.org").as_deref(),
            Some("mail.example.org")
        );
        assert_eq!(
            email_domain("a@example.org.").as_deref(),
            Some("example.org")
        );
        assert_eq!(
            email_domain("a@bücher.example").as_deref(),
            Some("xn--bcher-kva.example")
        );
        for bad in [
            "a@example.org:8080",
            "a@example.org/path",
            "a@evil.example/x?y",
            "a@example.org#x",
            "a@127.0.0.1",
            "a@2130706433",
            "a@[::1]",
            "a@localhost",
            "a@",
            "example.org",
            "a@exa mple.org",
            "a@.example.org",
        ] {
            assert_eq!(email_domain(bad), None, "{bad}");
        }
    }

    /// Nothing is asked of a domain that is not a host name, nor of one on an address the policy refuses.
    #[tokio::test]
    async fn refused_domains_are_not_asked() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let none = ServerPolicy::default();
        let client = none.client_builder().build().unwrap();
        assert!(
            autodiscover("a@127.0.0.1:9", &client, &none)
                .await
                .is_none()
        );
        assert!(discover_jmap("a@localhost", &client, &none).await.is_none());
        assert!(!allowed("http://127.0.0.1/x", &none).await);
        assert!(allowed("https://93.184.215.14/x", &none).await);
    }

    #[test]
    fn a_jmap_session_or_its_sign_in_is_jmap() {
        assert!(looks_like_jmap(
            200,
            "/jmap/session",
            br#"{"apiUrl":"/jmap/"}"#
        ));
        assert!(looks_like_jmap(401, "/jmap/session", b""));
        assert!(looks_like_jmap(401, "/.well-known/jmap", b""));
        assert!(!looks_like_jmap(401, "/login", b""));
        assert!(!looks_like_jmap(200, "/.well-known/jmap", b"<html>"));
        assert!(!looks_like_jmap(404, "/.well-known/jmap", b""));
    }
}
