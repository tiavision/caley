//! Small pages the server makes itself, in English and German: a file sent as a link (storage/public.rs), the question
//! whether the phone app may sign in (app_auth/own.rs). They load nothing: no script, no style sheet, no font.

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};

/// Whether German is the first language of the browser's that Caley has (browsers list them by preference).
pub fn is_german(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .split(',')
        .find_map(|l| match l.trim().get(..2)?.to_ascii_lowercase().as_str() {
            "de" => Some(true),
            "en" => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

pub fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const STYLE: &str = "
:root { color-scheme: light dark; --bg: light-dark(#f1eff6, #16141c); --card: light-dark(#fff, #211e29);
  --text: light-dark(#1f1b2a, #ece9f3); --muted: light-dark(#625c70, #a8a2b6); --line: light-dark(#8b8499, #787186);
  --accent: light-dark(#5b3fc4, #b9a7ff); --on-accent: light-dark(#fff, #1c1433); --error: light-dark(#b3261e, #ffb4ab); }
* { box-sizing: border-box; margin: 0; }
body { min-height: 100dvh; display: grid; place-items: center; padding: 1.25rem; background: var(--bg);
  color: var(--text); font: 1rem/1.5 system-ui, sans-serif; }
main { width: 100%; max-width: 26rem; padding: 2rem; border-radius: 1rem; background: var(--card); display: grid; gap: 1rem; }
h1 { font-size: 1.25rem; line-height: 1.35; overflow-wrap: anywhere; }
p { color: var(--muted); }
form { display: grid; gap: .5rem; }
input { font: inherit; padding: .625rem .75rem; border: 1px solid var(--line); border-radius: .5rem; background: transparent;
  color: inherit; width: 100%; }
button, .button { font: inherit; font-weight: 600; padding: .75rem 1rem; border: 0; border-radius: .5rem; margin-top: .5rem;
  background: var(--accent); color: var(--on-accent); text-align: center; text-decoration: none; cursor: pointer; }
:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
.quiet { color: var(--accent); text-align: center; padding: .5rem; }
.error { color: var(--error); }
";

/// The page with `card` (HTML) on it. `form_action` is where its form may lead, redirects included (CSP sources).
pub fn page(status: StatusCode, lang: &str, card: &str, form_action: &str) -> Response {
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><head><meta charset="utf-8"><title>Caley</title>
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex, nofollow">
<link rel="icon" href="data:,"><style>{STYLE}</style></head><body><main>{card}</main></body></html>"#
    );
    let policy = format!(
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action {form_action}; base-uri 'none'; \
         frame-ancestors 'none'"
    );
    let mut response = (status, Html(html)).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::try_from(policy).expect("a policy without control characters"),
    );
    for (name, value) in [
        (header::CACHE_CONTROL, "private, no-store"),
        // (`no-referrer` would make a form's Origin `null`, which cross_site.rs refuses)
        (header::REFERRER_POLICY, "same-origin"),
        (header::VARY, "Accept-Language"),
        (
            header::HeaderName::from_static("x-robots-tag"),
            "noindex, nofollow",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}
