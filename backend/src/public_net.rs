//! Outgoing requests to URLs that users or mail name (push endpoints, remote images): only to public
//! addresses. A client built with `PublicOnly` resolves names to their public addresses only, so a name
//! that resolves to an internal one (also on a later lookup: DNS rebinding) gets no connection; an address
//! written in the URL is not resolved, so callers check it with `literal_host_is_public`.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, LazyLock};

use ipnet::IpNet;

/// Resolves names to their public addresses only (see the module).
pub(crate) struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await?
                .filter(|addr| is_public(addr.ip()))
                .collect();
            if addrs.is_empty() {
                return Err(format!("{host}: no public address").into());
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// `host` as an address, if it is one (an IPv6 one in brackets, as URLs write it).
pub(crate) fn literal_ip(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .ok()
}

/// Whether a client with `PublicOnly` may be sent to `url`: a name (the resolver checks it), or an address
/// that is public. No host: no.
pub(crate) fn literal_host_is_public(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(_)) => true,
        Some(url::Host::Ipv4(v4)) => is_public(IpAddr::V4(v4)),
        Some(url::Host::Ipv6(v6)) => is_public(IpAddr::V6(v6)),
        None => false,
    }
}

// ── The users' own servers ──────────────────────────────────────────────────────────────────────────────────────
//
// A user names the mail and calendar servers of their accounts (IMAP, SMTP, JMAP, CalDAV/CardDAV), and those servers
// name further URLs (a JMAP session's API and download URLs, OAuth metadata, redirects). On an instance shared by
// users who do not trust each other, none of that may reach the instance's own network: every connection made for a
// user's server goes to a public address (`is_public`) only, unless the operator allowed the destination
// (`ALLOW_PRIVATE_SERVERS`: addresses, networks, or host names). `ServerPolicy` is that rule; its resolver, URL checks,
// redirect policy and `connect_addrs` (raw TCP: IMAP, SMTP) apply it.

/// The environment variable the operator lists private servers in.
pub(crate) const ALLOW_VARIABLE: &str = "ALLOW_PRIVATE_SERVERS";

/// Where connections for the users' own servers may go: public addresses, and what the operator allowed. Cheap to
/// clone.
#[derive(Clone, Debug, Default)]
pub(crate) struct ServerPolicy(Arc<Allowed>);

#[derive(Debug, Default)]
struct Allowed {
    nets: Vec<IpNet>,
    /// host names, lowercase, in ASCII form, without a trailing dot
    names: Vec<String>,
}

/// A connection the policy refused: the server is not on a public address (or not an http(s) URL). The message
/// says what the user and the operator can do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NotAllowed {
    /// `host` is (or resolves only to) an address that is not public and not allowed
    Address { host: String, addr: Option<IpAddr> },
    /// a URL with another scheme than http(s)
    Scheme(String),
}

impl fmt::Display for NotAllowed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotAllowed::Address { host, addr } => {
                write!(f, "{host}")?;
                if let Some(addr) = addr.filter(|a| a.to_string() != *host) {
                    write!(f, " ({addr})")?;
                }
                write!(
                    f,
                    " is not on a public address: this Caley instance connects only to servers on the public \
                     internet, unless its operator allows the server with {ALLOW_VARIABLE}"
                )
            }
            NotAllowed::Scheme(scheme) => {
                write!(f, "{scheme}: URLs are not followed, only http(s)")
            }
        }
    }
}

impl std::error::Error for NotAllowed {}

/// The host name form entries and URLs are compared in: lowercase ASCII (IDNA, as the `url` crate gives it), no
/// trailing dot.
fn normal_name(host: &str) -> String {
    host.trim_end_matches('.').to_ascii_lowercase()
}

impl ServerPolicy {
    /// The policy of `ALLOW_PRIVATE_SERVERS`' entries (each may itself be a comma-separated list): an address, a
    /// network (CIDR), or an exact host name. An invalid entry is an error naming it.
    pub(crate) fn parse(entries: &[String]) -> anyhow::Result<Self> {
        let mut allowed = Allowed::default();
        for entry in entries.iter().flat_map(|s| s.split(',')).map(str::trim) {
            if entry.is_empty() {
                continue;
            }
            if let Ok(net) = entry.parse::<IpNet>() {
                allowed.nets.push(net.trunc());
                continue;
            }
            if let Some(ip) = literal_ip(entry) {
                allowed.nets.push(IpNet::from(ip));
                continue;
            }
            let invalid = || {
                anyhow::anyhow!(
                    "Invalid {ALLOW_VARIABLE} entry {entry:?}: an IP address, a network such as 192.168.1.0/24, \
                     or an exact host name"
                )
            };
            // a host name alone: no port, path, user, wildcard
            if entry.contains(['*', ':', '/', '@', '?', '#', ' ']) {
                return Err(invalid());
            }
            match url::Host::parse(entry.trim_end_matches('.')) {
                Ok(url::Host::Domain(name)) if !name.is_empty() => {
                    allowed.names.push(normal_name(&name))
                }
                _ => return Err(invalid()),
            }
        }
        Ok(ServerPolicy(Arc::new(allowed)))
    }

    /// Public addresses and loopback (127.0.0.0/8, ::1): what tests with servers on 127.0.0.1 need.
    #[cfg(test)]
    pub(crate) fn allowing_loopback() -> Self {
        Self::parse(&["127.0.0.0/8".into(), "::1".into()]).unwrap()
    }

    /// Whether a connection to `ip` is allowed: a public address, or one in an allowed network (an IPv4-mapped IPv6
    /// address counts as its IPv4 address).
    pub(crate) fn allows_ip(&self, ip: IpAddr) -> bool {
        if is_public(ip) {
            return true;
        }
        let canonical = ip.to_canonical();
        self.0
            .nets
            .iter()
            .any(|net| net.contains(&ip) || net.contains(&canonical))
    }

    /// Whether the operator allowed the host name `host` itself (whatever it resolves to).
    pub(crate) fn allows_name(&self, host: &str) -> bool {
        let host = normal_name(host);
        self.0.names.iter().any(|n| *n == host)
    }

    /// Whether `url` may be requested as far as can be told without resolving: http(s), and an address in it
    /// allowed. A name is left to the resolver (`resolver`), or to `check_before_request` behind a proxy.
    pub(crate) fn check_url(&self, url: &url::Url) -> Result<(), NotAllowed> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(NotAllowed::Scheme(url.scheme().to_owned()));
        }
        let ip = match url.host() {
            Some(url::Host::Domain(_)) => return Ok(()),
            Some(url::Host::Ipv4(v4)) => IpAddr::V4(v4),
            Some(url::Host::Ipv6(v6)) => IpAddr::V6(v6),
            None => {
                return Err(NotAllowed::Address {
                    host: String::new(),
                    addr: None,
                });
            }
        };
        if self.allows_ip(ip) {
            Ok(())
        } else {
            Err(NotAllowed::Address {
                host: url.host_str().unwrap_or_default().to_owned(),
                addr: Some(ip),
            })
        }
    }

    /// `check_url`, and when an environment proxy (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, minus `NO_PROXY`)
    /// takes the request, the name resolved here first: the proxy resolves it itself, so the resolver never sees
    /// it. Every address it resolves to must be allowed. Best effort: the proxy may get another answer.
    pub(crate) async fn check_before_request(&self, url: &url::Url) -> Result<(), CheckError> {
        self.check_url(url)?;
        let Some(url::Host::Domain(host)) = url.host() else {
            return Ok(());
        };
        if self.allows_name(host) || !proxied(url) {
            return Ok(());
        }
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, 0))
            .await
            .map_err(|e| CheckError::Resolve(host.to_owned(), e))?
            .collect();
        match addrs.iter().find(|a| !self.allows_ip(a.ip())) {
            Some(refused) => Err(NotAllowed::Address {
                host: host.to_owned(),
                addr: Some(refused.ip()),
            }
            .into()),
            None => Ok(()),
        }
    }

    /// The addresses of `host` a connection may go to (a name the operator allowed: all of them), for a TCP
    /// connection made here (IMAP, SMTP): connect to these, not to the name again, which could resolve differently.
    pub(crate) async fn connect_addrs(
        &self,
        host: &str,
        port: u16,
    ) -> Result<Vec<SocketAddr>, CheckError> {
        let host = host.trim();
        if let Some(ip) = literal_ip(host) {
            if !self.allows_ip(ip) {
                return Err(NotAllowed::Address {
                    host: host.to_owned(),
                    addr: Some(ip),
                }
                .into());
            }
            return Ok(vec![SocketAddr::new(ip, port)]);
        }
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| CheckError::Resolve(host.to_owned(), e))?
            .collect();
        filter_addrs(self, host, addrs).map_err(CheckError::from)
    }

    /// The resolver for the reqwest clients of the users' servers: only the allowed addresses of a name.
    pub(crate) fn resolver(&self) -> Arc<ServerResolver> {
        Arc::new(ServerResolver(self.clone()))
    }

    /// The redirect policy for those clients: at most 10 hops, http(s) only, an address in the location allowed.
    /// A name is resolved by the resolver when the hop is made; behind a proxy (which resolves names itself) a hop
    /// to another host by name is not followed, unless the operator allowed that name.
    pub(crate) fn redirect_policy(&self) -> reqwest::redirect::Policy {
        let policy = self.clone();
        reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= 10 {
                return attempt.error("too many redirects");
            }
            if let Err(e) = policy.check_url(attempt.url()) {
                return attempt.error(e);
            }
            let url = attempt.url();
            let unchecked = match url.host() {
                Some(url::Host::Domain(host))
                    if proxied(url)
                        && !policy.allows_name(host)
                        && !attempt
                            .previous()
                            .iter()
                            .any(|p| p.host_str() == Some(host)) =>
                {
                    Some(host.to_owned())
                }
                _ => None,
            };
            if let Some(host) = unchecked {
                return attempt.error(format!(
                    "redirected to {host} through the proxy: not followed (its address cannot be checked)"
                ));
            }
            attempt.follow()
        })
    }

    /// A reqwest client builder for the users' servers: the resolver and the redirect policy.
    pub(crate) fn client_builder(&self) -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .dns_resolver(self.resolver())
            .redirect(self.redirect_policy())
    }
}

/// Why a check before a connection failed: the policy refused it, or the name could not be resolved.
#[derive(Debug)]
pub(crate) enum CheckError {
    NotAllowed(NotAllowed),
    Resolve(String, std::io::Error),
}

impl From<NotAllowed> for CheckError {
    fn from(e: NotAllowed) -> Self {
        CheckError::NotAllowed(e)
    }
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckError::NotAllowed(e) => e.fmt(f),
            CheckError::Resolve(host, e) => write!(f, "{host}: cannot be resolved: {e}"),
        }
    }
}

impl std::error::Error for CheckError {}

/// The allowed ones of `addrs` (all of them for a name the operator allowed); none: refused, naming the first.
fn filter_addrs(
    policy: &ServerPolicy,
    host: &str,
    addrs: Vec<SocketAddr>,
) -> Result<Vec<SocketAddr>, NotAllowed> {
    if policy.allows_name(host) {
        return Ok(addrs);
    }
    let first = addrs.first().map(SocketAddr::ip);
    let allowed: Vec<SocketAddr> = addrs
        .into_iter()
        .filter(|a| policy.allows_ip(a.ip()))
        .collect();
    if allowed.is_empty() {
        return Err(NotAllowed::Address {
            host: host.to_owned(),
            addr: first,
        });
    }
    Ok(allowed)
}

/// Resolves names to the addresses `ServerPolicy` allows (see `ServerPolicy::resolver`).
pub(crate) struct ServerResolver(ServerPolicy);

impl reqwest::dns::Resolve for ServerResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let policy = self.0.clone();
        Box::pin(async move {
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let allowed = filter_addrs(&policy, &host, addrs)?;
            Ok(Box::new(allowed.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Whether an environment proxy takes requests to `url` (as reqwest decides it: the same variables, `NO_PROXY`
/// included).
fn proxied(url: &url::Url) -> bool {
    static MATCHER: LazyLock<hyper_util::client::proxy::matcher::Matcher> =
        LazyLock::new(hyper_util::client::proxy::matcher::Matcher::from_system);
    url.as_str()
        .parse::<axum::http::Uri>()
        .is_ok_and(|uri| MATCHER.intercept(&uri).is_some())
}

/// The refusal in a reqwest error (from the resolver or the redirect policy), if that is what it is.
pub(crate) fn refusal(e: &(dyn std::error::Error + 'static)) -> Option<NotAllowed> {
    let mut cur = Some(e);
    while let Some(err) = cur {
        if let Some(n) = err.downcast_ref::<NotAllowed>() {
            return Some(n.clone());
        }
        cur = err.source();
    }
    None
}

/// A request error as the user sees it: the refusal when the policy refused (so its message arrives), else the
/// error with `what` before it.
pub(crate) fn request_error(what: &str, e: reqwest::Error) -> anyhow::Error {
    match refusal(&e) {
        Some(n) => n.into(),
        None => RequestFailed {
            what: what.to_owned(),
            source: e,
        }
        .into(),
    }
}

/// A request that got no answer: `what` and the error in one line, the error itself as its source (notices.rs reads
/// from it whether the server was reached).
#[derive(Debug)]
struct RequestFailed {
    what: String,
    source: reqwest::Error,
}

impl fmt::Display for RequestFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.what, self.source)
    }
}

impl std::error::Error for RequestFailed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

// ── Bounded reads ───────────────────────────────────────────────────────────────────────────────────────────────

/// A response body over the cap a caller set: not read further.
#[derive(Debug)]
pub(crate) struct TooLarge {
    pub cap: usize,
}

impl fmt::Display for TooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the answer is larger than {} bytes: not read", self.cap)
    }
}

impl std::error::Error for TooLarge {}

/// A response's body, unless it is (or says it is) more than `cap` bytes: a `TooLarge` error then, and reading
/// stops there (as `read_capped` of the image proxy).
pub(crate) async fn read_limited(
    mut resp: reqwest::Response,
    cap: usize,
) -> anyhow::Result<Vec<u8>> {
    if resp.content_length().is_some_and(|n| n > cap as u64) {
        return Err(TooLarge { cap }.into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if body.len() + chunk.len() > cap {
            return Err(TooLarge { cap }.into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// `read_limited` as text (invalid UTF-8 replaced, as `Response::text` does without a charset).
pub(crate) async fn read_text_limited(
    resp: reqwest::Response,
    cap: usize,
) -> anyhow::Result<String> {
    let bytes = read_limited(resp, cap).await?;
    Ok(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    })
}

/// Whether `e` is a `TooLarge`.
pub(crate) fn is_too_large(e: &anyhow::Error) -> bool {
    e.downcast_ref::<TooLarge>().is_some()
}

/// Whether `ip` is on the public internet: not loopback, private (RFC 1918, IPv6 unique local), link-local,
/// shared (100.64/10), unspecified ("this network", 0/8), broadcast, multicast, IETF protocol assignments
/// (192.0.0/24), benchmarking, documentation or reserved (240/4). IPv6 that carries an IPv4 address
/// (v4-mapped, v4-compatible, NAT64 `64:ff9b::/96`, 6to4 `2002::/16`) counts as that address; Teredo
/// (`2001::/32`) and local-use NAT64 (`64:ff9b:1::/48`), whose IPv4 cannot be checked simply, never.
pub(crate) fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            let low32 = Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8);
            // ::a.b.c.d and ::ffff:a.b.c.d (also ::1 → 0.0.0.1 and :: → 0.0.0.0, neither public)
            if let Some(v4) = v6.to_ipv4() {
                return is_public_v4(v4);
            }
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return is_public_v4(low32);
            }
            if s[0] == 0x2002 {
                let embedded =
                    Ipv4Addr::new((s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8);
                return is_public_v4(embedded);
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || (s[0] == 0x2001 && s[1] == 0)
                || (s[0] == 0x64 && s[1] == 0xff9b && s[2] == 1))
        }
    }
}

fn is_public_v4(v4: Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    !(v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || v4.is_documentation()
        || a == 0
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b))
        || a >= 240)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses() {
        for ip in [
            "93.184.215.14",
            "2606:4700::6810:84e5",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "2002:808:808::1",
        ] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.178.20",
            "169.254.169.254",
            "100.64.0.1",
            "100.127.255.254",
            "0.0.0.0",
            "0.1.2.3",
            "192.0.0.8",
            "192.0.2.1",
            "198.51.100.1",
            "203.0.113.1",
            "255.255.255.255",
            "240.0.0.1",
            "224.0.0.1",
            "198.18.0.1",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::127.0.0.1",
            "::169.254.169.254",
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::808:808",
            "2002:7f00:1::",
            "2002:a00:1::1",
            "2001:0:4136:e378:8000:63bf:3fff:fdd2",
            "2001:db8::1",
        ] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn literal_hosts_are_checked_names_left_to_the_resolver() {
        for url in [
            "http://127.0.0.1/a.png",
            "http://2130706433/a.png",
            "http://0x7f.1/a.png",
            "http://10.0.0.5/a.png",
            "http://100.64.1.1/a.png",
            "http://192.168.1.1:8080/a.png",
            "http://169.254.169.254/latest/meta-data",
            "http://[::1]/a.png",
            "http://[::ffff:127.0.0.1]/a.png",
            "http://[64:ff9b::a00:1]/a.png",
            "http://[fd00::1]/a.png",
        ] {
            assert!(
                !literal_host_is_public(&url::Url::parse(url).unwrap()),
                "{url}"
            );
        }
        for url in [
            "https://93.184.215.14/a.png",
            "https://[2606:4700::1]/a.png",
            "https://images.example.com/a.png",
        ] {
            assert!(
                literal_host_is_public(&url::Url::parse(url).unwrap()),
                "{url}"
            );
        }
    }

    /// A name that resolves only to loopback gets no address.
    #[tokio::test]
    async fn the_resolver_yields_no_internal_address() {
        use reqwest::dns::Resolve;
        let name: reqwest::dns::Name = "localhost".parse().unwrap();
        assert!(PublicOnly.resolve(name).await.is_err());
    }

    fn policy(entries: &[&str]) -> ServerPolicy {
        ServerPolicy::parse(&entries.iter().map(|e| e.to_string()).collect::<Vec<_>>()).unwrap()
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn servers_are_public_unless_allowed() {
        let none = ServerPolicy::default();
        assert!(none.allows_ip(ip("93.184.215.14")));
        assert!(none.allows_ip(ip("2606:4700::1")));
        for private in [
            "127.0.0.1",
            "10.0.0.5",
            "192.168.1.20",
            "169.254.169.254",
            "::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "fd00::1",
        ] {
            assert!(!none.allows_ip(ip(private)), "{private}");
        }

        // an address, a network (also its IPv4-mapped form), an IPv6 network
        let p = policy(&["10.0.0.5", "192.168.1.0/24, fd00::/8", " "]);
        assert!(p.allows_ip(ip("10.0.0.5")));
        assert!(!p.allows_ip(ip("10.0.0.6")));
        assert!(p.allows_ip(ip("192.168.1.20")));
        assert!(p.allows_ip(ip("::ffff:192.168.1.20")));
        assert!(!p.allows_ip(ip("192.168.2.1")));
        assert!(p.allows_ip(ip("fd12::1")));
        assert!(!p.allows_ip(ip("169.254.169.254")));
        assert!(!p.allows_ip(ip("127.0.0.1")));

        // a name, exact, case and a trailing dot aside; IDNA as the url crate writes hosts
        let p = policy(&["Mail.Example.LAN.", "bücher.example"]);
        assert!(p.allows_name("mail.example.lan"));
        assert!(p.allows_name("MAIL.example.lan."));
        assert!(!p.allows_name("imap.mail.example.lan"));
        assert!(!p.allows_name("example.lan"));
        assert!(p.allows_name("xn--bcher-kva.example"));
        // a name allows no address
        assert!(!p.allows_ip(ip("192.168.1.20")));
    }

    #[test]
    fn invalid_entries_are_refused() {
        for bad in [
            "*.example.lan",
            "mail.example.lan:993",
            "http://mail.example.lan",
            "user@mail.example.lan",
            "mail.example.lan/x",
            "10.0.0.0/33",
            "a b",
        ] {
            let e = ServerPolicy::parse(&[bad.to_owned()]).unwrap_err();
            assert!(e.to_string().contains(ALLOW_VARIABLE), "{bad}: {e}");
        }
        assert!(ServerPolicy::parse(&[]).is_ok());
    }

    #[test]
    fn urls_are_http_and_their_addresses_allowed() {
        let none = ServerPolicy::default();
        let url = |s: &str| url::Url::parse(s).unwrap();
        for refused in [
            "http://169.254.169.254/latest/meta-data/",
            "http://127.0.0.1:8080/jmap",
            "http://2130706433/",
            "http://[::ffff:127.0.0.1]/",
            "https://10.0.0.5/",
        ] {
            let e = none.check_url(&url(refused)).unwrap_err();
            assert!(matches!(e, NotAllowed::Address { .. }), "{refused}");
            assert!(e.to_string().contains(ALLOW_VARIABLE), "{e}");
        }
        assert_eq!(
            none.check_url(&url("file:///etc/passwd")),
            Err(NotAllowed::Scheme("file".into()))
        );
        assert!(none.check_url(&url("ftp://93.184.215.14/")).is_err());
        assert!(none.check_url(&url("https://93.184.215.14/")).is_ok());
        // a name: the resolver's to check
        assert!(none.check_url(&url("https://mail.example.lan/")).is_ok());
        assert!(
            policy(&["127.0.0.1"])
                .check_url(&url("http://127.0.0.1:8080/"))
                .is_ok()
        );
    }

    #[tokio::test]
    async fn the_resolver_and_tcp_get_only_allowed_addresses() {
        use reqwest::dns::Resolve;
        let name = || -> reqwest::dns::Name { "localhost".parse().unwrap() };
        let e = ServerPolicy::default()
            .resolver()
            .resolve(name())
            .await
            .err()
            .unwrap();
        assert!(e.to_string().contains(ALLOW_VARIABLE), "{e}");
        let addrs: Vec<SocketAddr> = policy(&["127.0.0.0/8"])
            .resolver()
            .resolve(name())
            .await
            .unwrap()
            .collect();
        assert!(!addrs.is_empty());
        assert!(addrs.iter().all(|a| a.ip().is_loopback() && a.is_ipv4()));
        assert!(
            policy(&["localhost"])
                .resolver()
                .resolve(name())
                .await
                .is_ok()
        );

        let none = ServerPolicy::default();
        assert!(matches!(
            none.connect_addrs("localhost", 993).await,
            Err(CheckError::NotAllowed(_))
        ));
        assert!(matches!(
            none.connect_addrs("127.0.0.1", 993).await,
            Err(CheckError::NotAllowed(_))
        ));
        assert_eq!(
            policy(&["127.0.0.1"])
                .connect_addrs("127.0.0.1", 993)
                .await
                .unwrap(),
            vec!["127.0.0.1:993".parse::<SocketAddr>().unwrap()]
        );
    }

    /// A local server counting its requests; `redirect_to` set: every request is redirected there.
    async fn counting(redirect_to: Option<String>) -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let app = axum::Router::new().fallback(move || {
            let counter = counter.clone();
            let redirect_to = redirect_to.clone();
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                match redirect_to {
                    Some(to) => axum::response::Redirect::temporary(&to).into_response(),
                    None => "ok".into_response(),
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (port, hits)
    }

    use axum::response::IntoResponse;

    /// Through a client of the policy: a name resolving to a refused address gets no request, and the refusal is
    /// what the error says; a redirect from an allowed server to a refused address is not followed.
    #[tokio::test]
    async fn clients_follow_the_policy() {
        use std::sync::atomic::Ordering;
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (port, hits) = counting(None).await;
        let client = |p: &ServerPolicy| p.client_builder().build().unwrap();

        let e = client(&ServerPolicy::default())
            .get(format!("http://localhost:{port}/"))
            .send()
            .await
            .unwrap_err();
        let refused = refusal(&e).expect("the refusal in the error");
        assert!(refused.to_string().contains(ALLOW_VARIABLE), "{refused}");
        assert!(
            request_error("request", e)
                .to_string()
                .contains(ALLOW_VARIABLE)
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // the name allowed, its address not: a redirect to the address is refused
        let (from, from_hits) = counting(Some(format!("http://127.0.0.1:{port}/x"))).await;
        let e = client(&policy(&["localhost"]))
            .get(format!("http://localhost:{from}/"))
            .send()
            .await
            .unwrap_err();
        assert!(refusal(&e).is_some(), "{e:?}");
        assert_eq!(from_hits.load(Ordering::SeqCst), 1);
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // no other scheme (reqwest answers the redirect itself)
        let (to_file, _) = counting(Some("file:///etc/passwd".into())).await;
        let r = client(&policy(&["127.0.0.1"]))
            .get(format!("http://127.0.0.1:{to_file}/"))
            .send()
            .await;
        assert!(r.is_err() || r.unwrap().status().is_redirection());

        // allowed: followed
        let r = client(&policy(&["127.0.0.0/8"]))
            .get(format!("http://localhost:{from}/"))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    /// A body over the cap is refused, whether its length is given or it only turns out so; one within it is read.
    #[tokio::test]
    async fn bodies_are_read_up_to_their_cap() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let app = axum::Router::new()
            .route("/sized", axum::routing::get(|| async { "x".repeat(1000) }))
            .route(
                "/streamed",
                axum::routing::get(|| async {
                    let chunks = (0..10).map(|_| Ok::<_, std::io::Error>("x".repeat(100)));
                    axum::body::Body::from_stream(futures_util::stream::iter(chunks))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        let get = |path: &str| client.get(format!("{base}{path}")).send();

        for path in ["/sized", "/streamed"] {
            let e = read_limited(get(path).await.unwrap(), 999)
                .await
                .unwrap_err();
            assert!(is_too_large(&e), "{path}: {e}");
            let body = read_text_limited(get(path).await.unwrap(), 1000)
                .await
                .unwrap();
            assert_eq!(body.len(), 1000, "{path}");
        }
    }
}
