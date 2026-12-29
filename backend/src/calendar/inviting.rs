//! Inviting others to the user's own events (`POST /event/invite`), telling them when one is off (`DELETE /event` with
//! `tell`), and taking in what they answer (`/invitation`, `/invitation/reply`).
//!
//! Saving an event tells nobody: whether its guests are written to is asked at every change, and only a yes comes here.
//! Caley mails them itself (iMIP), as `invitations.rs` answers; the copy leaves it to Caley (`itip::own`), so that no
//! server mails them besides. Who was told what is in `event_invites` and `event_guests`.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use utoipa::ToSchema;

use super::events::{
    fetch_event_ical, optimistic_upsert, put_over, resolve_event_href, write_error,
};
use super::invitations::{
    InvitationFile, InvitationPerson, conflict, database_error, next_of, not_told, own_copy,
};
use super::{EventJson, NotTold, require_account_client, require_writable, viewer_tz};
use crate::api::ApiError;
use crate::caldav::itip::own::{self, Reply, Taken, Times};
use crate::caldav::itip::{self, Person};
use crate::caldav::{CalDavClient, PartStat};
use crate::email::send::{CalendarMail, send_calendar_mail};
use crate::oidc::{AppState, CurrentUser};
use crate::sync::SyncTrigger;
use crate::{db, email_db};

/// At most this many guests are written to.
const MAX_GUESTS: usize = 100;

#[derive(Deserialize, ToSchema)]
pub(crate) struct InviteBody {
    account_id: String,
    calendar_href: String,
    uid: String,
    /// the identity the guests are invited as; an event they know of stays with the one it was sent from
    identity_id: String,
    /// the viewer's IANA timezone, for an event that has none
    #[serde(default, deserialize_with = "viewer_tz")]
    #[schema(value_type = Option<String>)]
    tz: Option<chrono_tz::Tz>,
    /// the language of the mail's text, `de` or `en` (the default)
    lang: Option<String>,
}

/// Who was written to.
#[derive(Serialize, ToSchema)]
pub(crate) struct Told {
    /// invited, or told of the change
    invited: Vec<String>,
    /// told that they are no longer invited
    removed: Vec<String>,
}

/// What the guests of an event were told last.
struct Invited {
    times: Times,
    sequence: u32,
    said: String,
}

async fn invited(
    pool: &SqlitePool,
    user_id: &str,
    uid: &str,
) -> anyhow::Result<(Option<Invited>, Vec<Person>)> {
    let row = sqlx::query(
        "SELECT times, sequence, said FROM event_invites WHERE user_id = ? AND uid = ?",
    )
    .bind(user_id)
    .bind(uid)
    .fetch_optional(pool)
    .await?;
    let guests = sqlx::query(
        "SELECT name, email FROM event_guests WHERE user_id = ? AND uid = ? ORDER BY email",
    )
    .bind(user_id)
    .bind(uid)
    .fetch_all(pool)
    .await?;
    let invited = row.map(|r| Invited {
        times: serde_json::from_str(r.get(0)).unwrap_or_default(),
        sequence: u32::try_from(r.get::<i64, _>(1)).unwrap_or(0),
        said: r.get(2),
    });
    let guests = guests
        .iter()
        .map(|r| Person {
            name: r.get(0),
            email: r.get(1),
        })
        .collect();
    Ok((invited, guests))
}

/// The event is gone: what its guests were told is no longer needed.
pub(super) async fn forget(pool: &SqlitePool, user_id: &str, uid: &str) {
    for table in ["event_invites", "event_guests", "event_replies"] {
        let done = sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE user_id = ? AND uid = ?"
        )))
        .bind(user_id)
        .bind(uid)
        .execute(pool)
        .await;
        if let Err(e) = done {
            eprintln!("[invite] forgetting {table}: {e}");
        }
    }
}

fn is_listed(people: &[Person], email: &str) -> bool {
    people.iter().any(|p| p.email.eq_ignore_ascii_case(email))
}

fn addresses(people: &[Person]) -> Vec<String> {
    people.iter().map(|p| p.email.clone()).collect()
}

/// Mails an event's guests: the invitation to those who have none yet, a change to the others, and to guests taken
/// out that they no longer are. When only the guests changed since the last time, the others are left in peace.
#[utoipa::path(
    post,
    path = "/event/invite",
    request_body = InviteBody,
    responses(
        (status = 200, body = Told),
        (status = 403, body = ApiError, description = "`read_only`: the calendar is read-only"),
        (status = 404, description = "no such CalDAV account, event or identity (plain text)"),
        (status = 409, body = ApiError, description = "`no_guests`: nobody to write to; `too_many_guests`: more than 100; `not_organizer`: somebody else organizes the event; `server_tells`: the calendar server tells the guests itself; plain text: the event changed on the server meanwhile, twice"),
        (status = 500, description = "the CalDAV server refused the event, nobody was told (plain text)"),
        (status = 502, body = NotTold, description = "`not_told`: the mail was not sent (`detail` says why); the same request again sends it to those who did not get it")
    )
)]
pub(crate) async fn invite(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(body): Json<InviteBody>,
) -> Response {
    match send_invitations(&state, &user, body).await {
        Ok(told) => Json(told).into_response(),
        Err(r) => r,
    }
}

async fn send_invitations(
    state: &AppState,
    user: &CurrentUser,
    InviteBody {
        account_id,
        calendar_href,
        uid,
        identity_id,
        tz,
        lang,
    }: InviteBody,
) -> Result<Told, Response> {
    let user_id = user.user_id.as_str();
    let not_found = |what: &'static str| (StatusCode::NOT_FOUND, what).into_response();
    let failed = |e: anyhow::Error| {
        eprintln!("[invite] {uid}: {e}");
        write_error("Failed to save event", &e)
    };
    let (account, client) = require_account_client(state, user, &account_id).await?;
    require_writable(state, account.id(), &calendar_href).await?;
    let identities = email_db::list_identities(&state.db, user_id)
        .await
        .map_err(database_error)?;
    let chosen = identities
        .iter()
        .find(|i| i.identity_id == identity_id)
        .ok_or_else(|| not_found("identity not found"))?;
    let stored = fetch_event_ical(state, &client, account.id(), &calendar_href, &uid)
        .await
        .map_err(failed)?
        .ok_or_else(|| not_found("Event not found"))?;
    let (before, known) = invited(&state.db, user_id, &uid)
        .await
        .map_err(database_error)?;

    let identity = match itip::organizer(&stored.0) {
        None => chosen,
        Some(organizer) => {
            let mine = identities
                .iter()
                .find(|i| i.email.eq_ignore_ascii_case(&organizer.email))
                .ok_or_else(|| conflict("not_organizer"))?;
            let by_server = itip::is_scheduled_by_server(&stored.0);
            if by_server && client.schedules_itself(&calendar_href).await {
                return Err(conflict("server_tells"));
            }
            // (one nobody was told of yet can still go out as another identity)
            if !known.is_empty() || by_server {
                mine
            } else {
                chosen
            }
        }
    };
    let me = Person {
        name: identity.name.trim().to_owned(),
        email: identity.email.clone(),
    };

    let guests_of = |raw: &str| -> Vec<Person> {
        itip::guests(raw)
            .into_iter()
            .map(|(p, _)| p)
            .filter(|p| !p.email.eq_ignore_ascii_case(&me.email))
            .collect()
    };
    let guests = guests_of(&stored.0);
    if guests.is_empty() && known.is_empty() {
        return Err(conflict("no_guests"));
    }
    if guests.len() > MAX_GUESTS {
        return Err(conflict("too_many_guests"));
    }

    // the copy first: what the guests get is what the calendar has
    let times = before.as_ref().map(|b| &b.times);
    let raw = if own::organized(&stored.0, &me, times).is_some() {
        let href = resolve_event_href(state, account.id(), &calendar_href, &uid).await;
        let (ical, etag) = put_over(
            state,
            &client,
            account.id(),
            &calendar_href,
            &uid,
            &href,
            stored,
            |raw| own::organized(raw, &me, times).unwrap_or_else(|| raw.to_owned()),
        )
        .await
        .map_err(failed)?;
        optimistic_upsert(
            state,
            user_id,
            account.id(),
            &calendar_href,
            &href,
            etag.as_deref(),
            &ical,
            &uid,
        )
        .await;
        state
            .sync_manager
            .trigger(user_id, SyncTrigger::Incremental);
        ical
    } else {
        stored.0
    };
    let guests = guests_of(&raw);

    let german = lang.as_deref() == Some("de");
    let event = next_of(raw.clone(), own::zone(&raw).or(tz)).await;
    let mail = |to: Vec<Person>, news: News, ics: String| {
        let (subject, text) = news_text(german, &me, news, event.as_ref(), &raw);
        async move {
            let sent = send_calendar_mail(
                state,
                user_id,
                CalendarMail {
                    identity_id: &identity.identity_id,
                    to: &to,
                    subject: &subject,
                    text: &text,
                    method: if news == News::Off {
                        "CANCEL"
                    } else {
                        "REQUEST"
                    },
                    ics: &ics,
                },
            )
            .await;
            match sent {
                Ok(()) => Ok(()),
                Err(refused) => Err(not_told(refused).await),
            }
        }
    };

    // each kind is noted once it is sent, so that a request made again writes to nobody twice
    let removed: Vec<Person> = known
        .iter()
        .filter(|k| !is_listed(&guests, &k.email))
        .cloned()
        .collect();
    if !removed.is_empty() {
        let ics = own::cancellation(&raw, &me, &removed, None);
        mail(removed.clone(), News::Off, ics).await?;
        for p in &removed {
            sqlx::query("DELETE FROM event_guests WHERE user_id = ? AND uid = ? AND email = ?")
                .bind(user_id)
                .bind(&uid)
                .bind(&p.email)
                .execute(&state.db)
                .await
                .map_err(database_error)?;
        }
    }

    let (new, old): (Vec<Person>, Vec<Person>) = guests
        .into_iter()
        .partition(|g| !is_listed(&known, &g.email));
    let said = digest(&own::news(&raw));
    let is_news = before.as_ref().is_none_or(|b| b.said != said);
    let request = own::request(&raw, &me);
    let mut told = Vec::new();
    // (nothing changed at all: the user wants them written to again)
    if !old.is_empty() && (is_news || (new.is_empty() && removed.is_empty())) {
        mail(old.clone(), News::Changed, request.clone()).await?;
        told.extend(addresses(&old));
    }
    if is_news {
        let current = own::times(&raw);
        let sequence = match &before {
            Some(b) if !own::retimed(&raw, &b.times) => b.sequence,
            Some(_) => own::sequence(&raw),
            None => 0,
        };
        sqlx::query(
            "INSERT INTO event_invites (user_id, uid, identity_id, times, sequence, said)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(user_id, uid) DO UPDATE SET identity_id = excluded.identity_id,
                 times = excluded.times, sequence = excluded.sequence, said = excluded.said",
        )
        .bind(user_id)
        .bind(&uid)
        .bind(&identity.identity_id)
        .bind(serde_json::to_string(&current).unwrap_or_default())
        .bind(i64::from(sequence))
        .bind(&said)
        .execute(&state.db)
        .await
        .map_err(database_error)?;
    }
    if !new.is_empty() {
        mail(new.clone(), News::Invited, request).await?;
        for p in &new {
            sqlx::query(
                "INSERT INTO event_guests (user_id, uid, email, name) VALUES (?, ?, ?, ?)
                 ON CONFLICT(user_id, uid, email) DO UPDATE SET name = excluded.name",
            )
            .bind(user_id)
            .bind(&uid)
            .bind(p.email.to_lowercase())
            .bind(&p.name)
            .execute(&state.db)
            .await
            .map_err(database_error)?;
        }
        told.extend(addresses(&new));
    }
    Ok(Told {
        invited: told,
        removed: addresses(&removed),
    })
}

/// Tells the guests who know of the event that it is off, or the occurrence that starts at `only`, before it is
/// deleted. An event nobody was told of tells nobody.
#[allow(clippy::too_many_arguments)]
pub(super) async fn call_off(
    state: &AppState,
    user: &CurrentUser,
    account: &db::CalDavAccount,
    client: &CalDavClient,
    calendar_href: &str,
    uid: &str,
    only: Option<&str>,
    lang: Option<&str>,
) -> Result<(), Response> {
    let user_id = user.user_id.as_str();
    let (_, guests) = invited(&state.db, user_id, uid)
        .await
        .map_err(database_error)?;
    if guests.is_empty() {
        return Ok(());
    }
    let (raw, _) = fetch_event_ical(state, client, account.id(), calendar_href, uid)
        .await
        .map_err(|e| write_error("Failed to read event", &e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Event not found").into_response())?;
    let identities = email_db::list_identities(&state.db, user_id)
        .await
        .map_err(database_error)?;
    let organizer = itip::organizer(&raw);
    let Some(identity) = identities.iter().find(|i| {
        organizer
            .as_ref()
            .is_some_and(|o| i.email.eq_ignore_ascii_case(&o.email))
    }) else {
        return Err(conflict("not_organizer"));
    };
    let me = Person {
        name: identity.name.trim().to_owned(),
        email: identity.email.clone(),
    };
    let zone = own::zone(&raw);
    let event = match only.and_then(|at| at.get(..10)?.parse::<NaiveDate>().ok()) {
        Some(day) => {
            let raw = raw.clone();
            tokio::task::spawn_blocking(move || {
                let event = super::locate::occurrence(&raw, true, None, Some(day), day)?;
                Some(super::build_event_json(&event, "", "", "", zone))
            })
            .await
            .ok()
            .flatten()
        }
        None => next_of(raw.clone(), zone).await,
    };
    let news = if only.is_some() {
        News::OneOff
    } else {
        News::Off
    };
    let (subject, text) = news_text(lang == Some("de"), &me, news, event.as_ref(), &raw);
    let sent = send_calendar_mail(
        state,
        user_id,
        CalendarMail {
            identity_id: &identity.identity_id,
            to: &guests,
            subject: &subject,
            text: &text,
            method: "CANCEL",
            ics: &own::cancellation(&raw, &me, &guests, only),
        },
    )
    .await;
    if let Err(refused) = sent {
        return Err(not_told(refused).await);
    }
    if only.is_none() {
        // should the deletion fail now, nobody is told twice
        forget(&state.db, user_id, uid).await;
    }
    Ok(())
}

fn digest(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum News {
    Invited,
    Changed,
    Off,
    /// one occurrence is off
    OneOff,
}

/// The subject and text of a mail to guests, for people (programs read the calendar part).
fn news_text(
    german: bool,
    me: &Person,
    news: News,
    event: Option<&EventJson>,
    raw: &str,
) -> (String, String) {
    let who = if me.name.is_empty() {
        &me.email
    } else {
        &me.name
    };
    let title = event.map_or("", |e| e.summary.as_str());
    let (word, sentence) = match (news, german) {
        (News::Invited, false) => ("Invitation", format!("{who} invites you:")),
        (News::Changed, false) => ("Changed", format!("{who} has changed this event:")),
        (News::Off, false) => ("Cancelled", format!("{who} has cancelled this event:")),
        (News::OneOff, false) => ("Cancelled", format!("{who} has cancelled this date:")),
        (News::Invited, true) => ("Einladung", format!("{who} lädt ein:")),
        (News::Changed, true) => ("Geändert", format!("{who} hat diesen Termin geändert:")),
        (News::Off, true) => ("Abgesagt", format!("{who} hat diesen Termin abgesagt:")),
        (News::OneOff, true) => (
            "Abgesagt",
            format!("{who} hat diesen einen Termin abgesagt:"),
        ),
    };
    let mut lines = vec![sentence, String::new(), title.to_owned()];
    if let Some(e) = event {
        let mut when = when_text(german, e);
        if let (false, Some(tz)) = (e.is_all_day, own::zone(raw)) {
            when.push_str(&format!(" ({})", tz.name().replace('_', " ")));
        }
        lines.push(when);
        if news != News::OneOff && raw.contains("\nRRULE") {
            lines.push(
                if german {
                    "Der Termin wiederholt sich; dies ist der nächste."
                } else {
                    "It repeats; this is the next date."
                }
                .to_owned(),
            );
        }
        if !e.location.is_empty() {
            lines.push(e.location.clone());
        }
        if matches!(news, News::Invited | News::Changed) && !e.description.is_empty() {
            lines.push(String::new());
            lines.extend(e.description.lines().map(str::to_owned));
        }
    }
    (format!("{word}: {title}"), lines.join("\r\n") + "\r\n")
}

/// The days and times of an event in words, on the clock its JSON was made for.
pub(super) fn when_text(german: bool, e: &EventJson) -> String {
    const DAYS: [(&str, &str); 7] = [
        ("Monday", "Montag"),
        ("Tuesday", "Dienstag"),
        ("Wednesday", "Mittwoch"),
        ("Thursday", "Donnerstag"),
        ("Friday", "Freitag"),
        ("Saturday", "Samstag"),
        ("Sunday", "Sonntag"),
    ];
    const MONTHS: [(&str, &str); 12] = [
        ("January", "Januar"),
        ("February", "Februar"),
        ("March", "März"),
        ("April", "April"),
        ("May", "Mai"),
        ("June", "Juni"),
        ("July", "Juli"),
        ("August", "August"),
        ("September", "September"),
        ("October", "Oktober"),
        ("November", "November"),
        ("December", "Dezember"),
    ];
    let day = |iso: &str| match iso.parse::<NaiveDate>() {
        Err(_) => iso.to_owned(),
        Ok(d) => {
            let weekday = DAYS[d.weekday().num_days_from_monday() as usize];
            let month = MONTHS[d.month0() as usize];
            if german {
                format!("{}, {}. {} {}", weekday.1, d.day(), month.1, d.year())
            } else {
                format!("{}, {} {} {}", weekday.0, d.day(), month.0, d.year())
            }
        }
    };
    let (from, to) = e.time_range.split_once('-').unwrap_or((&e.time_range, ""));
    let one_day = e.start_date == e.end_date;
    match (e.is_all_day, one_day) {
        (true, true) => day(&e.start_date),
        (true, false) => format!("{} – {}", day(&e.start_date), day(&e.end_date)),
        (false, true) if to.is_empty() || to == from => format!("{}, {from}", day(&e.start_date)),
        (false, true) => format!("{}, {from}–{to}", day(&e.start_date)),
        (false, false) => {
            format!(
                "{}, {from} – {}, {to}",
                day(&e.start_date),
                day(&e.end_date)
            )
        }
    }
}

/// What became of a guest's answer in a mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReplyStanding {
    /// the event says so
    Noted,
    /// it says otherwise, and the mail is not surely the guest's: the user may note it (`POST /invitation/reply`)
    Open,
    /// the guest answered again later, or the event is at another time since
    Outdated,
    /// they are no guest of an event of the user's
    Stranger,
    /// it is about one date of a series, which the event does not say
    OneDate,
    /// the calendar server takes answers in by itself
    Server,
}

/// A guest's answer that came by mail.
#[derive(Serialize, ToSchema)]
pub(crate) struct GuestReply {
    guest: InvitationPerson,
    answer: PartStat,
    standing: ReplyStanding,
    /// the user's event (of a series its next date); null when no calendar has it
    #[schema(required)]
    event: Option<EventJson>,
}

/// Reads a guest's answer beside the user's event, and notes it there: when the mail is the guest's own as far as can
/// be told, or the user says so (`by_hand`). `Ok(None)`: the file is none.
pub(super) async fn take_reply(
    state: &AppState,
    user: &CurrentUser,
    file: &InvitationFile,
    by_hand: bool,
) -> Result<Option<GuestReply>, Response> {
    let Some(reply) = own::read_reply(&file.file) else {
        return Ok(None);
    };
    let user_id = user.user_id.as_str();
    let copy = own_copy(state, user_id, &reply.uid).await?;
    let mut answered = GuestReply {
        guest: reply.guest.clone().into(),
        answer: reply.answer.clone(),
        standing: ReplyStanding::Stranger,
        event: None,
    };
    let Some(copy) = copy else {
        return Ok(Some(answered));
    };
    let identities = email_db::list_identities(&state.db, user_id)
        .await
        .map_err(database_error)?;
    let is_mine = itip::organizer(&copy.raw).is_some_and(|o| {
        identities
            .iter()
            .any(|i| i.email.eq_ignore_ascii_case(&o.email))
    });
    if !is_mine {
        return Ok(Some(answered));
    }
    let taken = own::with_reply(&copy.raw, &reply);
    answered.standing = match taken {
        Taken::NoGuest => ReplyStanding::Stranger,
        Taken::OneDate => ReplyStanding::OneDate,
        _ if is_outdated(state, user_id, &reply)
            .await
            .map_err(database_error)? =>
        {
            ReplyStanding::Outdated
        }
        Taken::Already => ReplyStanding::Noted,
        Taken::Changed(_) => ReplyStanding::Open,
    };
    if let (ReplyStanding::Open, Taken::Changed(_)) = (answered.standing, &taken) {
        let (account, client) = require_account_client(state, user, &copy.account_id).await?;
        if itip::is_scheduled_by_server(&copy.raw)
            && client.schedules_itself(&copy.calendar_href).await
        {
            answered.standing = ReplyStanding::Server;
        } else if by_hand || is_from(state, user_id, file, &reply.guest.email).await {
            let written = note(
                state,
                user_id,
                &account,
                &client,
                &copy.calendar_href,
                &reply,
            );
            match written.await {
                Ok(()) => answered.standing = ReplyStanding::Noted,
                // (opening a mail does not fail for it: the button is there)
                Err(e) if by_hand => return Err(write_error("Failed to save event", &e)),
                Err(e) => eprintln!("[invite] noting an answer to {}: {e}", reply.uid),
            }
        }
    }
    if answered.standing == ReplyStanding::Noted {
        remember_reply(state, user_id, &reply)
            .await
            .map_err(database_error)?;
    }
    answered.event = next_of(copy.raw, file.tz).await.map(|mut e| {
        e.account_id = copy.account_id;
        e.calendar_href = copy.calendar_href;
        e
    });
    Ok(Some(answered))
}

/// Whether the guest gave another answer later, or gave this one to an earlier time of the event.
async fn is_outdated(state: &AppState, user_id: &str, reply: &Reply) -> anyhow::Result<bool> {
    let (invited, _) = invited(&state.db, user_id, &reply.uid).await?;
    if invited.is_some_and(|i| reply.version.sequence < i.sequence) {
        return Ok(true);
    }
    let last = sqlx::query(
        "SELECT sequence, stamp FROM event_replies
         WHERE user_id = ? AND uid = ? AND email = ? AND occurrence = ?",
    )
    .bind(user_id)
    .bind(&reply.uid)
    .bind(reply.guest.email.to_lowercase())
    .bind(&reply.occurrence)
    .fetch_optional(&state.db)
    .await?;
    Ok(last.is_some_and(|r| {
        let last = itip::Version {
            sequence: u32::try_from(r.get::<i64, _>(0)).unwrap_or(0),
            stamp: r.get(1),
        };
        reply.version < last
    }))
}

async fn remember_reply(state: &AppState, user_id: &str, reply: &Reply) -> anyhow::Result<()> {
    sqlx::query(
        "INSERT INTO event_replies (user_id, uid, email, occurrence, sequence, stamp)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(user_id, uid, email, occurrence) DO UPDATE SET sequence = excluded.sequence,
             stamp = excluded.stamp",
    )
    .bind(user_id)
    .bind(&reply.uid)
    .bind(reply.guest.email.to_lowercase())
    .bind(&reply.occurrence)
    .bind(i64::from(reply.version.sequence))
    .bind(&reply.version.stamp)
    .execute(&state.db)
    .await?;
    Ok(())
}

/// Whether the mail the file came in is from `address`, and the account's own mail server did not refuse it.
async fn is_from(state: &AppState, user_id: &str, file: &InvitationFile, address: &str) -> bool {
    let (Some(account), Some(mailbox), Some(uid)) =
        (&file.email_account_id, &file.email_mailbox, file.email_uid)
    else {
        return false;
    };
    let Ok(account) = crate::email::owned_account(state, user_id, account).await else {
        return false;
    };
    let head =
        crate::email::messages::load_eml_head(&state.data_dir, account.id(), mailbox, uid).await;
    let Some(head) = head else {
        return false;
    };
    let from = crate::imap_client::single_sender_mailbox(&head).map(|(a, _)| a);
    let Some(from) = from.filter(|f| f.eq_ignore_ascii_case(address)) else {
        return false;
    };
    let ids: Vec<&str> = account
        .authserv_id
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .collect();
    let domain = from.rsplit('@').next().unwrap_or("");
    crate::email::sender::auth_verdict(&head, &ids, domain)
        .is_none_or(|a| a.result != crate::email::sender::AuthResult::Fail)
}

async fn note(
    state: &AppState,
    user_id: &str,
    account: &db::CalDavAccount,
    client: &CalDavClient,
    calendar_href: &str,
    reply: &Reply,
) -> anyhow::Result<()> {
    let uid = reply.uid.as_str();
    let stored = fetch_event_ical(state, client, account.id(), calendar_href, uid)
        .await?
        .ok_or_else(|| anyhow::anyhow!("the event was deleted"))?;
    let href = resolve_event_href(state, account.id(), calendar_href, uid).await;
    let (ical, etag) = put_over(
        state,
        client,
        account.id(),
        calendar_href,
        uid,
        &href,
        stored,
        |raw| match own::with_reply(raw, reply) {
            Taken::Changed(ical) => ical,
            _ => raw.to_owned(),
        },
    )
    .await?;
    optimistic_upsert(
        state,
        user_id,
        account.id(),
        calendar_href,
        &href,
        etag.as_deref(),
        &ical,
        uid,
    )
    .await;
    state
        .sync_manager
        .trigger(user_id, SyncTrigger::Incremental);
    Ok(())
}

/// Notes a guest's answer in the user's event, where the mail did not surely come from the guest.
#[utoipa::path(
    post,
    path = "/invitation/reply",
    request_body = InvitationFile,
    responses(
        (status = 200, body = GuestReply),
        (status = 409, body = ApiError, description = "`no_reply`: the file is no guest's answer; plain text: the event changed on the server meanwhile, twice"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub(crate) async fn note_reply(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(file): Json<InvitationFile>,
) -> Response {
    match take_reply(&state, &user, &file, true).await {
        Ok(Some(reply)) => Json(reply).into_response(),
        Ok(None) => conflict("no_reply"),
        Err(r) => r,
    }
}

#[cfg(test)]
#[path = "inviting_tests.rs"]
mod tests;
