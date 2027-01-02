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

async fn mail(db: &SqlitePool, mailbox: &str, uid: i64, sent_at: i64, addrs: &[(&str, &str)]) {
    sqlx::query(
        "INSERT INTO cached_messages (account_id, mailbox, uid, sent_at, flags) VALUES (?, ?, ?, ?, '[]')",
    )
    .bind(ACC)
    .bind(mailbox)
    .bind(uid)
    .bind(sent_at)
    .execute(db)
    .await
    .unwrap();
    for (field, addr) in addrs {
        sqlx::query("INSERT INTO message_addresses VALUES (?, ?, ?, ?, ?)")
            .bind(ACC)
            .bind(mailbox)
            .bind(uid)
            .bind(field)
            .bind(addr)
            .execute(db)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn suggests_those_written_to_first_and_nobody_from_junk() {
    let db = pool().await;
    upsert_mailbox(&db, ACC, "Sent", Some("."), Some(1), true)
        .await
        .unwrap();
    upsert_mailbox(&db, ACC, "Odd", Some("."), Some(1), true)
        .await
        .unwrap();
    set_mailbox_special(&db, ACC, "Odd", "junk").await.unwrap();
    mail(&db, "INBOX", 10, 900, &[("from", "ann.news@shop.example")]).await;
    mail(&db, "INBOX", 11, 800, &[("from", "ann_o@old.example")]).await;
    mail(&db, "Junk", 10, 999, &[("from", "ann@spam.example")]).await;
    mail(&db, "Odd", 10, 999, &[("from", "ann@spam2.example")]).await;
    mail(&db, "Sent", 10, 100, &[("to", "ann@friend.example")]).await;
    mail(
        &db,
        "Sent",
        11,
        110,
        &[("to", "joann@work.example"), ("cc", "ann@friend.example")],
    )
    .await;
    let sent = [(ACC.to_owned(), "Sent".to_owned())];
    let found = async |q: &str| suggest_addrs(&db, USER, q, &sent, 5).await.unwrap();
    assert_eq!(
        found("Ann").await,
        [
            "ann@friend.example",
            "joann@work.example",
            "ann.news@shop.example",
            "ann_o@old.example"
        ]
    );
    assert_eq!(found("n_o").await, ["ann_o@old.example"]);
}

#[tokio::test]
async fn a_folder_counts_a_message_once() {
    let db = pool().await;
    let rules: &[(Option<&str>, Option<&str>)] = &[(None, None), (Some(ACC), Some("INBOX"))];
    create_virtual_folder(&db, "twice", USER, "Twice", rules, false, false)
        .await
        .unwrap();
    let (messages, total) =
        list_messages_virtual(&db, USER, "twice", 50, None, PageDirection::Forward, None)
            .await
            .unwrap();
    assert_eq!((messages.len(), total), (4, 4));
}

/// More than SQLite takes as single values.
#[tokio::test]
async fn forgets_any_number_of_messages_at_once() {
    let db = pool().await;
    let uids: Vec<u32> = (1..=50_000).collect();
    delete_attachments_by_uids(&db, ACC, "INBOX", &uids)
        .await
        .unwrap();
    delete_messages_by_uids(&db, ACC, "INBOX", &uids)
        .await
        .unwrap();
    assert!(get_cached_uids(&db, ACC, "INBOX").await.unwrap().is_empty());
}
