//! SQLite session store for `tower-sessions`.
//!
//! Replaces `tower-sessions-sqlx-store`, which has no release for sqlx 0.9.
//! Table layout and record encoding (MessagePack) match that crate, so
//! sessions created before the switch remain valid.

use async_trait::async_trait;
use axum::extract::Request;
use axum::middleware::Next;
use axum::response::Response;
use sqlx::{SqliteConnection, SqlitePool};
use time::{Duration, OffsetDateTime};
use tower_sessions::{
    Expiry, Session, SessionStore,
    session::{Id, Record},
    session_store,
};

/// How long a session nobody signed in with is kept (the page wanted, an OIDC sign-in under way): the
/// session layer's default. Anyone can make one per request, so it must not stay for days.
pub const SIGNED_OUT: Duration = Duration::hours(1);
/// How long a signed-in session is kept since it was last saved.
pub const SIGNED_IN: Duration = Duration::days(7);

/// Middleware inside the session layer: a signed-in session that is about to be saved gets
/// [`SIGNED_IN`]. tower-sessions keeps no expiry with a session: each request starts from the layer's
/// default and a save writes the expiry date (and the cookie's Max-Age) from it, so this is done on
/// every request that saves. A session that is not modified is not saved, and keeps the date its last
/// save gave it (as before).
pub async fn signed_in_expiry(request: Request, next: Next) -> Response {
    let session = request.extensions().get::<Session>().cloned();
    let response = next.run(request).await;
    if let Some(session) = session.filter(Session::is_modified) {
        // a modified session's record is loaded already: no read from the store here
        if let Ok(Some(_)) = session.get::<String>("user_id").await {
            session.set_expiry(Some(Expiry::OnInactivity(SIGNED_IN)));
        }
    }
    response
}

#[derive(Clone, Debug)]
pub struct SqliteStore {
    pool: SqlitePool,
}

fn backend_err(e: sqlx::Error) -> session_store::Error {
    session_store::Error::Backend(e.to_string())
}

fn encode(record: &Record) -> session_store::Result<Vec<u8>> {
    rmp_serde::to_vec(record).map_err(|e| session_store::Error::Encode(e.to_string()))
}

impl SqliteStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub async fn migrate(&self) -> sqlx::Result<()> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS tower_sessions (
                id TEXT PRIMARY KEY NOT NULL,
                data BLOB NOT NULL,
                expiry_date INTEGER NOT NULL
            )",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Deletes the sessions that have expired (`load` no longer returns them); how many there were.
    /// A session is also written for visitors who are not signed in (the page wanted, an OIDC sign-in
    /// under way), so without this the table only grows.
    pub async fn delete_expired(&self) -> sqlx::Result<u64> {
        let done = sqlx::query("DELETE FROM tower_sessions WHERE expiry_date <= ?")
            .bind(OffsetDateTime::now_utc())
            .execute(&self.pool)
            .await?;
        Ok(done.rows_affected())
    }

    /// Deletes the expired sessions now and then once an hour.
    pub fn spawn_cleanup(&self) {
        let store = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(60 * 60));
            loop {
                interval.tick().await;
                if let Err(e) = store.delete_expired().await {
                    eprintln!("[sessions] deleting expired sessions: {e}");
                }
            }
        });
    }

    /// Returns `false` if the ID is already taken.
    async fn try_create(
        conn: &mut SqliteConnection,
        record: &Record,
    ) -> session_store::Result<bool> {
        let res = sqlx::query(
            "INSERT OR ABORT INTO tower_sessions (id, data, expiry_date) VALUES (?, ?, ?)",
        )
        .bind(record.id.to_string())
        .bind(encode(record)?)
        .bind(record.expiry_date)
        .execute(conn)
        .await;

        match res {
            Ok(_) => Ok(true),
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Ok(false),
            Err(e) => Err(backend_err(e)),
        }
    }
}

#[async_trait]
impl SessionStore for SqliteStore {
    async fn create(&self, record: &mut Record) -> session_store::Result<()> {
        let mut tx = self
            .pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(backend_err)?;
        while !Self::try_create(&mut tx, record).await? {
            record.id = Id::default();
        }
        tx.commit().await.map_err(backend_err)?;
        Ok(())
    }

    async fn save(&self, record: &Record) -> session_store::Result<()> {
        sqlx::query(
            "INSERT INTO tower_sessions (id, data, expiry_date) VALUES (?, ?, ?)
             ON CONFLICT(id) DO UPDATE SET
               data = excluded.data,
               expiry_date = excluded.expiry_date",
        )
        .bind(record.id.to_string())
        .bind(encode(record)?)
        .bind(record.expiry_date)
        .execute(&self.pool)
        .await
        .map_err(backend_err)?;
        Ok(())
    }

    async fn load(&self, session_id: &Id) -> session_store::Result<Option<Record>> {
        let data: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT data FROM tower_sessions WHERE id = ? AND expiry_date > ?")
                .bind(session_id.to_string())
                .bind(OffsetDateTime::now_utc())
                .fetch_optional(&self.pool)
                .await
                .map_err(backend_err)?;

        data.map(|d| {
            rmp_serde::from_slice(&d).map_err(|e| session_store::Error::Decode(e.to_string()))
        })
        .transpose()
    }

    async fn delete(&self, session_id: &Id) -> session_store::Result<()> {
        sqlx::query("DELETE FROM tower_sessions WHERE id = ?")
            .bind(session_id.to_string())
            .execute(&self.pool)
            .await
            .map_err(backend_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use time::Duration;

    #[tokio::test]
    async fn expired_sessions_are_deleted() {
        // one connection: each connection to `sqlite::memory:` is a database of its own
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        let store = SqliteStore::new(pool.clone());
        store.migrate().await.unwrap();
        let record = |expires_in: Duration| Record {
            id: Id::default(),
            data: Default::default(),
            expiry_date: OffsetDateTime::now_utc() + expires_in,
        };
        let (old, live) = (record(Duration::minutes(-1)), record(Duration::days(7)));
        store.save(&old).await.unwrap();
        store.save(&live).await.unwrap();

        assert_eq!(store.delete_expired().await.unwrap(), 1);
        assert!(store.load(&live.id).await.unwrap().is_some());
        let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tower_sessions")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(left, 1);
        assert_eq!(store.delete_expired().await.unwrap(), 0);
    }

    // ── the whole app, its session layer over this store ──────────────────────────────────────────

    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    /// The app as `main` serves it, in demo mode (its sign-in) with OIDC on or off.
    async fn app(oidc_enabled: bool) -> (Router, SqlitePool) {
        let mut state = crate::jmap::api_tests::app_state().await;
        state.demo_mode = true;
        state.oidc_enabled = oidc_enabled;
        let store = SqliteStore::new(state.db.clone());
        store.migrate().await.unwrap();
        let db = state.db.clone();
        let static_dir = state.data_dir.to_str().unwrap().to_owned();
        (crate::app(state, store, &static_dir).unwrap(), db)
    }

    struct Answer {
        status: StatusCode,
        /// the session cookie set (`id=…`), and its Max-Age
        cookie: Option<(String, Option<i64>)>,
        body: String,
    }

    async fn send(app: &Router, method: &str, uri: &str, cookie: Option<&str>) -> Answer {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        let response = app
            .clone()
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let cookie = response
            .headers()
            .get("set-cookie")
            .map(|c| c.to_str().unwrap())
            .map(|c| {
                let c = tower_sessions::cookie::Cookie::parse(c.to_owned()).unwrap();
                let max_age = c.max_age().map(|a| a.whole_seconds());
                (format!("{}={}", c.name(), c.value()), max_age)
            });
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        Answer {
            status,
            cookie,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }

    /// The stored sessions' expiry dates, as seconds from now.
    async fn expiries(db: &SqlitePool) -> Vec<i64> {
        let dates: Vec<OffsetDateTime> =
            sqlx::query_scalar("SELECT expiry_date FROM tower_sessions")
                .fetch_all(db)
                .await
                .unwrap();
        let now = OffsetDateTime::now_utc();
        dates.iter().map(|d| (*d - now).whole_seconds()).collect()
    }

    fn about(seconds: i64, expected: Duration) -> bool {
        (seconds - expected.whole_seconds()).abs() < 60
    }

    async fn set_expiry(db: &SqlitePool, from_now: Duration) {
        sqlx::query("UPDATE tower_sessions SET expiry_date = ?")
            .bind(OffsetDateTime::now_utc() + from_now)
            .execute(db)
            .await
            .unwrap();
    }

    /// A session nobody signed in with lives an hour, on every request that saves it; from the sign-in on
    /// it has 7 days of inactivity, on later requests too; logout removes it.
    #[tokio::test]
    async fn a_session_lives_an_hour_until_the_sign_in() {
        let (app, db) = app(true).await;

        // a signed-out page: kept for after the sign-in, in a session of an hour
        let answer = send(&app, "GET", "/mail/?uid=3", None).await;
        assert_eq!(answer.status, StatusCode::TEMPORARY_REDIRECT);
        let (anonymous, max_age) = answer.cookie.unwrap();
        assert_eq!(max_age, Some(SIGNED_OUT.whole_seconds()));
        let [left] = expiries(&db).await[..] else {
            panic!("one session")
        };
        assert!(about(left, SIGNED_OUT), "{left}");

        // saved again by a later signed-out request: still an hour, never the default of before
        set_expiry(&db, Duration::minutes(10)).await;
        let answer = send(&app, "GET", "/de/calendar/", Some(&anonymous)).await;
        assert_eq!(answer.cookie.unwrap().1, Some(SIGNED_OUT.whole_seconds()));
        let [left] = expiries(&db).await[..] else {
            panic!("one session")
        };
        assert!(about(left, SIGNED_OUT), "{left}");
        // a request that changes nothing saves nothing
        set_expiry(&db, Duration::minutes(10)).await;
        assert_eq!(
            send(&app, "GET", "/api/user", Some(&anonymous))
                .await
                .status,
            StatusCode::UNAUTHORIZED
        );
        let [left] = expiries(&db).await[..] else {
            panic!("one session")
        };
        assert!(about(left, Duration::minutes(10)), "{left}");

        // the sign-in: a new session id, 7 days, the page kept before it
        let answer = send(&app, "POST", "/auth/login", Some(&anonymous)).await;
        assert_eq!(answer.status, StatusCode::OK);
        assert!(answer.body.contains("/de/calendar/"), "{}", answer.body);
        let (signed_in, max_age) = answer.cookie.unwrap();
        assert_ne!(signed_in, anonymous);
        assert_eq!(max_age, Some(SIGNED_IN.whole_seconds()));
        let [left] = expiries(&db).await[..] else {
            panic!("one session: the anonymous one is gone")
        };
        assert!(about(left, SIGNED_IN), "{left}");

        // later requests that save it keep it 7 days, sliding
        set_expiry(&db, Duration::days(2)).await;
        let answer = send(&app, "GET", "/tasks/", Some(&signed_in)).await;
        assert_eq!(answer.cookie.unwrap().1, Some(SIGNED_IN.whole_seconds()));
        let [left] = expiries(&db).await[..] else {
            panic!("one session")
        };
        assert!(about(left, SIGNED_IN), "{left}");
        // one that changes nothing saves nothing (as before: the date of the last save stays)
        set_expiry(&db, Duration::days(2)).await;
        let answer = send(&app, "GET", "/tasks/", Some(&signed_in)).await;
        assert!(answer.cookie.is_none());
        let [left] = expiries(&db).await[..] else {
            panic!("one session")
        };
        assert!(about(left, Duration::days(2)), "{left}");
        let user = send(&app, "GET", "/api/user", Some(&signed_in)).await;
        assert_eq!(user.status, StatusCode::OK);
        let token: serde_json::Value = serde_json::from_str(&user.body).unwrap();
        assert_eq!(token["id"].as_str().unwrap().len(), 22);
        let token = token["logout_token"].as_str().unwrap().to_owned();
        let [left] = expiries(&db).await[..] else {
            panic!("one session")
        };
        assert!(about(left, Duration::days(2)), "{left}");

        // logout: the session and its cookie are gone
        let answer = send(&app, "GET", &format!("/logout?t={token}"), Some(&signed_in)).await;
        assert_eq!(answer.status, StatusCode::SEE_OTHER);
        assert_eq!(answer.cookie.unwrap().1, Some(0));
        assert!(expiries(&db).await.is_empty());
    }

    /// Signed-out requests that need nothing kept store no session: each would be a free row.
    #[tokio::test]
    async fn signed_out_requests_store_no_session_unless_a_page_is_kept() {
        for oidc in [true, false] {
            let (app, db) = app(oidc).await;
            for (method, uri) in [
                ("GET", "/"),
                ("GET", "/de/"),
                ("GET", "/?next=%2F"),
                ("GET", "/api/auth/config"),
                ("GET", "/assets/index-abcdefgh.js"),
                ("GET", "/icons/x.png"),
                ("GET", "/favicon.ico"),
                ("GET", "/site.webmanifest"),
                ("GET", "/api/user"),
                ("GET", "/api/calendars"),
                ("POST", "/api/calendar/toggle"),
                ("GET", "/no-such-page"),
                ("GET", "/logout"),
                ("GET", "/auth/oidc"),
                ("POST", "/api/push/webhook?token=x"),
            ] {
                let answer = send(&app, method, uri, None).await;
                assert!(answer.cookie.is_none(), "{method} {uri} (oidc {oidc})");
                assert!(
                    expiries(&db).await.is_empty(),
                    "{method} {uri} (oidc {oidc})"
                );
            }
            // a page wanted is kept, an hour (without OIDC by the login page it is sent to)
            let page = if oidc { "/mail/" } else { "/?next=%2Fmail%2F" };
            send(&app, "GET", page, None).await;
            let [left] = expiries(&db).await[..] else {
                panic!("one session")
            };
            assert!(about(left, SIGNED_OUT), "{left}");
        }
    }
}
