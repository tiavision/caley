//! Gives the database file's empty space back to the disk. SQLite keeps the pages that deleted data leaves for new
//! data and never makes the file smaller by itself: a server that ran while the mails' bodies were still in the
//! database (migrations 0022, 0028) can have a file several times as large as what is in it.

use sqlx::{Connection, SqliteConnection, SqlitePool};
use std::path::Path;

/// Compacted only when at least this much is empty, and at least a quarter of the file: less is soon used again.
const MIN_FREE_BYTES: i64 = 32 << 20;

/// In `app_config` from before the file is compacted until the search indexes are built again.
const PENDING: &str = "compact_pending";

/// In `app_config`: how many pages the last compaction left empty itself (the old search indexes' pages, once they
/// were built again). Not counted, or a database that is mostly search index would be compacted at every start.
const LEFT: &str = "compact_left";

/// Compacts the database at `path` when much of it is empty; at startup, before anything else uses it. What goes
/// wrong is logged and never keeps the server from starting: `VACUUM` changes everything or nothing. An error is
/// returned only when the search indexes could not be built again.
pub async fn compact(pool: &SqlitePool, path: &str) -> anyhow::Result<()> {
    compact_from(pool, path, MIN_FREE_BYTES).await
}

async fn compact_from(pool: &SqlitePool, path: &str, min_free: i64) -> anyhow::Result<()> {
    let mut conn = pool.acquire().await?;

    // stopped between the two steps the last time
    if is_pending(&mut conn).await? {
        rebuild_search(&mut conn).await?;
    }

    let page: i64 = pragma(&mut conn, "PRAGMA page_size").await?;
    let pages: i64 = pragma(&mut conn, "PRAGMA page_count").await?;
    let free: i64 = pragma(&mut conn, "PRAGMA freelist_count").await?;
    let left: i64 =
        sqlx::query_scalar("SELECT CAST(value AS INTEGER) FROM app_config WHERE key = ?")
            .bind(LEFT)
            .fetch_optional(&mut *conn)
            .await?
            .unwrap_or(0);
    let gained = free - left;
    if gained * page < min_free || gained * 4 < pages {
        return Ok(());
    }

    println!(
        "[db] {} of {} MB are empty, compacting the database…",
        free * page / 1_000_000,
        pages * page / 1_000_000
    );
    if let Err(e) = vacuum(&mut conn, path).await {
        eprintln!("[db] not compacted (it needs free disk space for a copy): {e}");
        // the database is as it was, its indexes too (a note that cannot be taken back costs a rebuild)
        if let Err(e) = sqlx::query("DELETE FROM app_config WHERE key = ?")
            .bind(PENDING)
            .execute(&mut *conn)
            .await
        {
            eprintln!("[db] {e}");
        }
        return Ok(());
    }
    // first, so that the rebuild has the room this gives back
    checkpoint(&mut conn).await;
    rebuild_search(&mut conn).await?;
    let left: i64 = pragma(&mut conn, "PRAGMA freelist_count").await?;
    sqlx::query("INSERT OR REPLACE INTO app_config(key, value) VALUES(?, ?)")
        .bind(LEFT)
        .bind(left.to_string())
        .execute(&mut *conn)
        .await?;
    checkpoint(&mut conn).await;
    let pages: i64 = pragma(&mut conn, "PRAGMA page_count").await?;
    println!("[db] the database has {} MB now", pages * page / 1_000_000);
    Ok(())
}

/// The compacted database is in the write-ahead log until a checkpoint, which is what makes the file smaller.
async fn checkpoint(conn: &mut SqliteConnection) {
    if let Err(e) = sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(conn)
        .await
    {
        eprintln!("[db] checkpoint after compacting: {e}");
    }
}

async fn pragma(conn: &mut SqliteConnection, sql: &'static str) -> sqlx::Result<i64> {
    sqlx::query_scalar(sql).fetch_one(conn).await
}

async fn is_pending(conn: &mut SqliteConnection) -> sqlx::Result<bool> {
    let row: Option<i64> = sqlx::query_scalar("SELECT 1 FROM app_config WHERE key = ?")
        .bind(PENDING)
        .fetch_optional(conn)
        .await?;
    Ok(row.is_some())
}

async fn vacuum(conn: &mut SqliteConnection, path: &str) -> sqlx::Result<()> {
    sqlx::query("INSERT OR REPLACE INTO app_config(key, value) VALUES(?, '1')")
        .bind(PENDING)
        .execute(&mut *conn)
        .await?;
    // VACUUM writes its copy to SQLite's directory for temporary files. The image has no /tmp, and what the
    // container may write to besides the data is not known: beside the database there is room, if anywhere.
    let dir = Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .to_string_lossy()
        .replace('\'', "''");
    set_temp_dir(conn, &dir).await?;
    let done = sqlx::query("VACUUM").execute(&mut *conn).await;
    // no failure of the VACUUM, whose outcome decides whether the indexes are built again
    if let Err(e) = set_temp_dir(conn, "").await {
        eprintln!("[db] temporary directory not reset: {e}");
    }
    done.map(|_| ())
}

async fn set_temp_dir(conn: &mut SqliteConnection, dir: &str) -> sqlx::Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "PRAGMA temp_store_directory = '{dir}'"
    )))
    .execute(conn)
    .await?;
    Ok(())
}

/// The search indexes name their rows by rowid, and VACUUM may number the rows of a table anew that has no INTEGER
/// PRIMARY KEY, as `cached_messages` and `cached_events`: a search would then find other mails than it should.
async fn rebuild_search(conn: &mut SqliteConnection) -> sqlx::Result<()> {
    let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query("INSERT INTO events_fts(events_fts) VALUES('rebuild')")
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO messages_fts(messages_fts) VALUES('rebuild')")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM app_config WHERE key = ?")
        .bind(PENDING)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database file with 300 mails of which all but the last 20 were deleted, in a directory with a quote.
    async fn emptied() -> (SqlitePool, String) {
        let dir = std::env::temp_dir().join(format!("caley-comp'act-{}", uuid::Uuid::new_v4()));
        let path = dir.join("t.db").to_str().unwrap().to_owned();
        let db = crate::db::init_db(&path).await.unwrap();
        crate::db::ensure_user(&db, "u@example", None)
            .await
            .unwrap();
        // only the mails matter here, not whose they are
        let mut conn = db.acquire().await.unwrap();
        sqlx::query("PRAGMA foreign_keys = OFF")
            .execute(&mut *conn)
            .await
            .unwrap();
        for uid in 0..300 {
            sqlx::query("INSERT INTO cached_messages (account_id, mailbox, uid, body_idx) VALUES ('a', 'INBOX', ?, ?)")
                .bind(uid)
                .bind(format!("word{uid} {}", "filler ".repeat(2000)))
                .execute(&mut *conn)
                .await
                .unwrap();
        }
        sqlx::query("DELETE FROM cached_messages WHERE uid < 280")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&mut *conn)
            .await
            .unwrap();
        drop(conn);
        (db, path)
    }

    async fn found(db: &SqlitePool, word: &str) -> Vec<i64> {
        sqlx::query_scalar(
            "SELECT m.uid FROM messages_fts f JOIN cached_messages m ON m.rowid = f.rowid WHERE messages_fts MATCH ?",
        )
        .bind(word)
        .fetch_all(db)
        .await
        .unwrap()
    }

    async fn pending(db: &SqlitePool) -> bool {
        is_pending(&mut *db.acquire().await.unwrap()).await.unwrap()
    }

    #[tokio::test]
    async fn an_emptied_database_gets_a_smaller_file_and_is_searched_as_before() {
        let (db, path) = emptied().await;
        let before = std::fs::metadata(&path).unwrap().len();

        compact_from(&db, &path, 1 << 20).await.unwrap();

        let after = std::fs::metadata(&path).unwrap().len();
        assert!(after * 3 < before, "{before} bytes, then {after}");
        assert_eq!(found(&db, "word290").await, [290]);
        assert_eq!(found(&db, "word10").await, Vec::<i64>::new());
        assert!(!pending(&db).await);
        // nothing of the copy stays beside the database
        let mut left: Vec<_> = std::fs::read_dir(Path::new(&path).parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["t.db", "t.db-shm", "t.db-wal"]);
        // what the rebuilt index left empty is no reason to do it again
        let free = |db: SqlitePool| async move {
            sqlx::query_scalar::<_, i64>("PRAGMA freelist_count")
                .fetch_one(&db)
                .await
                .unwrap()
        };
        let left = free(db.clone()).await;
        assert!(left > 0);
        compact_from(&db, &path, 1).await.unwrap();
        assert_eq!(free(db.clone()).await, left);
        // the triggers still keep the index
        sqlx::query("DELETE FROM cached_messages WHERE uid = 290")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(found(&db, "word290").await, Vec::<i64>::new());
    }

    #[tokio::test]
    async fn little_empty_space_is_left_alone() {
        let (db, path) = emptied().await;
        let before = std::fs::metadata(&path).unwrap().len();

        compact(&db, &path).await.unwrap();

        assert_eq!(std::fs::metadata(&path).unwrap().len(), before);
    }

    /// Stopped after VACUUM: the next start builds the indexes again, whatever the file's empty space.
    #[tokio::test]
    async fn an_interrupted_compaction_is_finished_at_the_next_start() {
        let (db, path) = emptied().await;
        sqlx::query("INSERT INTO app_config(key, value) VALUES(?, '1')")
            .bind(PENDING)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO messages_fts(messages_fts) VALUES('delete-all')")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(found(&db, "word290").await, Vec::<i64>::new());

        compact(&db, &path).await.unwrap();

        assert_eq!(found(&db, "word290").await, [290]);
        assert!(!pending(&db).await);
    }

    /// No room for the copy: the database stays as it was, and the server starts.
    #[tokio::test]
    async fn a_failed_compaction_changes_nothing() {
        let (db, path) = emptied().await;

        compact_from(&db, "/nowhere/at/all/t.db", 1 << 20)
            .await
            .unwrap();

        assert!(std::fs::metadata(&path).unwrap().len() > 1 << 20);
        assert_eq!(found(&db, "word290").await, [290]);
        assert!(!pending(&db).await);
    }
}
