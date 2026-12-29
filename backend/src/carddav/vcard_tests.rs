use super::*;

fn card(lines: &str) -> String {
    let lines = lines.trim().lines().map(str::trim_start);
    let mut out = String::from("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:c1\r\n");
    lines.for_each(|l| out.push_str(&format!("{l}\r\n")));
    out + "END:VCARD\r\n"
}

/// `card(lines)` edited in the form, without the lines every card has.
fn edited(lines: &str, edit: impl FnOnce(&mut ContactValues)) -> Vec<String> {
    let raw = card(lines);
    let from = parse_vcard(&raw).values;
    let mut to = from.clone();
    edit(&mut to);
    let out = edit_vcard(&raw, "c1", &from, &to);
    let body = out
        .strip_prefix("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:c1\r\n")
        .and_then(|o| o.strip_suffix("END:VCARD\r\n"))
        .unwrap_or_else(|| panic!("{out}"));
    body.split_terminator("\r\n").map(str::to_owned).collect()
}

fn entry(value: &str, label: &str) -> TypedEntry {
    TypedEntry {
        value: value.into(),
        type_label: label.into(),
        name: String::new(),
    }
}

#[test]
fn renaming_keeps_the_parts_of_the_name() {
    let cases = [
        // N, FN before, FN after, N after
        ("Meyer;Anna;;;", "Anna Meyer", "Anne Meyer", "Meyer;Anne;;;"),
        (
            "Meyer;Anna;;;",
            "Anna Meyer",
            "Anna Schulz",
            "Schulz;Anna;;;",
        ),
        ("Meyer;Anna;;;", "Anna Meyer", "Anna", ";Anna;;;"),
        ("Meyer;Anna;;;", "Anna Meyer", "Ben Schulz", "Schulz;Ben;;;"),
        (
            "Meyer;Anna;;;",
            "Meyer, Anna",
            "Meyer, Anne",
            "Meyer;Anne;;;",
        ),
        (
            "van der Berg;Jan;;;",
            "Jan van der Berg",
            "Jon van der Berg",
            "van der Berg;Jon;;;",
        ),
        // (a "van der" added reads like a second first name)
        (
            "Berg;Jan;;;",
            "Jan Berg",
            "Jan van der Berg",
            "Berg;Jan van der;;;",
        ),
        (
            "Public;John;Q.;Mr.;Jr.",
            "Mr. John Q. Public, Jr.",
            "Mr. Jon Q. Public, Jr.",
            "Public;Jon;Q.;Mr.;Jr.",
        ),
        (
            "Public;John;Q.;Mr.;Jr.",
            "Mr. John Q. Public, Jr.",
            "John Public",
            "Public;John;;;",
        ),
        (
            "Public;John;Q.;Mr.;Jr.",
            "Mr. John Q. Public, Jr.",
            "Mr. John X. Public, Jr.",
            "Public;John;X.;Mr.;Jr.",
        ),
        // what the full name never showed is not lost
        (
            "Public;John;Q.;Dr.;",
            "John Public",
            "Jon Public",
            "Public;Jon;Q.;Dr.;",
        ),
        (
            "Public;John;Q.;Dr.;",
            "John Public",
            "John Private",
            "Private;John;Q.;Dr.;",
        ),
        (
            "Meyer;Anna;Maria,Luise;;",
            "Anna Maria Luise Meyer",
            "Anne Maria Luise Meyer",
            "Meyer;Anne;Maria,Luise;;",
        ),
        (";Anna;;;", "Anna", "Anne", ";Anne;;;"),
        (
            ";Anna Meyer;;;",
            "Anna Meyer",
            "Anne Meyer",
            ";Anne Meyer;;;",
        ),
        ("Meyer;;;;", "Meyer", "Anna Meyer", "Meyer;Anna;;;"),
        ("Meyer;;;;", "Meyer", "Schulz", "Schulz;;;;"),
        // a company
        (";;;;", "Acme GmbH", "Acme AG", ";;;;"),
        ("a\\;b;Anna;;;", "Anna a;b", "Anne a;b", "a\\;b;Anne;;;"),
    ];
    for (n, old, new, expected) in cases {
        let out = edited(&format!("N:{n}\nFN:{}", escape_vcard(old)), |c| {
            c.fn_name = new.into()
        });
        assert_eq!(
            out,
            [format!("N:{expected}"), format!("FN:{}", escape_vcard(new))],
            "{old} -> {new}"
        );
    }
}

#[test]
fn a_changed_number_keeps_its_group_and_parameters() {
    let lines = "N:A;;;;\nFN:A\nTEL;type=CELL;type=VOICE;type=pref:1\nitem1.TEL:2\nitem1.X-ABLabel:Desk\nitem2.TEL:3\nitem2.X-ABLabel:Lab";
    let out = edited(lines, |c| {
        c.phones[0].value = "11".into();
        c.phones[1].value = "22".into();
        c.phones.push(entry("4", "fax"));
    });
    assert_eq!(
        out[2..],
        [
            "TEL;TYPE=CELL;TYPE=VOICE;TYPE=pref:11",
            "item1.TEL:22",
            "item1.X-ABLabel:Desk",
            "item2.TEL:3",
            "item2.X-ABLabel:Lab",
            "TEL;TYPE=FAX:4",
        ]
    );
    // removed: with its label; the others stay as they are
    let out = edited(lines, |c| {
        c.phones.remove(1);
    });
    assert_eq!(
        out[2..],
        [
            "TEL;type=CELL;type=VOICE;type=pref:1",
            "item2.TEL:3",
            "item2.X-ABLabel:Lab"
        ]
    );
    // one of two removed and the other changed: named as the form showed it
    let out = edited(lines, |c| {
        c.phones.remove(1);
        c.phones[1].value = "33".into();
    });
    assert_eq!(
        out[2..],
        [
            "TEL;type=CELL;type=VOICE;type=pref:1",
            "item1.TEL:33",
            "item1.X-ABLabel:Lab"
        ]
    );
}

#[test]
fn a_number_has_a_name_of_its_own() {
    let phones = |lines: &str| -> Vec<(String, String)> {
        let phones = parse_vcard(&card(lines)).values.phones;
        phones.into_iter().map(|p| (p.type_label, p.name)).collect()
    };
    let is = |t: &str, name: &str| (t.to_owned(), name.to_owned());
    // read: in any case of the group, Apple's own words as the type they name
    assert_eq!(
        phones(
            "FN:A\nTEL:0\nItem1.TEL;type=CELL:1\nitem1.X-ABLabel:Desk\\, 2nd floor\nitem2.TEL:2\n\
             item2.X-ABLabel:_$!<Mobile>!$_\nitem3.TEL:3\nitem3.X-ABLabel:_$!<Main>!$_\n\
             item4.TEL:4\nitem4.X-ABLabel:_$!<WorkFAX>!$_"
        ),
        [
            is("other", ""),
            is("mobile", "Desk, 2nd floor"),
            is("mobile", ""),
            is("other", "Main"),
            is("fax", ""),
        ]
    );
    let named = |lines: &str, at: usize, name: &str| {
        edited(&format!("N:A;;;;\nFN:A\n{lines}"), |c| {
            c.phones[at].name = name.into()
        })[2..]
            .join("|")
    };
    // named: in a group of its own, its type kept
    assert_eq!(
        named(
            "TEL;TYPE=CELL:1\nTEL:2\nITEM1.URL:x\nITEM1.X-ABLabel:Blog",
            0,
            " Assistant; A\r\nX:1 "
        ),
        "item2.TEL;TYPE=CELL:1|item2.X-ABLabel:Assistant\\; A\\nX:1|TEL:2|ITEM1.URL:x|ITEM1.X-ABLabel:Blog"
    );
    // renamed, and the name taken away
    let desk = "item1.TEL;type=WORK:1\nitem1.X-ABLabel:Desk";
    assert_eq!(
        named(desk, 0, "Lab"),
        "item1.TEL;type=WORK:1|item1.X-ABLabel:Lab"
    );
    assert_eq!(named(desk, 0, ""), "item1.TEL;type=WORK:1");
    // a group with something else in it keeps its label for that
    let shared = "item1.TEL:1\nitem1.ADR:;;Main St;;;;\nitem1.X-ABLabel:Desk";
    assert_eq!(
        named(shared, 0, "Lab"),
        "item2.TEL:1|item2.X-ABLabel:Lab|item1.ADR:;;Main St;;;;|item1.X-ABLabel:Desk"
    );
    // several at once, one of them new, one removed
    let out = edited(
        "N:A;;;;\nFN:A\nTEL:1\nitem1.TEL:2\nitem1.X-ABLabel:Desk\nTEL:3",
        |c| {
            c.phones.remove(1);
            c.phones[0].name = "One".into();
            c.phones[1].name = "Three".into();
            c.phones.push(TypedEntry {
                name: "Four".into(),
                ..entry("4", "mobile")
            });
        },
    );
    assert_eq!(
        out[2..],
        [
            "item2.TEL:1",
            "item2.X-ABLabel:One",
            "item1.TEL:3",
            "item1.X-ABLabel:Three",
            "item3.TEL;TYPE=CELL:4",
            "item3.X-ABLabel:Four",
        ]
    );
    // a new card
    let new = ContactValues {
        fn_name: "A".into(),
        phones: vec![TypedEntry {
            name: "Desk".into(),
            ..entry("1", "work")
        }],
        ..Default::default()
    };
    let new = build_vcard("c1", &new);
    assert!(
        new.contains("\r\nitem1.TEL;TYPE=WORK:1\r\nitem1.X-ABLabel:Desk\r\n"),
        "{new}"
    );
    assert_eq!(parse_vcard(&new).values.phones[0].name, "Desk");
}

#[test]
fn an_email_has_a_name_of_its_own() {
    let lines = "N:A;;;;\nFN:A\nitem1.EMAIL;type=INTERNET;type=WORK:a@x\nitem1.X-ABLabel:Billing\nitem2.EMAIL:b@x\n\
                 item2.X-ABLabel:_$!<Home>!$_\nEMAIL;TYPE=INTERNET:c@x\nitem3.TEL:1\nitem3.X-ABLabel:Desk";
    let emails = parse_vcard(&card(lines)).values.emails;
    let read: Vec<_> = emails
        .iter()
        .map(|e| (e.type_label.as_str(), e.name.as_str()))
        .collect();
    assert_eq!(read, [("work", "Billing"), ("home", ""), ("other", "")]);
    let out = edited(lines, |c| {
        c.emails[0].name.clear();
        c.emails[2].name = "News".into();
    });
    assert_eq!(
        out[2..],
        [
            "item1.EMAIL;type=INTERNET;type=WORK:a@x",
            "item2.EMAIL:b@x",
            "item2.X-ABLabel:_$!<Home>!$_",
            "item4.EMAIL;TYPE=INTERNET:c@x",
            "item4.X-ABLabel:News",
            "item3.TEL:1",
            "item3.X-ABLabel:Desk",
        ]
    );
}

#[test]
fn another_type_replaces_the_one_shown() {
    let to = |line: &str, label: &str| {
        let out = edited(&format!("N:A;;;;\nFN:A\n{line}"), |c| {
            c.phones[0].type_label = label.into();
            c.phones[0].name.clear();
        });
        out[2..].join("|")
    };
    assert_eq!(
        to("TEL;type=WORK;type=pref:1", "home"),
        "TEL;TYPE=HOME;TYPE=pref:1"
    );
    assert_eq!(to("TEL;TYPE=WORK,FAX:1", "home"), "TEL;TYPE=HOME,FAX:1");
    assert_eq!(to("TEL;TYPE=WORK,FAX:1", "fax"), "TEL;TYPE=FAX:1");
    assert_eq!(to("TEL;TYPE=WORK,VOICE:1", "other"), "TEL;TYPE=VOICE:1");
    assert_eq!(
        to("TEL;TYPE=\"voice,work\":1", "home"),
        "TEL;TYPE=\"voice,HOME\":1"
    );
    assert_eq!(to("TEL;CELL;PREF:1", "home"), "TEL;HOME;PREF:1");
    assert_eq!(to("TEL:1", "work"), "TEL;TYPE=WORK:1");
    // the label would go on naming the old type
    assert_eq!(
        to("item1.TEL:1\nitem1.X-ABLabel:Desk", "work"),
        "item1.TEL;TYPE=WORK:1"
    );
    // a page from before numbers had names sends none
    let raw = card("N:A;;;;\nFN:A\nitem1.TEL:1\nitem1.X-ABLabel:Desk");
    let from = ContactValues {
        fn_name: "A".into(),
        phones: vec![entry("1", "other")],
        ..Default::default()
    };
    let mut to = from.clone();
    to.phones[0].value = "2".into();
    assert!(edit_vcard(&raw, "c1", &from, &to).contains("item1.TEL:2\r\nitem1.X-ABLabel:Desk"));
    to.phones[0].type_label = "work".into();
    assert!(!edit_vcard(&raw, "c1", &from, &to).contains("Desk"));
}

#[test]
fn an_address_keeps_what_the_form_does_not_show() {
    let line = "N:A;;;;\nFN:A\nADR;TYPE=HOME;LABEL=\"Main St 1: Berlin\":PO 7;2nd floor;Main St 1;Berlin;;10115;Germany";
    let out = edited(line, |c| c.addresses[0].street = "Main St 2; back".into());
    assert_eq!(
        out[2],
        "ADR;TYPE=HOME:PO 7;2nd floor;Main St 2\\; back;Berlin;;10115;Germany"
    );
    let read = parse_vcard(&card(&out.join("\n"))).values.addresses;
    assert_eq!(
        (read[0].street.as_str(), read[0].city.as_str()),
        ("Main St 2; back", "Berlin")
    );
    // only a postal code is an address too
    let out = edited(line, |c| {
        c.addresses[0].street.clear();
        c.addresses[0].city.clear();
        c.addresses[0].country.clear();
    });
    assert_eq!(out[2], "ADR;TYPE=HOME:PO 7;2nd floor;;;;10115;");
}

#[test]
fn the_organization_changes_without_its_units() {
    let to = |org: &str| {
        edited("N:A;;;;\nFN:A\nORG:Acme\\; Co;Sales", |c| {
            c.org = org.into()
        })[2..]
            .join("|")
    };
    assert_eq!(to("Beta; Co"), "ORG:Beta\\; Co;Sales");
    assert_eq!(to(""), "");
    let new = edited("N:A;;;;\nFN:A", |c| c.org = "Acme".into());
    assert_eq!(new[2..], ["ORG:Acme"]);
}

/// The server's card has changes of its own: only what was changed in the form is written.
#[test]
fn an_edit_applies_to_a_card_changed_meanwhile() {
    let old = parse_vcard(&card("N:A;;;;\nFN:A\nTEL:1\nTEL:2\nTEL:3\nEMAIL:a@x")).values;
    let theirs = card("N:B;;;;\nFN:B\nTEL:1\nTEL:22\nTEL:4\nTEL:5\nEMAIL:a@x\nNOTE:new");
    let mut mine = old.clone();
    mine.phones[0].value = "11".into();
    mine.phones[2].value = "33".into();
    mine.phones.push(entry("5", "other"));
    let out = parse_vcard(&edit_vcard(&theirs, "c1", &old, &mine)).values;
    let phones: Vec<_> = out.phones.iter().map(|p| p.value.as_str()).collect();
    assert_eq!(phones, ["11", "22", "4", "5", "33"]);
    assert_eq!(out.fn_name, "B");
    // the same save again (its answer was lost) changes nothing
    let once = edit_vcard(&theirs, "c1", &old, &mine);
    assert_eq!(edit_vcard(&once, "c1", &old, &mine), once);
}

#[test]
fn odd_cards_are_read_and_kept() {
    // one broken line, a parameter without a value, an open quote, a fold inside a character's escape
    let raw = "BEGIN:VCARD\nVERSION:2.1\nUID:c1\nFN:Ann\\\n , Lee\nno colon here\nTEL;CELL:1\nX-A;P=\"open:v\nEMAIL;TYPE=INTERNET,HOME:a@x\nEND:VCARD\n";
    let read = parse_vcard(raw);
    assert_eq!(read.uid, "c1");
    assert_eq!(read.values.fn_name, "Ann, Lee");
    assert_eq!(read.values.phones[0].type_label, "mobile");
    assert_eq!(read.values.emails[0].type_label, "home");
    let mut to = read.values.clone();
    to.org = "Acme".into();
    let out = edit_vcard(raw, "c1", &read.values, &to);
    assert_eq!(
        out,
        "BEGIN:VCARD\r\nVERSION:2.1\r\nUID:c1\r\nFN:Ann\\\r\n , Lee\r\nno colon here\r\nTEL;CELL:1\r\nX-A;P=\"open:v\r\n\
         EMAIL;TYPE=INTERNET,HOME:a@x\r\nORG:Acme\r\nN:;Ann\\, Lee;;;\r\nEND:VCARD\r\n"
    );
    for raw in [
        "",
        "BEGIN:VCARD",
        ":",
        "\n\n:\n;;=\"",
        "BEGIN:VCARD\r\n;:\r\nTEL;=:\r\n é",
    ] {
        let read = parse_vcard(raw);
        edit_vcard(raw, "c1", &ContactValues::default(), &read.values);
    }
}

/// Nothing typed into the form starts a line of its own.
#[test]
fn values_never_start_a_line() {
    let evil = "a\r\nNOTE:x\rTEL:1\nEND:VCARD\u{0}";
    let values = ContactValues {
        fn_name: evil.into(),
        emails: vec![entry(evil, evil)],
        phones: vec![TypedEntry {
            name: evil.into(),
            ..entry(evil, "home")
        }],
        addresses: vec![AddressEntry {
            street: evil.into(),
            city: evil.into(),
            region: evil.into(),
            postal: evil.into(),
            country: evil.into(),
            type_label: evil.into(),
        }],
        org: evil.into(),
        company: false,
    };
    let new = build_vcard("c\r\n1", &values);
    let edited = edit_vcard(
        &card("N:A;B;;;\nFN:B A"),
        "c1",
        &ContactValues::default(),
        &values,
    );
    for out in [new, edited] {
        let names: Vec<_> = out
            .split_terminator("\r\n")
            .map(|l| l.split([':', ';']).next().unwrap())
            .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(
            sorted,
            [
                "ADR",
                "BEGIN",
                "EMAIL",
                "END",
                "FN",
                "N",
                "ORG",
                "UID",
                "VERSION",
                "item1.TEL",
                "item1.X-ABLabel",
            ],
            "{out}"
        );
        assert!(!out.replace("\r\n", "").contains(|c: char| c.is_control()));
    }
}

#[test]
fn a_company_is_known_by_either_mark() {
    let company = |lines: &str| parse_vcard(&card(lines)).values.company;
    assert!(company("FN:Acme\nX-ABShowAs:COMPANY"));
    assert!(company("FN:Acme\nx-abshowas:company"));
    assert!(company("FN:Acme\nKIND:org"));
    assert!(!company("FN:Ann\nORG:Acme"));
    assert!(!company("FN:Friends\nKIND:group"));
    assert!(!company("FN:Ann\nX-ABShowAs:"));
}

#[test]
fn a_new_company_has_the_mark_and_no_name_in_parts() {
    let values = ContactValues {
        fn_name: "Acme, Inc.".into(),
        org: "Acme, Inc.".into(),
        company: true,
        ..Default::default()
    };
    let raw = build_vcard("c1", &values);
    assert_eq!(
        raw,
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:c1\r\nFN:Acme\\, Inc.\r\nN:;;;;\r\nORG:Acme\\, Inc.\r\n\
         X-ABShowAs:COMPANY\r\nEND:VCARD\r\n"
    );
    let read = parse_vcard(&raw).values;
    assert!(read.company);
    assert_eq!((&*read.fn_name, &*read.org), ("Acme, Inc.", "Acme, Inc."));
}

#[test]
fn a_company_is_renamed_and_edited_with_its_mark_kept() {
    let rename = |v: &mut ContactValues| {
        v.fn_name = "Acme GmbH".into();
        v.org = "Acme GmbH".into();
    };
    assert_eq!(
        edited(
            "FN:Acme\nN:;;;;\nORG:Acme;Sales\nX-ABShowAs:COMPANY",
            rename
        ),
        [
            "FN:Acme GmbH",
            "N:;;;;",
            "ORG:Acme GmbH;Sales",
            "X-ABShowAs:COMPANY"
        ]
    );
    assert_eq!(
        edited("FN:Acme\nX-ABShowAs:COMPANY", |v| v.phones =
            vec![entry("1", "other")]),
        ["FN:Acme", "X-ABShowAs:COMPANY", "TEL:1", "N:;;;;"]
    );
}

#[test]
fn a_person_becomes_a_company_and_back() {
    // the parts of the name stay: ticked by mistake, nothing is lost
    let person = "FN:Ann Lee\nN:Lee;Ann;;;\nKIND:individual\nNOTE:x";
    let company = edited(person, |v| v.company = true);
    assert_eq!(
        company,
        ["FN:Ann Lee", "N:Lee;Ann;;;", "NOTE:x", "X-ABShowAs:COMPANY"]
    );
    assert_eq!(
        edited(&company.join("\n"), |v| v.company = false),
        ["FN:Ann Lee", "N:Lee;Ann;;;", "NOTE:x"]
    );
    // one made as a company gets a name
    assert_eq!(
        edited("FN:Acme\nN:;;;;\nKIND:org\nX-ABShowAs:COMPANY", |v| v
            .company =
            false),
        ["FN:Acme", "N:;Acme;;;"]
    );
    // vCard 4 has a property of its own
    let raw = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:c1\r\nFN:Acme\r\nEND:VCARD\r\n";
    let from = parse_vcard(raw).values;
    let to = ContactValues {
        company: true,
        ..from.clone()
    };
    assert_eq!(
        edit_vcard(raw, "c1", &from, &to),
        "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:c1\r\nFN:Acme\r\nKIND:org\r\nEND:VCARD\r\n"
    );
}
