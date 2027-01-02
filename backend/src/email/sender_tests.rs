use super::*;

// ── names ──

#[test]
fn names_are_compared_folded() {
    assert_eq!(normalize_name("  \"Jane   Doe\" "), "jane doe");
    assert_eq!(normalize_name("JANE DOE"), "jane doe");
    assert_eq!(normalize_name("“Jane Doe”"), "jane doe");
    // Cyrillic а and е, a right-to-left override, a zero-width space and a fullwidth letter
    assert_eq!(
        normalize_name("J\u{430}n\u{435} D\u{202e}o\u{200b}ｅ"),
        "jane doe"
    );
    assert_eq!(normalize_name("José Müller"), "jose muller");
    assert_eq!(normalize_name("Doe,\tJane"), "doe jane");
    assert_eq!(normalize_name("'alice@ACME.example'"), "alice@acme.example");
}

#[test]
fn only_particular_names_count() {
    for generic in [
        "info",
        "alice",
        "support",
        "customer service",
        "a b",
        "x y z",
        "jo li",
    ] {
        assert!(!distinctive(&normalize_name(generic)), "{generic}");
    }
    for particular in ["jane doe", "ann lee", "acme payroll", "王小明"] {
        assert!(distinctive(&normalize_name(particular)), "{particular}");
    }
}

// ── domains ──

#[test]
fn one_edit_apart() {
    let c = |s: &str| s.chars().collect::<Vec<_>>();
    assert!(one_edit(&c("google"), &c("gooogle")));
    assert!(one_edit(&c("paypal"), &c("paypla")));
    assert!(one_edit(&c("paypal"), &c("paypol")));
    assert!(one_edit(&c("com"), &c("co")));
    assert!(!one_edit(&c("paypal"), &c("paypal")));
    assert!(!one_edit(&c("paypal"), &c("pyapla")));
    assert!(!one_edit(&c("ab"), &c("abcd")));
    assert!(one_edit(&c("abcd"), &c("bacd")));
}

fn looks_like(d: &str, t: &str) -> bool {
    confusable(&ascii_domain(d).unwrap(), &ascii_domain(t).unwrap())
}

#[test]
fn lookalike_domains() {
    for (d, t) in [
        ("paypa1.com", "paypal.com"),
        ("examp1e.org", "example.org"),
        ("micros0ft.com", "microsoft.com"),
        ("rnicrosoft.com", "microsoft.com"),
        ("gooogle.com", "google.com"),
        ("goolge.com", "google.com"),
        ("example.co", "example.com"),
        ("example.con", "example.com"),
        ("a0l.com", "aol.com"),
        ("vvikipedia.org", "wikipedia.org"),
        // Cyrillic р and а (compared in punycode)
        ("\u{440}\u{430}ypal.com", "paypal.com"),
        ("éxample.org", "example.org"),
        // a lookalike under a subdomain of its own
        ("secure.paypa1.com", "paypal.com"),
        ("login.gooogle.com", "google.com"),
    ] {
        assert!(looks_like(d, t), "{d} should look like {t}");
    }
    for (d, t) in [
        ("aon.com", "aol.com"),
        ("acne.example", "acme.example"),
        ("mail.com", "gmail.com"),
        ("example.com", "example.com"),
        ("mail.example.com", "example.com"),
        ("example.com", "mail.example.com"),
        ("google.be", "google.de"),
        ("example.org", "example.com"),
        ("example.co.uk", "example.com"),
        ("paypal.com.evil.example", "paypal.com"),
        ("other.example", "example.com"),
    ] {
        assert!(!looks_like(d, t), "{d} should not look like {t}");
    }
}

#[test]
fn a_trusted_domain_resembles_nothing() {
    let trusted = vec!["paypal.com".to_owned(), "paypa1.com".to_owned()];
    assert_eq!(resembles("paypa1.com", &trusted), None);
    assert_eq!(
        resembles("paypai.com", &["paypal.com".to_owned()]),
        Some("paypal.com".to_owned())
    );
}

// ── Authentication-Results ──

const GMAIL: &str = "Authentication-Results: mx.google.com;\r\n       dkim=pass header.i=@example.com header.s=s1 header.b=Ab/c+D;\r\n       \
    spf=pass (google.com: domain of bob@example.com designates 192.0.2.1 as permitted sender) smtp.mailfrom=bob@example.com;\r\n       \
    dmarc=pass (p=REJECT sp=REJECT dis=NONE) header.from=example.com\r\n";
const FASTMAIL: &str = "Authentication-Results: mx6.messagingengine.com;\r\n    dkim=pass (2048-bit rsa key sha256) header.d=example.com \
    header.i=@example.com header.b=XXXX header.a=rsa-sha256 header.s=fm1 x-bits=2048;\r\n    dmarc=pass policy.published-domain-policy=reject \
    policy.applied-disposition=none policy.evaluated-disposition=none (p=reject,d=none,d.eval=none) policy.policy-from=p header.from=example.com;\r\n    \
    iprev=pass smtp.remote-ip=192.0.2.1 (mail.example.com);\r\n    spf=pass smtp.mailfrom=bob@example.com smtp.helo=mail.example.com\r\n";
const STALWART: &str = "Authentication-Results: mail.home.example;\r\n\tdkim=pass header.d=example.com header.s=sel header.b=abc;\r\n\t\
    spf=pass (mail.home.example: domain of bob@example.com designates 192.0.2.1 as permitted sender) smtp.mailfrom=bob@example.com;\r\n\t\
    dmarc=pass header.from=example.com policy.dmarc=reject\r\n";
const MICROSOFT: &str = "Authentication-Results: spf=pass (sender IP is 192.0.2.1) smtp.mailfrom=example.com; dkim=pass (signature was verified) \
    header.d=example.com;dmarc=pass action=none header.from=example.com;compauth=pass reason=100\r\n";
/// Postfix with OpenDKIM, OpenDMARC and policyd-spf: one field each, the last milter's on top.
const POSTFIX: &str = "Authentication-Results: mail.home.example; dmarc=pass (p=none dis=none) header.from=example.com\r\n\
    Authentication-Results: mail.home.example;\r\n\tdkim=pass (2048-bit key; unprotected) header.d=example.com header.i=@example.com header.b=\"abcd1234\";\r\n\tdkim-atps=neutral\r\n\
    Authentication-Results: mail.home.example; spf=pass (sender SPF authorized) smtp.mailfrom=example.com (client-ip=192.0.2.1; helo=mail.example.com; envelope-from=bob@example.com; receiver=<UNKNOWN>)\r\n";

fn message(fields: &str, from: &str) -> Vec<u8> {
    format!(
        "{fields}Received: from mail.example.com\r\nFrom: Bob <{from}>\r\nSubject: hi\r\n\r\nbody"
    )
    .into_bytes()
}

fn verdict(fields: &str, ids: &[&str], from: &str) -> Option<(AuthResult, Option<String>)> {
    auth_verdict(
        &message(fields, from),
        ids,
        from.rsplit_once('@').unwrap().1,
    )
    .map(|v| (v.result, v.domain))
}

fn pass(domain: &str) -> Option<(AuthResult, Option<String>)> {
    Some((AuthResult::Pass, Some(domain.to_owned())))
}

#[test]
fn parses_what_servers_write() {
    let gmail = parse_ar(&ar_fields(&message(GMAIL, "a@example.com")).unwrap()[0].1).unwrap();
    assert_eq!(gmail.authserv_id, "mx.google.com");
    let methods: Vec<(&str, &str)> = gmail
        .results
        .iter()
        .map(|r| (r.method.as_str(), r.result.as_str()))
        .collect();
    assert_eq!(
        methods,
        vec![("dkim", "pass"), ("spf", "pass"), ("dmarc", "pass")]
    );
    assert_eq!(gmail.results[0].prop("header.i"), Some("@example.com"));
    assert_eq!(gmail.results[2].prop("header.from"), Some("example.com"));

    let postfix = ar_fields(&message(POSTFIX, "a@example.com")).unwrap();
    assert_eq!(postfix.len(), 3);
    let dkim = parse_ar(&postfix[1].1).unwrap();
    assert_eq!(dkim.results[0].prop("header.b"), Some("abcd1234"));
    assert_eq!(dkim.results[1].method, "dkim-atps");

    // a version, a quoted id, comments with ";" and "=" in them, a method version
    let f = parse_ar(" \"mx.example.org\" 1 (a; b=c (nested)) ; dkim/1 = pass (x;y) header.d = example.org reason=\"ok; fine\"").unwrap();
    assert_eq!(f.authserv_id, "mx.example.org");
    assert_eq!(f.results[0].method, "dkim");
    assert_eq!(f.results[0].prop("header.d"), Some("example.org"));
    assert_eq!(f.results[0].prop("reason"), Some("ok; fine"));
    // no results
    assert_eq!(parse_ar("mx.example.org; none").unwrap().results, vec![]);
    // no authserv-id (Microsoft 365), garbage, unterminated comment or string
    for bad in [
        MICROSOFT.split_once(':').unwrap().1,
        "",
        ";",
        "a b c; dkim=pass",
        "mx (x; dkim=pass",
        "mx; dkim=\"pass",
        ")",
    ] {
        assert!(parse_ar(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn the_servers_verdict() {
    let ids = ["mail.home.example"];
    assert_eq!(
        verdict(STALWART, &ids, "bob@example.com"),
        pass("example.com")
    );
    assert_eq!(
        verdict(POSTFIX, &ids, "bob@example.com"),
        pass("example.com")
    );
    assert_eq!(
        verdict(GMAIL, &["MX.Google.com"], "bob@example.com"),
        pass("example.com")
    );
    assert_eq!(
        verdict(FASTMAIL, &["mx6.messagingengine.com"], "bob@example.com"),
        pass("example.com")
    );
    // a parent domain of the From domain
    assert_eq!(
        verdict(STALWART, &ids, "bob@news.example.com"),
        pass("example.com")
    );
    // another From domain: the pass proves nothing of it
    assert_eq!(
        verdict(STALWART, &ids, "bob@example.org"),
        Some((AuthResult::Unproven, None))
    );
    // Microsoft 365 writes no authserv-id: nothing to trust
    assert_eq!(verdict(MICROSOFT, &ids, "bob@example.com"), None);
    // no configured server's field
    assert_eq!(verdict(GMAIL, &ids, "bob@example.com"), None);

    let fail = "Authentication-Results: mail.home.example; spf=fail smtp.mailfrom=evil.example; dkim=none; \
        dmarc=fail (p=reject) header.from=example.com\r\n";
    assert_eq!(
        verdict(fail, &ids, "bob@example.com"),
        Some((AuthResult::Fail, None))
    );
    let quarantine =
        "Authentication-Results: mail.home.example; dmarc=quarantine header.from=example.com\r\n";
    assert_eq!(
        verdict(quarantine, &ids, "bob@example.com"),
        Some((AuthResult::Fail, None))
    );
    // no DMARC record, SPF only
    let spf_only = "Authentication-Results: mail.home.example; spf=pass smtp.mailfrom=example.com; dmarc=none header.from=example.com\r\n";
    assert_eq!(
        verdict(spf_only, &ids, "bob@example.com"),
        Some((AuthResult::Unproven, None))
    );
    let temp =
        "Authentication-Results: mail.home.example; dmarc=temperror header.from=example.com\r\n";
    assert_eq!(
        verdict(temp, &ids, "bob@example.com"),
        Some((AuthResult::Unproven, None))
    );
    // no DMARC result: a DKIM signature of the From domain (header.i), or of another one
    let dkim =
        "Authentication-Results: mail.home.example; dkim=pass header.i=@mail.example.com\r\n";
    assert_eq!(
        verdict(dkim, &ids, "bob@mail.example.com"),
        pass("mail.example.com")
    );
    let dkim_other = "Authentication-Results: mail.home.example; dkim=pass header.d=mailer.example; dkim=fail header.d=example.com\r\n";
    assert_eq!(
        verdict(dkim_other, &ids, "bob@example.com"),
        Some((AuthResult::Unproven, None))
    );
    let none = "Authentication-Results: mail.home.example; none\r\n";
    assert_eq!(
        verdict(none, &ids, "bob@example.com"),
        Some((AuthResult::Unproven, None))
    );
}

#[test]
fn forged_fields_never_win() {
    let ids = ["mail.home.example"];
    // the sender's own fields: another id, or ours below the real one
    let forged_other = "Authentication-Results: mail.home.example; dmarc=fail header.from=example.com\r\n\
        Authentication-Results: mx.evil.example; dmarc=pass header.from=example.com\r\n";
    assert_eq!(
        verdict(forged_other, &ids, "bob@example.com"),
        Some((AuthResult::Fail, None))
    );
    let forged_below = "Authentication-Results: mail.home.example; spf=fail smtp.mailfrom=evil.example; dmarc=fail header.from=example.com\r\n\
        Received: from evil.example\r\n\
        Authentication-Results: mail.home.example; dkim=pass header.d=example.com; dmarc=pass header.from=example.com\r\n";
    assert_eq!(
        verdict(forged_below, &ids, "bob@example.com"),
        Some((AuthResult::Fail, None))
    );
    // the server's field reports no DMARC: a DMARC pass the sender wrote below (with our id) does not count
    let forged_method = "Authentication-Results: mail.home.example; spf=pass smtp.mailfrom=evil.example\r\n\
        Received: from mx.evil.example\r\n\
        Authentication-Results: mail.home.example; dmarc=pass header.from=bank.example\r\n\
        Authentication-Results: mail.home.example; dkim=pass header.d=bank.example\r\n";
    assert_eq!(
        verdict(forged_method, &ids, "ceo@bank.example"),
        Some((AuthResult::Unproven, None))
    );
    // a failure in another field of the server's hop (one milter each) counts
    let fail_below = "Authentication-Results: mail.home.example; spf=pass smtp.mailfrom=evil.example\r\n\
        Authentication-Results: mail.home.example; dmarc=fail header.from=bank.example\r\n";
    assert_eq!(
        verdict(fail_below, &ids, "ceo@bank.example"),
        Some((AuthResult::Fail, None))
    );
    // only a field of another id
    let only_forged =
        "Authentication-Results: mx.evil.example; dmarc=pass header.from=example.com\r\n";
    assert_eq!(verdict(only_forged, &ids, "bob@example.com"), None);
    // a header section that does not end in what was read: no verdict
    assert!(auth_verdict(STALWART.as_bytes(), &ids, "example.com").is_none());
    // garbage
    for junk in [
        "Authentication-Results: \r\n",
        "Authentication-Results: ((((((\r\n",
        "Authentication-Results: mail.home.example; dmarc=\r\n",
        "Authentication-Results: mail.home.example; =pass; dmarc pass\r\n",
    ] {
        let v = verdict(junk, &ids, "bob@example.com");
        assert!(
            v.is_none() || v == Some((AuthResult::Unproven, None)),
            "{junk:?}: {v:?}"
        );
    }
    let long = format!(
        "Authentication-Results: mail.home.example; dmarc=pass header.from=example.com\r\n\t{}\r\n",
        "x".repeat(MAX_AR_LEN)
    );
    assert_eq!(verdict(&long, &ids, "bob@example.com"), None);
    let many = "Authentication-Results: x; none\r\n".repeat(10_000);
    assert_eq!(verdict(&many, &ids, "bob@example.com"), None);
    let deep = format!(
        "Authentication-Results: mail.home.example ({}; dmarc=pass header.from=example.com\r\n",
        "(".repeat(100_000)
    );
    assert_eq!(verdict(&deep, &ids, "bob@example.com"), None);
}

#[test]
fn authserv_ids_as_stored() {
    assert_eq!(
        normalize_authserv_ids(" mx1.example.org, MX2.example.org mx1.EXAMPLE.org "),
        Some("mx1.example.org MX2.example.org".to_owned())
    );
    assert_eq!(normalize_authserv_ids(" , "), None);
    assert_eq!(
        normalize_authserv_ids("bad;id ok.example"),
        Some("ok.example".to_owned())
    );
    assert_eq!(
        top_authserv_id(&message(POSTFIX, "a@example.com")).as_deref(),
        Some("mail.home.example")
    );
    assert_eq!(top_authserv_id(&message(MICROSOFT, "a@example.com")), None);
}

// ── the message endpoint ──

mod endpoint {
    use axum::extract::{Query, State};
    use axum::response::IntoResponse;
    use serde_json::Value;

    use crate::db::{self, CalDavAccountId};
    use crate::email::messages::{GetMessageQuery, get_message};
    use crate::email_db::{self, AccountProtocol, MailAccountId};
    use crate::jmap::api_tests::{USER, app_state, user};
    use crate::oidc::AppState;

    const ACCOUNT: &str = "acct";

    async fn setup() -> AppState {
        let state = app_state().await;
        let imap = AccountProtocol {
            protocol: "imap",
            jmap_url: None,
            auth: "password",
            oauth_client_id: None,
            oauth_client_secret: None,
        };
        email_db::upsert_account(
            &state.db,
            USER,
            ACCOUNT,
            "Home",
            "127.0.0.1",
            1,
            "me@home.example",
            "pw",
            false,
            None,
            None,
            &imap,
            &state.encryption_key,
        )
        .await
        .unwrap();
        email_db::set_account_authserv_id(&state.db, USER, ACCOUNT, Some("mail.home.example"))
            .await
            .unwrap();
        email_db::upsert_identity(
            &state.db,
            "id1",
            MailAccountId::internal(ACCOUNT),
            USER,
            "Pat Example",
            "pat@home.example",
            true,
            None,
        )
        .await
        .unwrap();
        db::upsert_caldav_account(
            &state.db,
            USER,
            Some("cal"),
            Some("calendars"),
            &db::UserSettings {
                caldav_base_url: "http://127.0.0.1:1/".into(),
                caldav_username: "u".into(),
                caldav_password: "p".into(),
            },
            &state.encryption_key,
        )
        .await
        .unwrap();
        for (uid, name, emails) in [
            (
                "c1",
                "Jane Doe",
                r#"[{"value":"jane@acme.example","type_label":"work"},{"value":"Jane.Doe@Home.example","type_label":"home"}]"#,
            ),
            (
                "c2",
                "Info",
                r#"[{"value":"info@shop.example","type_label":"work"}]"#,
            ),
            ("c3", "PayPal Billing", r#"["billing@paypal.example"]"#),
        ] {
            db::upsert_contact(
                &state.db,
                CalDavAccountId::internal("cal"),
                "/book/",
                uid,
                "1",
                &format!("/book/{uid}.vcf"),
                "BEGIN:VCARD\r\nEND:VCARD\r\n",
                name,
                emails,
                "[]",
                "[]",
                "",
                false,
                None,
            )
            .await
            .unwrap();
        }
        state
    }

    /// Caches a message (its row, address rows and source) as the sync does.
    async fn put(state: &AppState, mailbox: &str, uid: u32, headers: &str) {
        let date = if headers.contains("Date:") {
            ""
        } else {
            "Date: Mon, 2 Mar 2026 10:00:00 +0000\r\n"
        };
        let raw = format!("{headers}{date}Subject: s\r\n\r\nbody");
        let h = crate::imap_client::header_from_bytes(uid, raw.as_bytes(), &[], None, None);
        email_db::upsert_mailbox(&state.db, ACCOUNT, mailbox, Some("/"), Some(1), true)
            .await
            .unwrap();
        email_db::upsert_message_header(&state.db, ACCOUNT, mailbox, &h, None, None, None)
            .await
            .unwrap();
        let mut conn = state.db.acquire().await.unwrap();
        email_db::replace_message_addresses(
            &mut conn,
            ACCOUNT,
            mailbox,
            h.uid,
            &h.from_emails,
            &h.to_emails,
            &h.cc_emails,
        )
        .await
        .unwrap();
        let path = crate::email_sync::eml_path(
            &state.data_dir,
            MailAccountId::internal(ACCOUNT),
            mailbox,
            uid,
        );
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, zstd::encode_all(raw.as_bytes(), 3).unwrap()).unwrap();
    }

    async fn sender(state: &AppState, mailbox: &str, uid: u32) -> Value {
        let response = get_message(
            State(state.clone()),
            user(),
            Query(GetMessageQuery {
                account_id: ACCOUNT.into(),
                mailbox: mailbox.into(),
                uid,
            }),
        )
        .await
        .into_response();
        assert!(response.status().is_success(), "{}", response.status());
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        json["sender"].clone()
    }

    #[tokio::test]
    async fn how_the_user_knows_the_sender() {
        let state = setup().await;
        put(
            &state,
            "INBOX",
            1,
            "From: Pat <pat@home.example>\r\nTo: x@y.example\r\n",
        )
        .await;
        put(&state, "INBOX", 2, "From: Jane <jane.doe@home.example>\r\n").await;
        // written to: from the user's address in Sent; a draft to someone counts for nothing
        put(
            &state,
            "Sent",
            1,
            "From: me@home.example\r\nTo: Carol <carol@partner.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            3,
            "From: Carol <carol@partner.example>\r\n",
        )
        .await;
        put(
            &state,
            "Drafts",
            1,
            "From: me@home.example\r\nTo: dan@draft.example\r\n",
        )
        .await;
        put(&state, "INBOX", 4, "From: dan@draft.example\r\n").await;
        // a mail "from" the user in the inbox (its sender wrote that From) makes its recipient no one written to
        put(
            &state,
            "INBOX",
            12,
            "From: me@home.example\r\nTo: ceo@acrne.example\r\n",
        )
        .await;
        put(&state, "INBOX", 13, "From: ceo@acrne.example\r\n").await;
        // received before
        put(
            &state,
            "Archive",
            7,
            "From: news@letters.example\r\nMessage-ID: <old@letters.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            5,
            "From: news@letters.example\r\nMessage-ID: <new@letters.example>\r\n",
        )
        .await;
        // a copy of this very message, and one in Junk: new
        put(
            &state,
            "INBOX",
            6,
            "From: erin@first.example\r\nMessage-ID: <e@first.example>\r\n",
        )
        .await;
        put(
            &state,
            "Archive",
            8,
            "From: erin@first.example\r\nMessage-ID: <e@first.example>\r\n",
        )
        .await;
        put(
            &state,
            "Junk",
            1,
            "From: erin@first.example\r\nMessage-ID: <e2@first.example>\r\n",
        )
        .await;
        // a copy is one only with the same From and Date too
        put(
            &state,
            "INBOX",
            10,
            "From: frank@second.example\r\nMessage-ID: <f@second.example>\r\n",
        )
        .await;
        put(&state, "INBOX", 11, "From: frank@second.example\r\nMessage-ID: <f@second.example>\r\nDate: Tue, 3 Mar 2026 10:00:00 +0000\r\n").await;

        let known = |v: Value| v["known"].as_str().unwrap().to_owned();
        assert_eq!(known(sender(&state, "INBOX", 1).await), "self");
        assert_eq!(known(sender(&state, "INBOX", 2).await), "contact");
        assert_eq!(known(sender(&state, "INBOX", 3).await), "written");
        assert_eq!(known(sender(&state, "INBOX", 4).await), "new");
        assert_eq!(known(sender(&state, "INBOX", 13).await), "new");
        assert_eq!(known(sender(&state, "INBOX", 5).await), "received");
        assert_eq!(known(sender(&state, "INBOX", 6).await), "new");
        assert_eq!(known(sender(&state, "INBOX", 10).await), "received");
        state.db.close().await;
    }

    #[tokio::test]
    async fn names_and_domains_that_are_not_theirs() {
        let state = setup().await;
        put(
            &state,
            "INBOX",
            1,
            "From: \"Jane Doe\" <jane.doe@freemail.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            2,
            "From: \"Info\" <info@other.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            3,
            "From: \"PAT  EXAMPLE\" <pat@evil.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            4,
            "From: \"jane@acme.example\" <x@evil.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            5,
            "From: Billing <billing@paypa1.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            6,
            "From: Someone <someone@acne.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            7,
            "From: Billing <billing@mail.paypal.example>\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            8,
            "From: \"J\u{430}ne Doe\" <jane@acrne.example>\r\n",
        )
        .await;
        // the contact herself: nothing to say
        put(
            &state,
            "INBOX",
            9,
            "From: \"Jane Doe\" <jane@acme.example>\r\n",
        )
        .await;

        let s = sender(&state, "INBOX", 1).await;
        assert_eq!(s["known"], "new");
        assert_eq!(
            s["impersonates"],
            serde_json::json!({ "name": "Jane Doe", "own": false, "addresses": ["jane@acme.example", "jane.doe@home.example"] })
        );
        assert!(s["resembles"].is_null());
        assert!(sender(&state, "INBOX", 2).await["impersonates"].is_null());
        let s = sender(&state, "INBOX", 3).await;
        assert_eq!(
            s["impersonates"],
            serde_json::json!({ "name": "Pat Example", "own": true, "addresses": ["pat@home.example"] })
        );
        let s = sender(&state, "INBOX", 4).await;
        assert_eq!(s["impersonates"]["name"], "Jane Doe");
        assert_eq!(s["impersonates"]["addresses"][0], "jane@acme.example");
        let s = sender(&state, "INBOX", 5).await;
        assert_eq!(s["resembles"], "paypal.example");
        assert!(s["impersonates"].is_null());
        assert!(
            sender(&state, "INBOX", 6).await["resembles"].is_null(),
            "acne/acme: too short to tell"
        );
        assert!(
            sender(&state, "INBOX", 7).await["resembles"].is_null(),
            "a subdomain"
        );
        let s = sender(&state, "INBOX", 8).await;
        assert_eq!(s["impersonates"]["name"], "Jane Doe");
        assert_eq!(s["resembles"], "acme.example");
        let s = sender(&state, "INBOX", 9).await;
        assert_eq!(s["known"], "contact");
        assert!(s["impersonates"].is_null() && s["resembles"].is_null());
        state.db.close().await;
    }

    #[tokio::test]
    async fn the_account_servers_verdict() {
        let state = setup().await;
        let ar = |v: &str| {
            format!("Authentication-Results: mail.home.example; {v}\r\nFrom: bob@example.com\r\n")
        };
        put(
            &state,
            "INBOX",
            1,
            &ar("dkim=pass header.d=example.com; dmarc=pass header.from=example.com"),
        )
        .await;
        put(
            &state,
            "INBOX",
            2,
            &ar("dmarc=fail header.from=example.com"),
        )
        .await;
        put(
            &state,
            "INBOX",
            3,
            &ar("spf=pass smtp.mailfrom=example.com"),
        )
        .await;
        put(&state, "INBOX", 4, "Authentication-Results: mx.evil.example; dmarc=pass header.from=example.com\r\nFrom: bob@example.com\r\n").await;
        put(&state, "INBOX", 5, "Subject: no sender\r\n").await;

        assert_eq!(
            sender(&state, "INBOX", 1).await["auth"],
            serde_json::json!({ "result": "pass", "domain": "example.com" })
        );
        assert_eq!(
            sender(&state, "INBOX", 2).await["auth"],
            serde_json::json!({ "result": "fail", "domain": null })
        );
        assert_eq!(sender(&state, "INBOX", 3).await["auth"]["result"], "none");
        assert!(sender(&state, "INBOX", 4).await["auth"].is_null());
        // no From address: no facts
        assert!(sender(&state, "INBOX", 5).await.is_null());
        // no authserv-id on the account: no verdict
        email_db::set_account_authserv_id(&state.db, USER, ACCOUNT, None)
            .await
            .unwrap();
        assert!(sender(&state, "INBOX", 1).await["auth"].is_null());
        state.db.close().await;
    }

    #[tokio::test]
    async fn the_authserv_id_is_saved_and_suggested() {
        let state = setup().await;
        put(&state, "INBOX", 1, "Authentication-Results: mail.home.example; none\r\nAuthentication-Results: mx.relay.example; none\r\nFrom: a@b.example\r\n").await;
        put(
            &state,
            "INBOX",
            2,
            "Authentication-Results: Mail.Home.example; none\r\nFrom: a@b.example\r\n",
        )
        .await;
        put(
            &state,
            "INBOX",
            3,
            "Authentication-Results: mx.relay.example; none\r\nFrom: a@b.example\r\n",
        )
        .await;
        put(&state, "INBOX", 4, "From: a@b.example\r\n").await;
        let response = super::suggest_authserv(
            State(state.clone()),
            user(),
            Query(super::AuthservQuery {
                account_id: ACCOUNT.into(),
            }),
        )
        .await;
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "ids": [{ "authserv_id": "Mail.Home.example", "count": 2 }, { "authserv_id": "mx.relay.example", "count": 1 }],
                "messages": 4,
            })
        );
        // another user's account: 404
        let response = super::suggest_authserv(
            State(state.clone()),
            crate::oidc::CurrentUser {
                user_id: "someone@else.example".into(),
                display_name: None,
            },
            Query(super::AuthservQuery {
                account_id: ACCOUNT.into(),
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);

        // saved with the account, normalized; empty clears it
        let session = crate::jmap::api_tests::session(&state).await;
        let mut body: crate::email::AccountBody = serde_json::from_value(serde_json::json!({
            "account_id": ACCOUNT, "display_name": "Home", "host": "127.0.0.1", "port": 1,
            "username": "me@home.example", "use_tls": false, "authserv_id": "mail.home.example, MX2.home.example",
        }))
        .unwrap();
        let saved = crate::jmap::api_tests::save_in(&state, &session, body).await;
        assert!(saved.status().is_success(), "{}", saved.status());
        let account = email_db::get_account(&state.db, ACCOUNT, USER, &state.encryption_key)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            account.authserv_id.as_deref(),
            Some("mail.home.example MX2.home.example")
        );
        body = serde_json::from_value(serde_json::json!({
            "account_id": ACCOUNT, "display_name": "Home", "host": "127.0.0.1", "port": 1,
            "username": "me@home.example", "use_tls": false, "authserv_id": "",
        }))
        .unwrap();
        crate::jmap::api_tests::save_in(&state, &session, body).await;
        let account = email_db::get_account(&state.db, ACCOUNT, USER, &state.encryption_key)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(account.authserv_id, None);
        state.db.close().await;
    }

    #[tokio::test]
    async fn the_demo_phishing_mail() {
        let state = app_state().await;
        crate::demo::seed(
            &state.db,
            &crate::demo::Demo::shared(),
            &state.encryption_key,
            &state.data_dir,
            "http://localhost:3000",
        )
        .await
        .unwrap();
        // a second start leaves the seed as it was
        crate::demo::seed(
            &state.db,
            &crate::demo::Demo::shared(),
            &state.encryption_key,
            &state.data_dir,
            "http://localhost:3000",
        )
        .await
        .unwrap();
        let message = |uid: u32| {
            let state = state.clone();
            let demo = crate::oidc::CurrentUser {
                user_id: crate::demo::DEMO_USER_ID.into(),
                display_name: None,
            };
            async move {
                let response = get_message(
                    State(state),
                    demo,
                    Query(GetMessageQuery {
                        account_id: "demo-work".into(),
                        mailbox: "INBOX".into(),
                        uid,
                    }),
                )
                .await
                .into_response();
                let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                serde_json::from_slice::<Value>(&bytes).unwrap()
            }
        };
        let phish = message(15).await;
        assert_eq!(
            phish["sender"],
            serde_json::json!({
                "known": "new",
                "impersonates": { "name": "Alice Brennan", "own": false, "addresses": ["alice@acme.example"] },
                "resembles": "acme.example",
                "auth": { "result": "fail", "domain": null },
            })
        );
        assert_eq!(
            phish["reply_to"],
            serde_json::json!(["Alice Brennan <payments@settle-now.example>"])
        );
        assert_eq!(phish["attachments"][0]["filename"], "invoice.pdf.html");
        assert_eq!(phish["attachments"].as_array().unwrap().len(), 1);
        let alice = message(2).await;
        assert_eq!(alice["sender"]["known"], "contact");
        assert_eq!(
            alice["sender"]["auth"],
            serde_json::json!({ "result": "pass", "domain": "acme.example" })
        );
        assert_eq!(message(7).await["sender"]["auth"]["result"], "none");
        assert_eq!(message(8).await["sender"]["known"], "new");
        assert!(
            message(8).await["sender"]["auth"].is_null(),
            "no field of mx.work.example"
        );
        state.db.close().await;
    }
}
