//! The contact cache: the list's photo versions, hostile cards from the server.

use super::contact_db::*;
use sqlx::SqlitePool;

/// A database with a user's account (its id) and its address book `/book/`.
async fn book() -> (SqlitePool, String) {
    let dir = std::env::temp_dir().join(format!("caley-contacts-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let db = crate::db::init_db(dir.join("t.db").to_str().unwrap())
        .await
        .unwrap();
    crate::db::ensure_user(&db, "u@example", None)
        .await
        .unwrap();
    let settings = crate::db::UserSettings {
        caldav_base_url: "https://dav.example/".into(),
        caldav_username: "u".into(),
        caldav_password: "p".into(),
    };
    let acc = crate::db::upsert_caldav_account(&db, "u@example", None, None, &settings, &[9; 32])
        .await
        .unwrap();
    upsert_cached_addressbook(&db, &acc, "/book/", "Book")
        .await
        .unwrap();
    (db, acc)
}

fn card(uid: &str, extra: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{uid}\r\n{extra}END:VCARD\r\n")
}

fn photo(data: &str) -> String {
    format!("PHOTO;ENCODING=b;TYPE=PNG:{data}\r\n")
}

/// The list gives each contact's photo version as before (a hash of the photo) without reading
/// photos each time; a changed photo gets its new version, a card the parser panics on is skipped,
/// one with a photo past MAX_PHOTO_BYTES is stored without it.
#[tokio::test]
async fn the_list_knows_photos_by_their_stored_version() {
    let (db, acc) = book().await;
    let big = "A".repeat(crate::carddav::MAX_PHOTO_BYTES);
    let changed = vec![
        (
            "/book/a.vcf".into(),
            "1".into(),
            card("a", &photo("iVBORw0KGgo")),
        ),
        ("/book/b.vcf".into(), "1".into(), card("b", "")),
        (
            "/book/c.vcf".into(),
            "1".into(),
            card("c", "X-CALEY-TEST-PANIC:1\r\n"),
        ),
        ("/book/d.vcf".into(), "1".into(), card("d", &photo(&big))),
    ];
    apply_incremental_contact_sync(&db, &acc, "/book/", changed, vec![], "t1", None)
        .await
        .unwrap();
    let list = get_contacts(&db, "u@example").await.unwrap();
    let uids: Vec<&str> = list.iter().map(|c| c.uid.as_str()).collect();
    assert_eq!(uids, ["a", "b", "d"]);
    let expected = crate::contacts::photo_rev(Some("data:image/png;base64,iVBORw0KGgo")).unwrap();
    assert_eq!(list[0].photo_rev, expected);
    assert_eq!(list[1].photo_rev, "");
    assert_eq!(list[2].photo_rev, "", "too large: no photo");
    let stored: Option<String> =
        sqlx::query_scalar("SELECT photo FROM cached_contacts WHERE uid = 'd'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(stored.is_none());

    // computed once: the list reads the stored version
    sqlx::query("UPDATE cached_contacts SET photo_rev = 'kept' WHERE uid = 'a'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        get_contacts(&db, "u@example").await.unwrap()[0].photo_rev,
        "kept"
    );

    // a changed photo: its version again
    let changed = vec![(
        "/book/a.vcf".into(),
        "2".into(),
        card("a", &photo("R0lGODlh")),
    )];
    apply_incremental_contact_sync(&db, &acc, "/book/", changed, vec![], "t2", None)
        .await
        .unwrap();
    let list = get_contacts(&db, "u@example").await.unwrap();
    let expected = crate::contacts::photo_rev(Some("data:image/png;base64,R0lGODlh")).unwrap();
    assert_eq!(list[0].photo_rev, expected);
}
