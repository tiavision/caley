//! `/f/<id>`: a file sent as a link, for whoever has the link. Outside the sessions and the sign-in, and the only paths a
//! proxy with a sign-in of its own must let through for it (README): the page loads nothing else, no script, no style, no
//! font. It names the file and downloads it when asked (mail scanners open links, and see a page).
//!
//! A link that never was, has ended or was withdrawn is the same 404. A file is always a download, never shown on
//! Caley's origin. With a password, the form's answer is a redirect to the download with a key that lasts a while.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::{Form, Router};
use chrono::Datelike;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use sha2::Sha256;
use sqlx::Row;

use super::dav::parse_path;
use super::{COLUMNS, Files, Storage, database_error, demo, download, download_bytes, now, read};
use crate::oidc::AppState;

/// How long a password given once is good for: a download broken off can go on.
const KEY_LASTS_SECS: i64 = 6 * 3600;

pub(crate) fn open_routes() -> Router<AppState> {
    Router::new()
        .route("/f/{id}", get(page).post(with_password))
        .route("/f/{id}/download", get(download_file))
}

/// A file whose link works.
struct Linked {
    id: String,
    name: String,
    size: i64,
    expires_at: i64,
    folder: String,
    password: Option<String>,
    storage: Storage,
}

async fn linked(state: &AppState, id: &str) -> anyhow::Result<Option<Linked>> {
    let columns = COLUMNS.replace("password", "s.password AS password");
    let columns = columns.replace("storage_id", "s.storage_id AS storage_id");
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {columns}, f.id, f.name, f.size, f.expires_at, f.folder, f.password AS asked
         FROM shared_files f JOIN storages s ON s.storage_id = f.storage_id
         WHERE f.id = ? AND f.expires_at > ?"
    )))
    .bind(id)
    .bind(now())
    .fetch_optional(&state.db)
    .await?;
    row.map(|row| {
        Ok(Linked {
            id: row.get("id"),
            name: row.get("name"),
            size: row.get("size"),
            expires_at: row.get("expires_at"),
            folder: row.get("folder"),
            password: row
                .get::<Option<&str>, _>("asked")
                .map(|p| crate::crypto::decrypt(p, &state.encryption_key))
                .transpose()?,
            storage: read(&row, &state.encryption_key)?,
        })
    })
    .transpose()
}

async fn page(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let words = Words::of(&headers);
    match linked(&state, &id).await {
        Ok(Some(file)) => shown(StatusCode::OK, words, &file_card(words, &file, None)),
        Ok(None) => gone(words),
        Err(e) => database_error(e),
    }
}

#[derive(Deserialize)]
struct PasswordForm {
    #[serde(default)]
    password: String,
}

async fn with_password(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Response {
    let words = Words::of(&headers);
    let file = match linked(&state, &id).await {
        Ok(Some(file)) => file,
        Ok(None) => return gone(words),
        Err(e) => return database_error(e),
    };
    let Some(password) = &file.password else {
        return Redirect::to(&format!("/f/{id}/download")).into_response();
    };
    if !state.visitors.may_try(&id) {
        let card = file_card(words, &file, Some(words.too_many_tries));
        return shown(StatusCode::TOO_MANY_REQUESTS, words, &card);
    }
    // (compared as MACs, which takes as long for any wrong one)
    let given = mac(&state, &["password", &form.password]).finalize();
    if mac(&state, &["password", password])
        .verify(&given.into_bytes())
        .is_err()
    {
        state.visitors.was_wrong(&id);
        let card = file_card(words, &file, Some(words.wrong_password));
        return shown(StatusCode::FORBIDDEN, words, &card);
    }
    let until = now() + KEY_LASTS_SECS;
    let key = key_mac(&state, &file, until).finalize().into_bytes();
    let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
    Redirect::to(&format!("/f/{id}/download?until={until}&key={key}")).into_response()
}

fn mac(state: &AppState, parts: &[&str]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(&state.encryption_key).expect("any key length");
    mac.update(b"caley shared file");
    for part in parts {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part.as_bytes());
    }
    mac
}

/// The key of a download: of this file, with the password it has now, until then.
fn key_mac(state: &AppState, file: &Linked, until: i64) -> Hmac<Sha256> {
    let password = file.password.as_deref().unwrap_or_default();
    mac(state, &["key", &file.id, password, &until.to_string()])
}

#[derive(Deserialize)]
struct KeyQuery {
    #[serde(default)]
    until: i64,
    #[serde(default)]
    key: String,
}

/// The part of the file asked for (a download that goes on). Several at once would be answered in a shape of their own
/// (`multipart/byteranges`), and may cost the storage much: those get the whole file, as RFC 9110 allows.
fn one_range(headers: &HeaderMap) -> Option<&HeaderValue> {
    headers
        .get(header::RANGE)
        .filter(|r| r.to_str().is_ok_and(|r| !r.contains(',')))
}

async fn download_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<KeyQuery>,
    headers: HeaderMap,
) -> Response {
    let words = Words::of(&headers);
    let file = match linked(&state, &id).await {
        Ok(Some(file)) => file,
        Ok(None) => return gone(words),
        Err(e) => return database_error(e),
    };
    if file.password.is_some() {
        let key: Option<Vec<u8>> = (q.key.len() == 64 && q.key.is_ascii())
            .then(|| {
                (0..32)
                    .map(|i| u8::from_str_radix(&q.key[2 * i..2 * i + 2], 16).ok())
                    .collect()
            })
            .flatten();
        let fits = q.until > now()
            && key.is_some_and(|key| key_mac(&state, &file, q.until).verify_slice(&key).is_ok());
        if !fits {
            return Redirect::to(&format!("/f/{id}")).into_response();
        }
    }
    let Some(place) = state.visitors.place(&id) else {
        return failed(StatusCode::SERVICE_UNAVAILABLE, words, words.busy);
    };
    let mut path = parse_path(&file.folder).unwrap_or_default();
    path.push(file.name.clone());
    let answer = async {
        match Files::of(&file.storage, &state.sync_manager.servers, state.demo_mode)? {
            Files::Dav(dav) => {
                let answer = dav.get(&path, one_range(&headers)).await?;
                Ok(download(answer, &file.name, place))
            }
            Files::Demo => Ok(download_bytes(demo::DOWNLOAD.into(), &file.name)),
        }
    };
    match answer.await {
        Ok(response) => response,
        Err(e) => {
            let e: super::DavError = e;
            eprintln!("[storage] a download by link: {e}");
            if e.is_missing() {
                gone(words)
            } else {
                failed(StatusCode::BAD_GATEWAY, words, words.unreachable)
            }
        }
    }
}

// ── The page ─────────────────────────────────────────────────────────────────

struct Words {
    lang: &'static str,
    download: &'static str,
    until: &'static str,
    password: &'static str,
    wrong_password: &'static str,
    too_many_tries: &'static str,
    gone_title: &'static str,
    gone: &'static str,
    failed_title: &'static str,
    busy: &'static str,
    unreachable: &'static str,
    months: [&'static str; 12],
}

static ENGLISH: Words = Words {
    lang: "en",
    download: "Download",
    until: "Available until",
    password: "Password",
    wrong_password: "That is not the password.",
    too_many_tries: "Too many wrong passwords. Try again in a quarter of an hour.",
    gone_title: "This file is not available",
    gone: "The link has expired, was withdrawn, or is not complete. Ask whoever sent it to you for a new one.",
    failed_title: "The download did not start",
    busy: "Too many downloads are running at the moment. Try again in a few minutes.",
    unreachable: "The file cannot be reached at the moment. Try again later.",
    months: [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ],
};

static GERMAN: Words = Words {
    lang: "de",
    download: "Herunterladen",
    until: "Verfügbar bis",
    password: "Passwort",
    wrong_password: "Das ist nicht das Passwort.",
    too_many_tries: "Zu viele falsche Passwörter. Bitte in einer Viertelstunde erneut versuchen.",
    gone_title: "Diese Datei ist nicht verfügbar",
    gone: "Der Link ist abgelaufen, wurde zurückgezogen oder ist nicht vollständig. Bitte beim Absender nach einem neuen fragen.",
    failed_title: "Der Download hat nicht begonnen",
    busy: "Im Moment laufen zu viele Downloads. Bitte in ein paar Minuten erneut versuchen.",
    unreachable: "Die Datei ist im Moment nicht erreichbar. Bitte später erneut versuchen.",
    months: [
        "Januar",
        "Februar",
        "März",
        "April",
        "Mai",
        "Juni",
        "Juli",
        "August",
        "September",
        "Oktober",
        "November",
        "Dezember",
    ],
};

impl Words {
    /// In the first language of the browser's that Caley has (browsers list them by preference).
    fn of(headers: &HeaderMap) -> &'static Words {
        headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .split(',')
            .find_map(|l| match l.trim().get(..2)?.to_ascii_lowercase().as_str() {
                "de" => Some(&GERMAN),
                "en" => Some(&ENGLISH),
                _ => None,
            })
            .unwrap_or(&ENGLISH)
    }

    fn day(&self, at: i64) -> String {
        let day = chrono::DateTime::from_timestamp(at, 0).unwrap_or_default();
        let month = self.months[day.month0() as usize];
        let dot = if self.lang == "de" { "." } else { "" };
        format!("{}{dot} {month} {}", day.day(), day.year())
    }

    /// As the pages write sizes (`formatSize`).
    fn size(&self, bytes: i64) -> String {
        let bytes = bytes as f64;
        let (value, unit) = match bytes {
            b if b < 1024.0 => return format!("{b} B"),
            b if b < 1024.0 * 1024.0 => (b / 1024.0, "KB"),
            b if b < 1024.0 * 1024.0 * 1024.0 => (b / 1024.0 / 1024.0, "MB"),
            b => (b / 1024.0 / 1024.0 / 1024.0, "GB"),
        };
        let text = format!("{value:.1} {unit}");
        if self.lang == "de" {
            text.replace('.', ",")
        } else {
            text
        }
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn file_card(words: &Words, file: &Linked, error: Option<&str>) -> String {
    let id = escaped(&file.id);
    let action = if file.password.is_some() {
        let error = error.map_or(String::new(), |e| {
            format!(r#"<p class="error" role="alert">{}</p>"#, escaped(e))
        });
        format!(
            r#"<form method="post" action="/f/{id}"><label for="password">{}</label>
<input id="password" name="password" type="password" autocomplete="off" required autofocus>{error}
<button>{}</button></form>"#,
            words.password, words.download
        )
    } else {
        format!(
            r#"<a class="button" href="/f/{id}/download">{}</a>"#,
            words.download
        )
    };
    format!(
        r#"<h1><bdi>{}</bdi></h1><p>{} · {} {}</p>{action}"#,
        escaped(&file.name),
        words.size(file.size),
        words.until,
        words.day(file.expires_at),
    )
}

fn gone(words: &Words) -> Response {
    let card = format!("<h1>{}</h1><p>{}</p>", words.gone_title, words.gone);
    shown(StatusCode::NOT_FOUND, words, &card)
}

fn failed(status: StatusCode, words: &Words, why: &str) -> Response {
    let card = format!("<h1>{}</h1><p>{why}</p>", words.failed_title);
    shown(status, words, &card)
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
.error { color: var(--error); }
";

fn shown(status: StatusCode, words: &Words, card: &str) -> Response {
    let html = format!(
        r#"<!doctype html><html lang="{}"><head><meta charset="utf-8"><title>Caley</title>
<meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex, nofollow">
<link rel="icon" href="data:,"><style>{STYLE}</style></head><body><main>{card}</main></body></html>"#,
        words.lang
    );
    let mut response = (status, Html(html)).into_response();
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CACHE_CONTROL, "private, no-store"),
        // (`no-referrer` would make the password form's Origin `null`, which cross_site.rs refuses)
        (header::REFERRER_POLICY, "same-origin"),
        (header::VARY, "Accept-Language"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'self'; base-uri 'none'; \
             frame-ancestors 'none'",
        ),
        (
            header::HeaderName::from_static("x-robots-tag"),
            "noindex, nofollow",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}
