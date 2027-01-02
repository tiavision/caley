//! The mail list as conversations (`conversations.rs`).

use super::conversations::{Folder, MAX_LISTED, list_conversations};
use super::*;

const USER: &str = "user@example.com";
const ACC: MailAccountId<'static> = MailAccountId("acc");

async fn pool() -> SqlitePool {
    let dir = std::env::temp_dir().join(format!("caley-conversations-{}", uuid::Uuid::new_v4()));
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
    for account in ["acc", "other"] {
        upsert_account(
            &db,
            USER,
            account,
            account,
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
        for mailbox in ["INBOX", "Sent", "Trash", "Drafts", "Projects", "Corbeille"] {
            upsert_mailbox(&db, account, mailbox, Some("/"), Some(1), true)
                .await
                .unwrap();
        }
        set_mailbox_special(&db, account, "Corbeille", "trash")
            .await
            .unwrap();
    }
    db
}

/// A mail `id` sent at `at`, answering `answers`.
async fn mail(
    db: &SqlitePool,
    (account, mailbox, uid): (&str, &str, i64),
    id: &str,
    answers: Option<&str>,
    at: i64,
) {
    sqlx::query(
        "INSERT INTO cached_messages (account_id, mailbox, uid, message_id, thread_id, from_addr, sent_at, flags)
         VALUES (?, ?, ?, ?, ?, 'a@example.com', ?, '[]')",
    )
    .bind(account)
    .bind(mailbox)
    .bind(uid)
    .bind((!id.is_empty()).then_some(id))
    .bind(answers)
    .bind(at)
    .execute(db)
    .await
    .unwrap();
}

/// The page's conversations, each its mails as `mailbox/uid`, those elsewhere in brackets; and how many there are.
async fn shown(
    db: &SqlitePool,
    folder: Folder<'_>,
    limit: i64,
    offset: i64,
) -> (Vec<Vec<String>>, i64) {
    let (messages, total) = list_conversations(db, folder, limit, offset).await.unwrap();
    let mut result: Vec<(i64, Vec<String>)> = Vec::new();
    for m in messages {
        let name = format!("{}/{}", m.message.mailbox, m.message.uid);
        let name = if m.elsewhere {
            format!("({name})")
        } else {
            name
        };
        match result.last_mut() {
            Some((id, mails)) if *id == m.conversation => mails.push(name),
            _ => result.push((m.conversation, vec![name])),
        }
    }
    (result.into_iter().map(|(_, mails)| mails).collect(), total)
}

#[tokio::test]
async fn mails_that_answer_each_other_are_one() {
    let db = pool().await;
    mail(&db, ("acc", "INBOX", 1), "a", None, 10).await;
    mail(&db, ("acc", "INBOX", 2), "other", None, 20).await;
    mail(&db, ("acc", "INBOX", 3), "c", Some("b"), 30).await;
    // only the user's own answer ties the first to the third
    mail(&db, ("acc", "Sent", 1), "b", Some("a"), 15).await;
    mail(&db, ("acc", "INBOX", 4), "", None, 5).await;
    mail(&db, ("acc", "INBOX", 5), "", None, 4).await;
    // both answer one that is not here
    mail(&db, ("acc", "INBOX", 6), "x", Some("gone"), 3).await;
    mail(&db, ("acc", "INBOX", 7), "y", Some("gone"), 2).await;
    // another account's are its own
    mail(&db, ("other", "INBOX", 1), "d", Some("a"), 40).await;

    let inbox = || Folder::Mailbox(ACC, "INBOX");
    let all: Vec<Vec<&str>> = vec![
        vec!["INBOX/3", "INBOX/1", "(Sent/1)"],
        vec!["INBOX/2"],
        vec!["INBOX/4"],
        vec!["INBOX/5"],
        vec!["INBOX/6", "INBOX/7"],
    ];
    assert_eq!(
        shown(&db, inbox(), 50, 0).await,
        (
            all.iter()
                .map(|c| c.iter().map(|m| m.to_string()).collect())
                .collect(),
            5
        )
    );
    let (page, total) = shown(&db, inbox(), 2, 1).await;
    assert_eq!(
        (page.concat(), total),
        (vec!["INBOX/2".into(), "INBOX/4".into()], 5)
    );
    assert_eq!(shown(&db, inbox(), 2, 9).await, (vec![], 5));
}

#[tokio::test]
async fn what_is_put_away_and_copies_stay_out() {
    let db = pool().await;
    mail(&db, ("acc", "INBOX", 1), "a", None, 10).await;
    mail(&db, ("acc", "Projects", 1), "a", None, 10).await;
    mail(&db, ("acc", "Projects", 2), "b", Some("a"), 20).await;
    mail(&db, ("acc", "Trash", 1), "c", Some("a"), 30).await;
    mail(&db, ("acc", "Corbeille", 1), "d", Some("a"), 30).await;
    mail(&db, ("acc", "Drafts", 1), "e", Some("a"), 30).await;
    mail(&db, ("acc", "Trash", 2), "f", Some("a"), 31).await;

    let (inbox, _) = shown(&db, Folder::Mailbox(ACC, "INBOX"), 50, 0).await;
    assert_eq!(inbox, [["INBOX/1", "(Projects/2)"]]);
    let (trash, total) = shown(&db, Folder::Mailbox(ACC, "Trash"), 50, 0).await;
    assert_eq!(
        (trash, total),
        (vec![vec!["Trash/2".into()], vec!["Trash/1".into()]], 2)
    );
    let (corbeille, _) = shown(&db, Folder::Mailbox(ACC, "Corbeille"), 50, 0).await;
    assert_eq!(corbeille, [["Corbeille/1"]]);
}

#[tokio::test]
async fn a_virtual_folder_over_all_accounts() {
    let db = pool().await;
    create_virtual_folder(
        &db,
        "in",
        USER,
        "In",
        &[(None, Some("INBOX"))],
        false,
        false,
    )
    .await
    .unwrap();
    mail(&db, ("acc", "INBOX", 1), "a", None, 10).await;
    mail(&db, ("other", "INBOX", 1), "a", None, 10).await;
    mail(&db, ("other", "INBOX", 2), "b", Some("a"), 20).await;
    mail(&db, ("acc", "Sent", 1), "c", Some("a"), 30).await;
    let folder = Folder::Virtual {
        user_id: USER,
        folder_id: "in",
    };
    let (all, total) = shown(&db, folder, 50, 0).await;
    assert_eq!(all, [["INBOX/2", "INBOX/1"], ["INBOX/1", "(Sent/1)"]]);
    assert_eq!(total, 2);
}

#[tokio::test]
async fn a_very_long_one_is_several_whose_older_parts_stay() {
    let db = pool().await;
    let parts = async || {
        let (messages, total) = list_conversations(&db, Folder::Mailbox(ACC, "INBOX"), 50, 0)
            .await
            .unwrap();
        let mut ids: Vec<(i64, usize)> = Vec::new();
        for m in messages {
            match ids.last_mut() {
                Some((id, n)) if *id == m.conversation => *n += 1,
                _ => ids.push((m.conversation, 1)),
            }
        }
        assert_eq!(total, ids.len() as i64);
        ids
    };
    for i in 0..MAX_LISTED as i64 + 5 {
        mail(
            &db,
            ("acc", "INBOX", i + 1),
            &format!("m{i}"),
            Some("cron"),
            i,
        )
        .await;
    }
    let before = parts().await;
    assert_eq!(
        before.iter().map(|p| p.1).collect::<Vec<_>>(),
        [5, MAX_LISTED]
    );
    mail(&db, ("acc", "INBOX", 1000), "new", Some("cron"), 1000).await;
    let after = parts().await;
    assert_eq!(after, [(before[0].0, 6), before[1]]);
}

#[tokio::test]
async fn the_users_setting_is_on_until_switched_off() {
    let db = pool().await;
    assert!(crate::db::groups_mails(&db, USER).await.unwrap());
    crate::db::set_groups_mails(&db, USER, false).await.unwrap();
    assert!(!crate::db::groups_mails(&db, USER).await.unwrap());
}

/// How long a page takes in a large account: `cargo test --release conversations_speed -- --ignored --nocapture`.
#[tokio::test]
#[ignore]
async fn conversations_speed() {
    let db = pool().await;
    for size in [14_000i64, 100_000] {
        sqlx::query("DELETE FROM cached_messages")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?)
             INSERT INTO cached_messages (account_id, mailbox, uid, message_id, thread_id, from_addr, to_addrs, subject,
                                          sent_at, flags, body_idx)
             SELECT 'acc', CASE WHEN i % 5 = 0 THEN 'Sent' ELSE 'INBOX' END, i,
                    printf('<CAF%060d@mail.example.com>', i),
                    CASE WHEN i % 3 <> 0 THEN printf('<CAF%060d@mail.example.com>', i - 1 - i % 7) END,
                    'Someone <someone@example.com>', '[\"Me <me@example.com>\"]', 'A subject of usual length', i, '[]',
                    printf('%2000d', i)
               FROM n",
        )
        .bind(size)
        .execute(&db)
        .await
        .unwrap();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let (page, total) = list_conversations(&db, Folder::Mailbox(ACC, "INBOX"), 50, 0)
                .await
                .unwrap();
            println!(
                "{size}: {:?}, {} mails, {total} conversations",
                start.elapsed(),
                page.len()
            );
        }
        let start = std::time::Instant::now();
        list_messages(&db, ACC, "INBOX", 50, None, PageDirection::Forward, Some(0))
            .await
            .unwrap();
        println!("{size}: single mails {:?}", start.elapsed());
    }
}
