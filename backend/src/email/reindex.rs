//! The mails' texts indexed again when what the index is made with has changed (another `SEARCH_MODE`, a stemmer that
//! stems differently): from the sources on the disk, nothing is asked of a mail server. It takes longer than a start
//! may (every source is decompressed and parsed), so it runs beside the server, and goes on after a restart where it
//! was. Until it is done, a search can miss a mail it has not come to.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

use super::source::{self, SourceError};
use crate::email_db::MailAccountId;
use crate::search::SearchMode;

/// In `app_config` while there are texts to index again: the last message done (`Option<After>` as JSON).
const PENDING: &str = "mail_texts_pending";

/// How many messages are done before the place is kept.
const BATCH: i64 = 100;

/// A message, by its primary key, which is the order they are done in.
#[derive(Serialize, Deserialize, sqlx::FromRow)]
struct After {
    account_id: String,
    mailbox: String,
    uid: i64,
}

/// Has every stored text indexed again, from the first one.
pub(crate) async fn request(conn: &mut SqliteConnection) -> sqlx::Result<()> {
    keep(conn, None).await
}

async fn keep(conn: &mut SqliteConnection, after: Option<&After>) -> sqlx::Result<()> {
    let value = serde_json::to_string(&after).map_err(|e| sqlx::Error::Encode(e.into()))?;
    sqlx::query("INSERT OR REPLACE INTO app_config(key, value) VALUES(?, ?)")
        .bind(PENDING)
        .bind(value)
        .execute(conn)
        .await?;
    Ok(())
}

/// Does what was requested, if anything was, in the background.
pub(crate) fn spawn(db: SqlitePool, data_dir: PathBuf, mode: SearchMode) {
    tokio::spawn(async move {
        match run(&db, &data_dir, &mode).await {
            Ok(None) => {}
            Ok(Some(n)) => println!("[search] the mails' texts are indexed again ({n} changed)"),
            // the next start goes on from the place kept
            Err(e) => eprintln!("[search] indexing the mails' texts again: {e}"),
        }
    });
}

/// How many texts changed; None when nothing was requested.
async fn run(db: &SqlitePool, data_dir: &Path, mode: &SearchMode) -> anyhow::Result<Option<u64>> {
    let pending: Option<String> = sqlx::query_scalar("SELECT value FROM app_config WHERE key = ?")
        .bind(PENDING)
        .fetch_optional(db)
        .await?;
    let Some(pending) = pending else {
        return Ok(None);
    };
    // (a place that cannot be read: from the first one)
    let mut after: Option<After> = serde_json::from_str(&pending).unwrap_or(None);
    println!("[search] indexing the mails' texts again in the background…");
    let mut changed = 0;
    loop {
        let (account, mailbox, uid) = match &after {
            Some(a) => (a.account_id.as_str(), a.mailbox.as_str(), a.uid),
            None => ("", "", -1),
        };
        // without those whose source is still to be fetched (NULL) and those without a text (encrypted ones)
        let batch: Vec<After> = sqlx::query_as(
            "SELECT account_id, mailbox, uid FROM cached_messages
             WHERE (account_id, mailbox, uid) > (?, ?, ?) AND body_idx <> ''
             ORDER BY account_id, mailbox, uid LIMIT ?",
        )
        .bind(account)
        .bind(mailbox)
        .bind(uid)
        .bind(BATCH)
        .fetch_all(db)
        .await?;
        for message in &batch {
            changed += u64::from(index(db, data_dir, mode, message).await?);
        }
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
        let Some(last) = batch.into_iter().last() else {
            sqlx::query("DELETE FROM app_config WHERE key = ?")
                .bind(PENDING)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(Some(changed));
        };
        keep(&mut tx, Some(&last)).await?;
        tx.commit().await?;
        after = Some(last);
    }
}

/// Indexes one message's text again; whether that changed it. One whose source cannot be read stays as it is.
async fn index(
    db: &SqlitePool,
    data_dir: &Path,
    mode: &SearchMode,
    m: &After,
) -> anyhow::Result<bool> {
    let before: Option<Option<String>> = sqlx::query_scalar(
        "SELECT body_idx FROM cached_messages WHERE account_id = ? AND mailbox = ? AND uid = ?",
    )
    .bind(&m.account_id)
    .bind(&m.mailbox)
    .bind(m.uid)
    .fetch_optional(db)
    .await?;
    let (Some(Some(before)), Ok(uid)) = (before, u32::try_from(m.uid)) else {
        return Ok(false);
    };
    let path = crate::email_sync::eml_path(
        data_dir,
        MailAccountId::internal(&m.account_id),
        &m.mailbox,
        uid,
    );
    let mode = mode.clone();
    let read = source::with_source_once(path, move |raw| {
        crate::imap_client::parse_body_bytes(raw)
            .map(|(body, _, _)| mode.normalize_text(&body.search_text))
    })
    .await;
    let text = match read {
        Ok(Ok(text)) => text,
        Err(SourceError::Missing) => return Ok(false),
        Ok(Err(e)) => {
            eprintln!("[search] a mail's text stays as it was indexed: {e}");
            return Ok(false);
        }
        Err(e) => {
            eprintln!("[search] a mail's text stays as it was indexed: {e}");
            return Ok(false);
        }
    };
    if text == before {
        return Ok(false);
    }
    // only over the text it replaces: the sync may have stored another message there meanwhile
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let done = sqlx::query(
        "UPDATE cached_messages SET body_idx = ?
         WHERE account_id = ? AND mailbox = ? AND uid = ? AND body_idx = ?",
    )
    .bind(text)
    .bind(&m.account_id)
    .bind(&m.mailbox)
    .bind(m.uid)
    .bind(before)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn search(db: &SqlitePool, mode: &SearchMode, q: &str) -> Vec<i64> {
        sqlx::query_scalar(
            "SELECT m.uid FROM messages_fts f JOIN cached_messages m ON m.rowid = f.rowid
             WHERE messages_fts MATCH ? ORDER BY m.uid",
        )
        .bind(mode.build_fts_query(q))
        .fetch_all(db)
        .await
        .unwrap()
    }

    async fn stored(db: &SqlitePool) -> (Option<String>, Option<String>) {
        let value = |key: &'static str| async move {
            sqlx::query_scalar("SELECT value FROM app_config WHERE key = ?")
                .bind(key)
                .fetch_optional(db)
                .await
                .unwrap()
        };
        (value("search_mode").await, value(PENDING).await)
    }

    /// An index whose stems are of an earlier stemmer (as version 1 wrote them, under the bare name) is made again
    /// at the next start, the mails' texts included, and so is one of another SEARCH_MODE.
    #[tokio::test]
    async fn mail_texts_follow_the_stemmer_and_the_mode() {
        let dir = std::env::temp_dir().join(format!("caley-reindex-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::init_db(dir.join("t.db").to_str().unwrap())
            .await
            .unwrap();
        // one connection keeps the pragma for the fixture's rows, which have no account
        let mut conn = db.acquire().await.unwrap();
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&mut *conn)
            .await
            .unwrap();
        // more than a batch, in two mailboxes; what version 1 made of "Lehrerinnen in Koeln"
        for (mailbox, uids) in [("Archive", 1..=(BATCH + 20)), ("INBOX", 1000..=1002)] {
            for uid in uids {
                sqlx::query("INSERT INTO cached_messages (account_id, mailbox, uid, subject, body_idx) VALUES ('a', ?, ?, 'Hallo', 'lehrerinn in koeln')")
                    .bind(mailbox)
                    .bind(uid)
                    .execute(&mut *conn)
                    .await
                    .unwrap();
                let path = crate::email_sync::eml_path(
                    &dir,
                    MailAccountId::internal("a"),
                    mailbox,
                    uid as u32,
                );
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                let mail =
                    b"Subject: Hallo\r\nContent-Type: text/plain\r\n\r\nLehrerinnen in Koeln";
                std::fs::write(path, zstd::encode_all(&mail[..], 3).unwrap()).unwrap();
            }
        }
        // not fetched yet; encrypted; its source gone
        sqlx::query("INSERT INTO cached_messages (account_id, mailbox, uid, body_idx) VALUES ('a', 'INBOX', 2000, NULL), ('a', 'INBOX', 2001, ''), ('a', 'INBOX', 2002, 'lehrerinn')")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query(
            "INSERT OR REPLACE INTO app_config(key, value) VALUES('search_mode', 'German')",
        )
        .execute(&mut *conn)
        .await
        .unwrap();
        drop(conn);

        let german: SearchMode = "German".parse().unwrap();
        assert!(search(&db, &german, "Köln Lehrer").await.is_empty());
        crate::db::ensure_fts_schema(&db, &german).await.unwrap();
        assert_eq!(
            stored(&db).await,
            (Some("German/2+cc".into()), Some("null".into()))
        );
        assert_eq!(run(&db, &dir, &german).await.unwrap(), Some(123));
        assert_eq!(search(&db, &german, "Köln Lehrer").await.len(), 123);
        assert_eq!(stored(&db).await, (Some("German/2+cc".into()), None));
        let kept: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT body_idx FROM cached_messages WHERE uid >= 2000 ORDER BY uid",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            kept,
            [None, Some(String::new()), Some("lehrerinn".to_owned())]
        );

        // the next start has nothing to do
        crate::db::ensure_fts_schema(&db, &german).await.unwrap();
        assert_eq!(run(&db, &dir, &german).await.unwrap(), None);

        // another mode; stopped after a batch, it goes on from there
        let plain = SearchMode::Default;
        crate::db::ensure_fts_schema(&db, &plain).await.unwrap();
        let mut conn = db.acquire().await.unwrap();
        let place = After {
            account_id: "a".into(),
            mailbox: "Archive".into(),
            uid: BATCH,
        };
        keep(&mut conn, Some(&place)).await.unwrap();
        drop(conn);
        assert_eq!(run(&db, &dir, &plain).await.unwrap(), Some(23));
        assert_eq!(search(&db, &plain, "Lehrerinnen").await.len(), 23);

        // these two index a text as it is: nothing to read again
        crate::db::ensure_fts_schema(&db, &SearchMode::Trigram)
            .await
            .unwrap();
        assert_eq!(stored(&db).await, (Some("trigram+cc".into()), None));
        assert_eq!(
            search(&db, &SearchMode::Trigram, "ehrerinn").await.len(),
            24
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
