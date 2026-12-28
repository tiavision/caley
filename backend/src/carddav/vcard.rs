//! vCards: reading what Caley shows of one, making a new one, and editing one in place. An edit rewrites only
//! the lines of what was changed; everything else (properties Caley does not show, groups and their labels,
//! parameters, order, folding) stays as the server has it.

use std::collections::{HashMap, HashSet, VecDeque};

use super::{AddressEntry, ContactFields, ContactValues, MAX_PHOTO_BYTES, TypedEntry};

/// One content line, unfolded and taken apart.
struct Line {
    /// as it stands in the card (folded, without its last line break)
    raw: String,
    /// `item1` of `item1.TEL`, as written
    group: Option<String>,
    /// uppercase, without the group; empty for a line that is no property
    name: String,
    params: Vec<Param>,
    value: String,
}

/// `KEY=value,"value"`; vCard 2.1's bare `CELL` has an empty key.
struct Param {
    key: String,
    values: Vec<String>,
}

/// The parts of `s` between the `sep`s outside double quotes.
fn split_unquoted(s: &str, sep: char) -> Vec<&str> {
    let mut quoted = false;
    s.split(move |c| {
        quoted ^= c == '"';
        c == sep && !quoted
    })
    .collect()
}

/// The parts of a structured value between the `sep`s that are not escaped, still escaped themselves.
fn split_unescaped(s: &str, sep: char) -> Vec<&str> {
    let mut escaped = false;
    s.split(move |c| {
        let splits = c == sep && !escaped;
        escaped = c == '\\' && !escaped;
        splits
    })
    .collect()
}

impl Line {
    fn read(raw: String, unfolded: &str) -> Line {
        let mut line = Line {
            raw,
            group: None,
            name: String::new(),
            params: Vec::new(),
            value: String::new(),
        };
        let mut quoted = false;
        let colon = unfolded
            .find(|c| {
                quoted ^= c == '"';
                c == ':' && !quoted
            })
            // a quote that never closes
            .or_else(|| unfolded.find(':'));
        let Some(colon) = colon else {
            return line;
        };
        line.value = unfolded[colon + 1..].to_owned();
        let mut head = split_unquoted(&unfolded[..colon], ';').into_iter();
        let name = head.next().unwrap_or_default().trim();
        let (group, name) = match name.split_once('.') {
            Some((group, name)) => (Some(group.to_owned()), name),
            None => (None, name),
        };
        line.group = group;
        line.name = name.to_uppercase();
        line.params = head
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (key, values) = p.split_once('=').unwrap_or(("", p));
                Param {
                    key: key.trim().to_uppercase(),
                    values: split_unquoted(values, ',')
                        .into_iter()
                        .map(|v| v.trim().trim_matches('"').to_owned())
                        .collect(),
                }
            })
            .collect();
        line
    }

    /// The group to compare by: its case says nothing.
    fn group_key(&self) -> Option<String> {
        self.group.as_ref().map(|g| g.to_uppercase())
    }

    fn new(name: &str, value: String) -> Line {
        let mut line = Line {
            raw: String::new(),
            group: None,
            name: name.to_owned(),
            params: Vec::new(),
            value,
        };
        line.write();
        line
    }

    /// `raw` from the parts, after they were changed.
    fn write(&mut self) {
        let mut raw = String::new();
        if let Some(group) = &self.group {
            raw.push_str(group);
            raw.push('.');
        }
        raw.push_str(&self.name);
        for p in &self.params {
            raw.push(';');
            if !p.key.is_empty() {
                raw.push_str(&p.key);
                raw.push('=');
            }
            let values: Vec<String> = p
                .values
                .iter()
                .map(|v| match v.contains([':', ';', ',']) {
                    true => format!("\"{v}\""),
                    false => v.clone(),
                })
                .collect();
            raw.push_str(&values.join(","));
        }
        raw.push(':');
        raw.push_str(&self.value);
        self.raw = raw;
    }

    /// A new value; parameters that described how the old one was written, or repeated it, go.
    fn set_value(&mut self, value: String) {
        self.value = value;
        self.params.retain(|p| {
            !matches!(
                p.key.as_str(),
                "ENCODING" | "CHARSET" | "SORT-AS" | "LABEL" | "GEO" | "VALUE"
            )
        });
        self.write();
    }

    /// The types of the line, `TYPE="voice,home"` as two.
    fn types(&self) -> impl Iterator<Item = &str> {
        self.params
            .iter()
            .filter(|p| p.is_type())
            .flat_map(|p| p.values.iter().flat_map(|v| v.split(',')))
    }

    /// The type the form shows: the first of those it knows.
    fn label(&self) -> &'static str {
        self.types().find_map(label_of).unwrap_or("other")
    }

    /// Another type of the form in place of the one it showed; the types the form does not know stay.
    fn set_label(&mut self, label: &str) {
        let new = type_of(label);
        let mut placed = false;
        for p in self.params.iter_mut().filter(|p| p.is_type()) {
            for v in &mut p.values {
                let kept: Vec<&str> = v
                    .split(',')
                    .filter_map(|t| match (label_of(t), new) {
                        (None, _) => Some(t),
                        (Some(_), Some(new)) if !placed => {
                            placed = true;
                            Some(new)
                        }
                        // a second one stays (WORK,FAX), unless it is the new one or there is to be none
                        (Some(l), Some(_)) if l != label => Some(t),
                        _ => None,
                    })
                    .collect();
                *v = kept.join(",");
            }
            p.values.retain(|v| !v.is_empty());
        }
        self.params.retain(|p| !p.values.is_empty());
        if let Some(new) = new.filter(|_| !placed) {
            self.params.push(Param {
                key: "TYPE".into(),
                values: vec![new.into()],
            });
        }
        self.write();
    }

    fn typed(&self) -> TypedEntry {
        TypedEntry {
            value: unescape_vcard(&self.value).trim().to_owned(),
            type_label: self.label().into(),
            name: String::new(),
        }
    }

    /// A phone number, named by the label of its group (`labels`).
    fn phone(&self, labels: &HashMap<String, &str>) -> TypedEntry {
        let mut entry = self.typed();
        let label = self.group_key().and_then(|g| labels.get(&g).copied());
        let label = text(label.unwrap_or_default());
        // Apple's own words, which its apps translate: a type where there is one
        let Some(word) = label
            .strip_prefix("_$!<")
            .and_then(|l| l.strip_suffix(">!$_"))
        else {
            entry.name = label;
            return entry;
        };
        let known = match word.to_ascii_uppercase().as_str() {
            "OTHER" => Some("other"),
            "HOMEFAX" | "WORKFAX" => Some("fax"),
            word => label_of(word),
        };
        match known {
            Some(known) => entry.type_label = known.into(),
            None => entry.name = word.to_owned(),
        }
        entry
    }

    /// ADR: PO box; extended address; street; city; region; postal code; country
    fn address(&self) -> AddressEntry {
        let parts = split_unescaped(&self.value, ';');
        let part = |i: usize| text(parts.get(i).copied().unwrap_or_default());
        AddressEntry {
            street: part(2),
            city: part(3),
            region: part(4),
            postal: part(5),
            country: part(6),
            type_label: self.label().into(),
        }
    }
}

impl Param {
    fn is_type(&self) -> bool {
        self.key.is_empty() || self.key == "TYPE"
    }
}

/// The form's name of a vCard type.
fn label_of(t: &str) -> Option<&'static str> {
    Some(match t.trim().to_ascii_uppercase().as_str() {
        "HOME" => "home",
        "WORK" => "work",
        "CELL" | "MOBILE" => "mobile",
        "FAX" => "fax",
        "PAGER" => "pager",
        _ => return None,
    })
}

/// The vCard type of a name of the form's; `other` has none.
fn type_of(label: &str) -> Option<&'static str> {
    Some(match label {
        "home" => "HOME",
        "work" => "WORK",
        "mobile" => "CELL",
        "fax" => "FAX",
        "pager" => "PAGER",
        _ => return None,
    })
}

fn text(escaped: &str) -> String {
    unescape_vcard(escaped).trim().to_owned()
}

/// A part of a name as it reads in the full name: its values (`Maria,Luise`) with spaces between.
fn name_text(part: &str) -> String {
    split_unescaped(part, ',')
        .into_iter()
        .map(text)
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The lines of the first card in `raw`, BEGIN and END left out; `None` without one.
fn card_lines(raw: &str) -> Option<Vec<Line>> {
    let mut physical = raw
        .split('\n')
        .flat_map(|l| l.strip_suffix('\r').unwrap_or(l).split('\r'))
        .filter(|l| !l.is_empty())
        .peekable();
    let mut lines = Vec::new();
    let mut inside = false;
    while let Some(first) = physical.next() {
        let (mut raw, mut unfolded) = (first.to_owned(), first.to_owned());
        while let Some(more) = physical.next_if(|l| l.starts_with([' ', '\t'])) {
            raw.push_str("\r\n");
            raw.push_str(more);
            unfolded.push_str(&more[1..]);
        }
        let line = Line::read(raw, &unfolded);
        let of_card = line.value.trim().eq_ignore_ascii_case("VCARD");
        match line.name.as_str() {
            "BEGIN" if of_card => inside = true,
            "END" if of_card && inside => break,
            _ if inside => lines.push(line),
            _ => {}
        }
    }
    inside.then_some(lines)
}

/// Which line gives the property's one value: the last.
fn last(lines: &[Line], name: &str) -> Option<usize> {
    lines.iter().rposition(|l| l.name == name)
}

/// The full name shown: FN, else what N gives.
fn full_name(lines: &[Line]) -> String {
    let fn_name = last(lines, "FN").map(|i| text(&lines[i].value));
    fn_name.filter(|n| !n.is_empty()).unwrap_or_else(|| {
        let Some(n) = last(lines, "N") else {
            return String::new();
        };
        let parts = split_unescaped(&lines[n].value, ';');
        let part = |i: usize| name_text(parts.get(i).copied().unwrap_or_default());
        format!("{} {}", part(1), part(0)).trim().to_owned()
    })
}

/// Whether the card is a company's: Apple's mark (`X-ABShowAs:COMPANY`) or vCard 4's (`KIND:org`).
fn is_company(lines: &[Line]) -> bool {
    let is = |name: &str, value: &str| {
        last(lines, name).is_some_and(|i| lines[i].value.trim().eq_ignore_ascii_case(value))
    };
    is(SHOW_AS, "COMPANY") || is("KIND", "org")
}

/// Apple's property for a company's card, as `Line::name` has it.
const SHOW_AS: &str = "X-ABSHOWAS";

/// Apple's property that names the others of its group, as `Line::name` has it.
const LABEL: &str = "X-ABLABEL";

/// The labels by their group.
fn group_labels(lines: &[Line]) -> HashMap<String, &str> {
    lines
        .iter()
        .filter(|l| l.name == LABEL)
        .filter_map(|l| Some((l.group_key()?, l.value.as_str())))
        .collect()
}

fn photo(line: &Line) -> Option<String> {
    let v = line.value.trim();
    let has = |key: &str, of: &[&str]| {
        line.params.iter().any(|p| {
            p.key == key
                && p.values
                    .iter()
                    .any(|v| of.iter().any(|o| v.eq_ignore_ascii_case(o)))
        })
    };
    if v.is_empty() {
        return None;
    }
    let base64 = has("ENCODING", &["b", "base64"]);
    let remote = v.starts_with("http://") || v.starts_with("https://");
    if v.starts_with("data:") || has("VALUE", &["uri"]) || (!base64 && remote) {
        return Some(v.to_owned());
    }
    if !base64 {
        return None;
    }
    let mime = line
        .params
        .iter()
        .find(|p| p.key == "TYPE")
        .and_then(|p| p.values.first())
        .map_or_else(|| "jpeg".to_owned(), |t| t.to_lowercase());
    let mime = match mime.contains('/') {
        true => mime,
        false => format!("image/{mime}"),
    };
    Some(format!("data:{mime};base64,{v}"))
}

/// What Caley shows of the first card in `raw`; everything empty when there is none.
pub fn parse_vcard(raw: &str) -> ContactFields {
    let lines = card_lines(raw).unwrap_or_default();
    let labels = group_labels(&lines);
    let typed = |name: &str, read: &dyn Fn(&Line) -> TypedEntry| {
        lines
            .iter()
            .filter(|l| l.name == name)
            .map(read)
            .filter(|e| !e.value.is_empty())
            .collect()
    };
    ContactFields {
        uid: last(&lines, "UID").map_or_else(String::new, |i| lines[i].value.trim().to_owned()),
        values: ContactValues {
            fn_name: full_name(&lines),
            emails: typed("EMAIL", &Line::typed),
            phones: typed("TEL", &|l| l.phone(&labels)),
            addresses: lines
                .iter()
                .filter(|l| l.name == "ADR")
                .map(Line::address)
                .filter(|a| !a.is_empty())
                .collect(),
            org: last(&lines, "ORG").map_or_else(String::new, |i| {
                text(split_unescaped(&lines[i].value, ';')[0])
            }),
            company: is_company(&lines),
        },
        photo: last(&lines, "PHOTO")
            .and_then(|i| photo(&lines[i]))
            // a contact with a larger photo keeps everything else
            .filter(|p| p.len() <= MAX_PHOTO_BYTES),
    }
}

// ── Editing ───────────────────────────────────────────────────────────────────

/// An entry of a list of the form (emails, phones, addresses) and the line it is kept in.
trait Entry {
    /// what tells it from the list's other entries: all but its type
    fn key(&self) -> String;
    fn label(&self) -> &str;
    /// a name of the user's own, in place of the type; empty for none
    fn name(&self) -> &str {
        ""
    }
    fn read(line: &Line) -> Self;
    fn new_line(&self, property: &str) -> Line;
    fn write_to(&self, line: &mut Line);
}

impl Entry for TypedEntry {
    fn key(&self) -> String {
        self.value.trim().to_owned()
    }
    fn label(&self) -> &str {
        &self.type_label
    }
    fn name(&self) -> &str {
        self.name.trim()
    }
    fn read(line: &Line) -> Self {
        line.typed()
    }
    fn new_line(&self, property: &str) -> Line {
        Line::new(property, escape_vcard(self.value.trim()))
    }
    fn write_to(&self, line: &mut Line) {
        line.set_value(escape_vcard(self.value.trim()));
    }
}

impl AddressEntry {
    fn parts(&self) -> [&str; 5] {
        [
            &self.street,
            &self.city,
            &self.region,
            &self.postal,
            &self.country,
        ]
        .map(|p| p.trim())
    }

    fn is_empty(&self) -> bool {
        self.parts().iter().all(|p| p.is_empty())
    }
}

impl Entry for AddressEntry {
    fn key(&self) -> String {
        self.parts().join("\0")
    }
    fn label(&self) -> &str {
        &self.type_label
    }
    fn read(line: &Line) -> Self {
        line.address()
    }
    fn new_line(&self, property: &str) -> Line {
        let parts = self.parts().map(escape_vcard).join(";");
        Line::new(property, format!(";;{parts}"))
    }
    /// Only the parts that differ: the PO box and the extended address, which the form does not show, stay.
    fn write_to(&self, line: &mut Line) {
        let old = line.address();
        let mut parts: Vec<String> = split_unescaped(&line.value, ';')
            .into_iter()
            .map(str::to_owned)
            .collect();
        parts.resize(parts.len().max(7), String::new());
        for (i, (old, new)) in old.parts().into_iter().zip(self.parts()).enumerate() {
            if old != new {
                parts[i + 2] = escape_vcard(new);
            }
        }
        line.set_value(parts.join(";"));
    }
}

/// What became of the entries of `from` in `to`: `(old, new)`, both for one that was kept or changed.
fn changes<T: Entry>(from: &[T], to: &[T]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut by_key: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (i, e) in from.iter().enumerate() {
        by_key.entry(e.key()).or_default().push_back(i);
    }
    let old_of: Vec<Option<usize>> = to
        .iter()
        .map(|e| by_key.get_mut(&e.key()).and_then(VecDeque::pop_front))
        .collect();
    let mut new_of = vec![None; from.len()];
    for (j, i) in old_of.iter().enumerate() {
        if let Some(i) = i {
            new_of[*i] = Some(j);
        }
    }
    // The rest is told by its place: what is missing and what is new after the same kept entry is one entry
    // changed. With fewer new ones than missing ones it is unclear which was changed: none, so that no
    // entry takes over another's label.
    let places = |matched: &[Option<usize>], place_of: &dyn Fn(usize) -> usize| {
        let mut places: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        let mut place = None;
        for (i, m) in matched.iter().enumerate() {
            match m {
                Some(_) => place = Some(place_of(i)),
                None => places.entry(place).or_default().push(i),
            }
        }
        places
    };
    let missing = places(&new_of, &|i| i);
    let added = places(&old_of, &|j| old_of[j].unwrap_or_default());
    let mut old_of = old_of;
    for (place, gone) in missing {
        let new = added.get(&place).map(Vec::as_slice).unwrap_or_default();
        if new.len() >= gone.len() {
            for (i, j) in gone.into_iter().zip(new) {
                old_of[*j] = Some(i);
                new_of[i] = Some(*j);
            }
        }
    }
    let removed = (0..from.len())
        .filter(|i| new_of[*i].is_none())
        .map(|i| (Some(i), None));
    let kept_or_new = old_of.iter().enumerate().map(|(j, i)| (*i, Some(j)));
    removed.chain(kept_or_new).collect()
}

/// A group no line is in yet: `item1`, …
fn free_group(lines: &[Line]) -> String {
    let taken: HashSet<String> = lines.iter().filter_map(Line::group_key).collect();
    (1..)
        .map(|n| format!("item{n}"))
        .find(|g| !taken.contains(&g.to_uppercase()))
        .unwrap_or_default()
}

/// Names `lines[at]` with the label of its group, a group of its own: one it shared, or none, is replaced.
fn set_name(lines: &mut Vec<Line>, at: usize, name: &str) {
    let group = lines[at].group_key();
    let in_group = |l: &Line| group.is_some() && l.group_key() == group;
    let shared = lines
        .iter()
        .enumerate()
        .any(|(i, l)| i != at && in_group(l) && !l.name.starts_with("X-AB"));
    let label = lines.iter().rposition(|l| l.name == LABEL && in_group(l));
    let group = lines[at].group.clone().filter(|_| !shared);
    let group = group.unwrap_or_else(|| {
        let group = free_group(lines);
        lines[at].group = Some(group.clone());
        lines[at].write();
        group
    });
    let raw = format!("{group}.X-ABLabel:{}", escape_vcard(name));
    let new = Line::read(raw.clone(), &raw);
    match label.filter(|_| !shared) {
        Some(label) => lines[label] = new,
        None => lines.insert(at + 1, new),
    }
}

/// Brings the `property` lines from `from` to `to`. An entry of `from` that is no longer in the card (changed
/// elsewhere meanwhile) is not brought back, unless it was changed here too: then it is added.
fn edit_entries<T: Entry>(lines: &mut Vec<Line>, property: &str, from: &[T], to: &[T]) {
    let mut at: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (i, line) in lines.iter().enumerate() {
        if line.name == property {
            at.entry(T::read(line).key()).or_default().push_back(i);
        }
    }
    let mut take = |e: &T| at.get_mut(&e.key()).and_then(VecDeque::pop_front);
    let mut removed = HashSet::new();
    let mut unlabelled = HashSet::new();
    let mut add = Vec::new();
    let mut named = Vec::new();
    let mut changes = changes(from, to);
    // the unchanged ones first: each has its own line before a new one looks for its own
    changes.sort_by_key(|(i, j)| match (i, j) {
        (Some(i), Some(j)) if from[*i].key() == to[*j].key() => 0,
        (Some(_), _) => 1,
        _ => 2,
    });
    for (i, j) in changes {
        let line = i.and_then(|i| take(&from[i]));
        match (i, j, line) {
            (Some(i), Some(j), Some(line)) => {
                let (old, new) = (&from[i], &to[j]);
                if old.key() != new.key() {
                    new.write_to(&mut lines[line]);
                }
                if old.label() != new.label() {
                    lines[line].set_label(new.label());
                }
                if new.name().is_empty() {
                    if old.label() != new.label() || !old.name().is_empty() {
                        unlabelled.insert(line);
                    }
                } else if old.name() != new.name() {
                    named.push((line, new.name()));
                }
            }
            (Some(_), None, Some(line)) => {
                removed.insert(line);
            }
            (Some(i), Some(j), None) if from[i].key() == to[j].key() => {}
            // there already: added elsewhere too, or by a save whose answer was lost
            (_, Some(j), None) if take(&to[j]).is_none() => add.push(j),
            _ => {}
        }
    }
    // an own label in the group ("Front desk") would hide the type chosen in the form
    let groups: HashSet<String> = unlabelled
        .iter()
        .filter_map(|i| lines[*i].group_key())
        .collect();
    let left: HashSet<String> = lines
        .iter()
        .enumerate()
        .filter(|(i, l)| !removed.contains(i) && !l.name.starts_with("X-AB"))
        .filter_map(|(_, l)| l.group_key())
        .collect();
    let gone: HashSet<String> = removed
        .iter()
        .filter_map(|i| lines[*i].group_key())
        .filter(|g| !left.contains(g))
        .collect();
    let mut i = 0;
    let mut kept = Vec::new();
    lines.retain(|l| {
        let describes =
            |groups: &HashSet<String>| l.group_key().is_some_and(|g| groups.contains(&g));
        let goes = removed.contains(&i)
            || (l.name == LABEL && describes(&groups))
            || (l.name.starts_with("X-AB") && describes(&gone));
        if !goes {
            kept.push(i);
        }
        i += 1;
        !goes
    });
    // from the end, since each may add a line
    named.sort_unstable_by_key(|(line, _)| std::cmp::Reverse(*line));
    for (line, name) in named {
        if let Ok(at) = kept.binary_search(&line) {
            set_name(lines, at, name);
        }
    }
    // after the last one and its label
    let mut end = last(lines, property).map_or(lines.len(), |i| {
        let label = lines.get(i + 1).filter(|l| l.name == LABEL);
        i + 1 + usize::from(label.is_some_and(|l| l.group_key() == lines[i].group_key()))
    });
    add.sort_unstable();
    for j in add {
        let mut line = to[j].new_line(property);
        line.set_label(to[j].label());
        lines.insert(end, line);
        end += 1;
        if !to[j].name().is_empty() {
            set_name(lines, end - 1, to[j].name());
            end += 1;
        }
    }
}

/// `s` without the words `end` at its end (all of `s`: empty); `None` when it does not end so.
fn without_end<'a>(s: &'a str, end: &str) -> Option<&'a str> {
    let front = s.strip_suffix(end).filter(|_| !end.is_empty())?;
    (front.is_empty() || front.ends_with([' ', ','])).then(|| front.trim_end_matches([' ', ',']))
}

/// `s` without the words `start` at its start.
fn without_start<'a>(s: &'a str, start: &str) -> Option<&'a str> {
    let back = s.strip_prefix(start).filter(|_| !start.is_empty())?;
    (back.is_empty() || back.starts_with([' ', ','])).then(|| back.trim_start_matches([' ', ',']))
}

/// The value of N once the full name `old` became `new`: the parts the new name still has stay what they
/// were, the rest goes to the part that changed. `None` when N says nothing of the name (a company's `;;;;`).
fn renamed(n: &str, old: &str, new: &str) -> Option<String> {
    let mut parts: Vec<String> = split_unescaped(n, ';')
        .into_iter()
        .map(str::to_owned)
        .collect();
    parts.resize(parts.len().max(5), String::new());
    let [family, given, additional, prefix, suffix] = [0, 1, 2, 3, 4].map(|i| name_text(&parts[i]));
    if [&family, &given, &additional, &prefix, &suffix]
        .iter()
        .all(|p| p.is_empty())
    {
        return None;
    }
    let mut set = |i: usize, value: &str| parts[i] = escape_vcard(value);
    let mut rest = new.trim();
    // A prefix, suffix or middle name the old full name left out says nothing by being missing in the new.
    match without_start(rest, &prefix) {
        Some(r) => rest = r,
        None if without_start(old, &prefix).is_some() => set(3, ""),
        None => {}
    }
    match without_end(rest, &suffix) {
        Some(r) => rest = r,
        None if without_end(old, &suffix).is_some() => set(4, ""),
        None => {}
    }
    let old_words: Vec<&str> = old.split([' ', ',']).collect();
    let additional_shown =
        !additional.is_empty() && additional.split(' ').all(|word| old_words.contains(&word));
    if family.is_empty() || (given.is_empty() && additional.is_empty()) {
        // one part holds the whole name
        if let Some(front) = without_end(rest, &family) {
            if !front.is_empty() {
                set(1, front);
            }
        } else {
            set(if family.is_empty() { 1 } else { 0 }, rest);
            if additional_shown {
                set(2, "");
            }
        }
    } else if let Some(front) = without_end(rest, &family) {
        if let Some(g) = without_end(front, &additional) {
            if g != given {
                set(1, g);
            }
        } else if let Some(middle) = without_start(front, &given).filter(|_| !additional.is_empty())
        {
            if additional_shown || !middle.is_empty() {
                set(2, middle);
            }
        } else {
            if front != given {
                set(1, front);
            }
            if additional_shown {
                set(2, "");
            }
        }
    } else if let Some(front) = without_start(rest, &family) {
        // "Meyer, Anna"
        set(1, front);
        if additional_shown {
            set(2, "");
        }
    } else if let Some(back) = without_start(rest, &given) {
        match without_start(back, &additional) {
            Some(back) => set(0, back),
            None => {
                set(0, back);
                if additional_shown {
                    set(2, "");
                }
            }
        }
    } else {
        let (g, f) = rest.rsplit_once(' ').unwrap_or((rest, ""));
        set(1, g.trim_end());
        set(0, f);
        if additional_shown {
            set(2, "");
        }
    }
    Some(parts.join(";"))
}

fn edit_name(lines: &mut Vec<Line>, new: &str) {
    let old = full_name(lines);
    match last(lines, "FN") {
        Some(i) => lines[i].set_value(escape_vcard(new)),
        None => lines.insert(0, Line::new("FN", escape_vcard(new))),
    }
    if let Some(n) = last(lines, "N")
        // a company has no name in parts
        && !(is_company(lines) && has_no_parts(&lines[n]))
        && let Some(value) = renamed(&lines[n].value, &old, new)
    {
        lines[n].set_value(value);
    }
}

/// Whether an N line is empty (`;;;;`).
fn has_no_parts(n: &Line) -> bool {
    split_unescaped(&n.value, ';')
        .into_iter()
        .all(|part| part.trim().is_empty())
}

/// Marks the card as a company's, in the way of its vCard version, or as a person's.
fn edit_company(lines: &mut Vec<Line>, company: bool) {
    if is_company(lines) == company {
        return;
    }
    if company {
        let v4 = last(lines, "VERSION").is_some_and(|i| lines[i].value.trim() == "4.0");
        // (`KIND:individual` would say the opposite)
        lines.retain(|l| l.name != SHOW_AS && l.name != "KIND");
        lines.push(match v4 {
            true => Line::new("KIND", "org".into()),
            false => Line::new("X-ABShowAs", "COMPANY".into()),
        });
        return;
    }
    let is_mark = |l: &Line| l.name == SHOW_AS || l.name == "KIND";
    lines.retain(|l| !is_mark(l));
    // a person has a name in parts
    let name = escape_vcard(&full_name(lines));
    if let Some(n) = last(lines, "N").filter(|n| has_no_parts(&lines[*n])) {
        lines[n].set_value(format!(";{name};;;"));
    }
}

fn edit_org(lines: &mut Vec<Line>, new: &str) {
    match last(lines, "ORG") {
        Some(i) if new.is_empty() => {
            lines.remove(i);
        }
        // the units below the organization stay
        Some(i) => {
            let new = escape_vcard(new);
            let mut parts = split_unescaped(&lines[i].value, ';');
            parts[0] = &new;
            let value = parts.join(";");
            lines[i].set_value(value);
        }
        None if !new.is_empty() => lines.push(Line::new("ORG", escape_vcard(new))),
        None => {}
    }
}

/// `raw` with the changes that lead from `from` (what the form was opened with) to `to` (what it sent). `raw`
/// may have changed since `from` was read: what was not touched in the form stays as it is in `raw`.
pub fn edit_vcard(raw: &str, uid: &str, from: &ContactValues, to: &ContactValues) -> String {
    let Some(mut lines) = card_lines(raw) else {
        return build_vcard(uid, to);
    };
    // the time of another app's last change, and that app
    lines.retain(|l| !matches!(l.name.as_str(), "REV" | "PRODID"));
    if from.fn_name.trim() != to.fn_name.trim() {
        edit_name(&mut lines, to.fn_name.trim());
    }
    if from.org.trim() != to.org.trim() {
        edit_org(&mut lines, to.org.trim());
    }
    if from.company != to.company {
        edit_company(&mut lines, to.company);
    }
    edit_entries(&mut lines, "EMAIL", &from.emails, &to.emails);
    edit_entries(&mut lines, "TEL", &from.phones, &to.phones);
    edit_entries(&mut lines, "ADR", &from.addresses, &to.addresses);

    // what a card must have
    if last(&lines, "UID").is_none() {
        lines.insert(0, Line::new("UID", without_controls(uid)));
    }
    if last(&lines, "FN").is_none() {
        let name = full_name(&lines);
        lines.push(Line::new("FN", escape_vcard(&name)));
    }
    let version = match last(&lines, "VERSION") {
        Some(i) => lines.remove(i),
        None => Line::new("VERSION", "3.0".into()),
    };
    if last(&lines, "N").is_none() && version.value.trim() != "4.0" {
        let name = match is_company(&lines) {
            true => String::new(),
            false => escape_vcard(&full_name(&lines)),
        };
        lines.push(Line::new("N", format!(";{name};;;")));
    }
    card_text(std::iter::once(&version).chain(&lines))
}

fn card_text<'a>(lines: impl Iterator<Item = &'a Line>) -> String {
    let mut out = String::from("BEGIN:VCARD\r\n");
    for line in lines {
        out.push_str(&line.raw);
        out.push_str("\r\n");
    }
    out.push_str("END:VCARD\r\n");
    out
}

/// A new card.
pub fn build_vcard(uid: &str, values: &ContactValues) -> String {
    let name = escape_vcard(values.fn_name.trim());
    let mut lines = vec![
        Line::new("VERSION", "3.0".into()),
        Line::new("UID", without_controls(uid)),
        Line::new("FN", name.clone()),
        Line::new(
            "N",
            match values.company {
                true => ";;;;".into(),
                false => format!(";{name};;;"),
            },
        ),
    ];
    edit_entries(&mut lines, "EMAIL", &[], &values.emails);
    edit_entries(&mut lines, "TEL", &[], &values.phones);
    edit_entries(&mut lines, "ADR", &[], &values.addresses);
    edit_org(&mut lines, values.org.trim());
    edit_company(&mut lines, values.company);
    card_text(lines.iter())
}

fn without_controls(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// A text value: a line break (CRLF, CR or LF) escaped as `\n`, other control characters dropped (a
/// CR would end the content line for some readers), `\ , ;` escaped.
fn escape_vcard(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .collect::<String>()
        .replace('\\', "\\\\")
        .replace(',', "\\,")
        .replace(';', "\\;")
        .replace('\n', "\\n")
}

fn unescape_vcard(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.next_if(|n| c == '\\' && matches!(n, 'n' | 'N' | ',' | ';' | '\\')) {
            Some('n' | 'N') => result.push('\n'),
            Some(escaped) => result.push(escaped),
            None => result.push(c),
        }
    }
    result
}

#[cfg(test)]
#[path = "vcard_tests.rs"]
mod tests;
