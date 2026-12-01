//! Which mailboxes' unread messages are counted (`cached_mailboxes.show_unread`).

use super::*;

const USER: &str = "user@example.com";
const ACC: &str = "acc";

async fn pool() -> SqlitePool {
    let dir = std::env::temp_dir().join(format!("caley-unread-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::db::init_db(dir.join("t.db").to_str().unwrap())
        .await
        .unwrap();
    crate::db::ensure_user(&db, USER, None).await.unwrap();
    let imap = AccountProtocol {
        protocol: "imap",
        jmap_url: None,
        auth: "password",
        oauth_client_id: None,
        oauth_client_secret: None,
    };
    upsert_account(
        &db,
        USER,
        ACC,
        "Acc",
        "127.0.0.1",
        1,
        "u",
        "p",
        false,
        None,
        None,
        &imap,
        &[7; 32],
    )
    .await
    .unwrap();
    for (mailbox, uid) in [
        ("INBOX", 1),
        ("INBOX.Trash", 2),
        ("Junk", 3),
        ("Rejects", 4),
    ] {
        upsert_mailbox(&db, ACC, mailbox, Some("."), Some(1), true)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO cached_messages (account_id, mailbox, uid, flags, is_unread) VALUES (?, ?, ?, '[]', 1)",
        )
        .bind(ACC)
        .bind(mailbox)
        .bind(uid)
        .execute(&db)
        .await
        .unwrap();
    }
    create_virtual_folder(&db, "all", USER, "All", &[(None, None)], false, false)
        .await
        .unwrap();
    db
}

async fn counted(db: &SqlitePool) -> (Vec<String>, i64) {
    let boxes = get_unread_counts(db, USER)
        .await
        .unwrap()
        .into_iter()
        .map(|(_, mailbox, _)| mailbox)
        .collect();
    let all = get_unread_counts_virtual(db, USER)
        .await
        .unwrap()
        .into_iter()
        .find(|(id, _)| id == "all")
        .map_or(0, |(_, n)| n);
    (boxes, all)
}

#[test]
fn junk_and_trash_are_not_counted_by_default() {
    for name in [
        "INBOX",
        "Sent",
        "Drafts",
        "Archive",
        "Rejects",
        "Work/Projects",
        "INBOX.Sent Items",
        "Projects/Cabinet",
        "Robin",
        "Spam Rules",
    ] {
        assert!(shows_unread_by_default(name), "{name}");
    }
    for name in [
        "Trash",
        "INBOX.Trash",
        "Deleted Items",
        "Bin",
        "Junk",
        "Junk Mail",
        "Spam",
        "[Gmail]/Spam",
    ] {
        assert!(!shows_unread_by_default(name), "{name}");
    }
}

#[tokio::test]
async fn hidden_mailboxes_are_left_out_of_the_counts() {
    let db = pool().await;
    assert_eq!(
        counted(&db).await,
        (vec!["INBOX".into(), "Rejects".into()], 2)
    );

    let account = MailAccountId::internal(ACC);
    assert!(
        set_mailbox_show_unread(&db, account, "Rejects", false)
            .await
            .unwrap()
    );
    assert!(
        set_mailbox_show_unread(&db, account, "Junk", true)
            .await
            .unwrap()
    );
    assert_eq!(counted(&db).await, (vec!["INBOX".into(), "Junk".into()], 2));

    let shown: Vec<(String, bool)> = list_mailboxes(&db, account)
        .await
        .unwrap()
        .into_iter()
        .map(|m| (m.name, m.show_unread))
        .collect();
    assert_eq!(
        shown,
        vec![
            ("INBOX".into(), true),
            ("INBOX.Trash".into(), false),
            ("Junk".into(), true),
            ("Rejects".into(), false),
        ]
    );

    // a sync keeps the choice
    upsert_mailbox(&db, ACC, "Rejects", Some("."), Some(1), true)
        .await
        .unwrap();
    assert_eq!(counted(&db).await, (vec!["INBOX".into(), "Junk".into()], 2));

    // no such mailbox
    assert!(
        !set_mailbox_show_unread(&db, account, "Nope", false)
            .await
            .unwrap()
    );
}
