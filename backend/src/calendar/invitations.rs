//! Invitations in the user's mail: what one says beside the user's calendar (`POST /invitation`), the answer to it
//! (`/invitation/answer`) and what a cancelled one leaves (`/invitation/remove`). The browser or phone sends the
//! calendar file itself, since an encrypted mail's is readable only there; `caldav/itip.rs` reads it.
//!
//! The answer is a mail Caley sends to the organizer from the address that was invited (iMIP, RFC 6047), whatever the
//! calendar server can do. Only a copy the server put into the calendar and answers for by itself is left to it.
//! Nothing is sent or changed before the user answers: anyone can mail an invitation, a change or a cancellation, so
//! one counts only for a copy of the same organizer, and never over a later version.

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Json, Response},
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::events::{
    delete_object, fetch_event_ical, optimistic_upsert, put_over, resolve_event_href, write_error,
};
use super::import::SourceMail;
use super::inviting::{GuestReply, take_reply, when_text};
use super::{
    EventJson, NotTold, build_event_json, events_between, require_account_client, require_writable,
    viewer_today, viewer_tz,
};
use crate::api::ApiError;
use crate::caldav::itip::{self, Itip, Method, Person, Standing};
use crate::caldav::{PartStat, Precondition};
use crate::email::send::{CalendarMail, send_calendar_mail};
use crate::oidc::{AppState, CurrentUser};
use crate::sync::SyncTrigger;
use crate::{db, email_db};

/// At most this many events are listed as at the same time.
const MAX_CLASHES: usize = 5;

/// A calendar file from a mail, and the mail.
#[derive(Deserialize, ToSchema)]
pub(crate) struct InvitationFile {
    /// the file's text
    pub(super) file: String,
    /// the viewer's IANA timezone (default, also for an unknown one: the server's)
    #[serde(default, deserialize_with = "viewer_tz")]
    #[schema(value_type = Option<String>)]
    pub(super) tz: Option<chrono_tz::Tz>,
    /// the account of the mail: its addresses are looked for first among the guests
    pub(super) email_account_id: Option<String>,
    /// with `email_uid`, the mail: the event made from it shows it
    pub(super) email_mailbox: Option<String>,
    pub(super) email_uid: Option<u32>,
}

/// The user's answer to an invitation.
#[derive(Deserialize, ToSchema)]
pub(crate) struct AnswerBody {
    #[serde(flatten)]
    invitation: InvitationFile,
    /// `ACCEPTED`, `TENTATIVE` or `DECLINED`
    answer: PartStat,
    /// where the event goes, when no calendar has it yet (not needed for `DECLINED`)
    account_id: Option<String>,
    calendar_href: Option<String>,
    /// the language of the mail's text, `de` or `en` (the default)
    lang: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum InvitationKind {
    /// an invitation, or a change of one
    Request,
    /// the organizer cancels the event (or the occurrence, or the user's part in it)
    Cancel,
}

/// The invitation beside the user's calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum InvitationStanding {
    /// no calendar has the event
    New,
    /// it changes the event the calendar has
    Newer,
    /// the calendar has the event as it is here
    Same,
    /// the calendar has a later version: nothing is left to answer
    Older,
    /// the calendar has an event of this UID that somebody else organizes: this one changes nothing
    Foreign,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct InvitationPerson {
    /// may be empty
    pub name: String,
    pub email: String,
}

impl From<Person> for InvitationPerson {
    fn from(p: Person) -> Self {
        InvitationPerson {
            name: p.name,
            email: p.email,
        }
    }
}

/// An invitation or a cancellation in a mail, as the user sees it now.
#[derive(Serialize, ToSchema)]
pub(crate) struct Invitation {
    kind: InvitationKind,
    /// what is invited to (of a series the next occurrence); in no calendar: `account_id` and `calendar_href` are
    /// empty
    event: EventJson,
    /// it is about one occurrence of a series only
    one_occurrence: bool,
    /// whom the answer goes to. A mail's sender may be somebody else: the reader says so.
    organizer: InvitationPerson,
    /// the user's address that was invited, one of their identities'; null when none was (there is nobody to
    /// answer as) or when the user is the organizer
    #[schema(required)]
    invited: Option<InvitationPerson>,
    /// what the user answered to this version; null for nothing yet
    #[schema(required)]
    answer: Option<PartStat>,
    standing: InvitationStanding,
    /// the calendar that has the event; null for none
    #[schema(required)]
    account_id: Option<String>,
    #[schema(required)]
    calendar_href: Option<String>,
    /// other events at that time, in the calendars shown (at most 5; none for an all-day event)
    clashes: Vec<EventJson>,
}

/// The user's copy of an event.
pub(super) struct Copy {
    pub account_id: String,
    pub calendar_href: String,
    pub raw: String,
}

/// What a request with an invitation is about.
struct Subject {
    itip: Itip,
    copy: Option<Copy>,
    standing: InvitationStanding,
    /// the identity invited, and the guest as the invitation writes them
    me: Option<(email_db::EmailIdentityRow, Person)>,
}

pub(super) fn database_error(e: impl std::fmt::Display) -> Response {
    eprintln!("[invitation] database error: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
}

pub(super) fn conflict(code: &str) -> Response {
    (StatusCode::CONFLICT, Json(ApiError::new(code))).into_response()
}

/// The user's own copy of an event: never a read-only calendar's, and one that others have too only for want of another.
pub(super) async fn own_copy(
    state: &AppState,
    user_id: &str,
    uid: &str,
) -> Result<Option<Copy>, Response> {
    let calendars = db::get_cached_calendars(&state.db, user_id)
        .await
        .map_err(database_error)?;
    Ok(db::events_with_uid(&state.db, user_id, uid)
        .await
        .map_err(database_error)?
        .into_iter()
        .filter_map(|c| {
            let calendar = calendars
                .iter()
                .find(|k| k.account_id == c.account_id && k.href == c.calendar_href)?;
            (!calendar.read_only()).then_some((calendar.shared, c))
        })
        .min_by_key(|(shared, _)| *shared)
        .map(|(_, c)| Copy {
            account_id: c.account_id,
            calendar_href: c.calendar_href,
            raw: c.raw_ical,
        }))
}

/// Reads the file beside the user's calendars and addresses; `Ok(None)` for one that is no invitation.
async fn subject(
    state: &AppState,
    user_id: &str,
    file: &InvitationFile,
) -> Result<Option<Subject>, Response> {
    let Some(itip) = itip::read(&file.file) else {
        return Ok(None);
    };
    let copy = own_copy(state, user_id, &itip.uid).await?;
    let raw = copy.as_ref().map(|c| c.raw.as_str());
    let standing = match raw {
        Some(raw) if !itip.is_of(raw) => InvitationStanding::Foreign,
        _ => match itip.standing(raw) {
            Standing::New => InvitationStanding::New,
            Standing::Newer => InvitationStanding::Newer,
            Standing::Same => InvitationStanding::Same,
            Standing::Older => InvitationStanding::Older,
        },
    };
    let mut identities = email_db::list_identities(&state.db, user_id)
        .await
        .map_err(database_error)?;
    // the mail's own account first (the sort is stable: then the user's order)
    identities.sort_by_key(|i| Some(&i.account_id) != file.email_account_id.as_ref());
    let is_organizer = identities
        .iter()
        .any(|i| i.email.eq_ignore_ascii_case(&itip.organizer.email));
    let me = identities
        .into_iter()
        .filter(|_| !is_organizer)
        .find_map(|i| {
            let guest = itip.invited_as([i.email.as_str()])?;
            Some((i, guest))
        });
    Ok(Some(Subject {
        itip,
        copy,
        standing,
        me,
    }))
}

/// The answer the organizer was told, when it was to this version of the invitation or a later one.
async fn told(state: &AppState, user_id: &str, itip: &Itip) -> Result<Option<PartStat>, Response> {
    let row = sqlx::query(
        "SELECT sequence, stamp, answer FROM invitation_answers
         WHERE user_id = ? AND uid = ? AND occurrence = ?",
    )
    .bind(user_id)
    .bind(&itip.uid)
    .bind(itip.occurrence_key())
    .fetch_optional(&state.db)
    .await
    .map_err(database_error)?;
    Ok(row.and_then(|r| {
        let answered = itip::Version {
            sequence: u32::try_from(r.get::<i64, _>(0)).unwrap_or(0),
            stamp: r.get(1),
        };
        (answered >= itip.version).then(|| PartStat::from_ical(r.get(2)))
    }))
}

async fn remember(
    state: &AppState,
    user_id: &str,
    itip: &Itip,
    answer: &PartStat,
) -> Result<(), Response> {
    sqlx::query(
        "INSERT INTO invitation_answers (user_id, uid, occurrence, sequence, stamp, answer, answered_at)
         VALUES (?, ?, ?, ?, ?, ?, unixepoch())
         ON CONFLICT(user_id, uid, occurrence) DO UPDATE SET sequence = excluded.sequence,
             stamp = excluded.stamp, answer = excluded.answer, answered_at = excluded.answered_at",
    )
    .bind(user_id)
    .bind(&itip.uid)
    .bind(itip.occurrence_key())
    .bind(i64::from(itip.version.sequence))
    .bind(&itip.version.stamp)
    .bind(answer.to_ical())
    .execute(&state.db)
    .await
    .map(|_| ())
    .map_err(database_error)
}

/// When an event is on, on the viewer's clock; `None` for an all-day one.
fn span(e: &EventJson) -> Option<(NaiveDateTime, NaiveDateTime)> {
    if e.is_all_day {
        return None;
    }
    let day = |d: &str| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
    let time = |t: &str| NaiveTime::parse_from_str(t, "%H:%M").ok();
    let (from, to) = e.time_range.split_once('-').unwrap_or((&e.time_range, ""));
    let start = day(&e.start_date)?.and_time(time(from)?);
    let end = match time(to) {
        // (an event that ends at midnight is not on the day it ends)
        Some(NaiveTime::MIN) => day(&e.end_date)?.succ_opt()?.and_time(NaiveTime::MIN),
        Some(to) => day(&e.end_date)?.and_time(to),
        None => start,
    };
    // one without a length counts as a moment of it
    Some((start, end.max(start + TimeDelta::minutes(1))))
}

/// The next occurrence of what the file invites to (else the last), on the viewer's clock.
async fn event_of(itip: &Itip, tz: Option<chrono_tz::Tz>) -> Option<EventJson> {
    next_of(itip.ical.clone(), tz).await
}

/// The next occurrence of an event (else the last), on the clock of `tz`.
pub(super) async fn next_of(raw: String, tz: Option<chrono_tz::Tz>) -> Option<EventJson> {
    let today = viewer_today(tz);
    // (expanding is synchronous work, off the async workers)
    tokio::task::spawn_blocking(move || {
        let first = crate::caldav::parsing::first_day(&raw)?;
        let recurring = raw.contains("\nRRULE") || raw.contains("\nRDATE");
        let event = super::locate::occurrence(&raw, recurring, Some(first), None, today)?;
        Some(build_event_json(&event, "", "", "", tz))
    })
    .await
    .ok()
    .flatten()
}

async fn describe(
    state: &AppState,
    user_id: &str,
    file: &InvitationFile,
) -> Result<Option<Invitation>, Response> {
    let Some(subject) = subject(state, user_id, file).await? else {
        return Ok(None);
    };
    let Some(event) = event_of(&subject.itip, file.tz).await else {
        return Ok(None);
    };
    let mut answer = told(state, user_id, &subject.itip).await?;
    if let (None, Some(copy), Some((_, guest)), InvitationStanding::Same) =
        (&answer, &subject.copy, &subject.me, subject.standing)
        // a copy Caley wrote says what was chosen, which the organizer may not have been told (the mail failed)
        && !itip::is_noted(&copy.raw)
    {
        answer = itip::guests(&copy.raw)
            .into_iter()
            .find(|(p, _)| p.email.eq_ignore_ascii_case(&guest.email))
            .map(|(_, answer)| answer)
            .filter(|a| *a != PartStat::NeedsAction);
    }
    let mut clashes = Vec::new();
    if subject.itip.method == Method::Request
        && let Some((start, end)) = span(&event)
    {
        let mut others: Vec<EventJson> =
            events_between(state, user_id, start.date(), end.date(), file.tz, |_| true)
                .await?
                .into_iter()
                .map(|(_, _, e)| e)
                .filter(|e| {
                    e.uid != event.uid && span(e).is_some_and(|(s, t)| s < end && start < t)
                })
                .collect();
        others.sort_by(|a, b| (&a.start_date, &a.time_range).cmp(&(&b.start_date, &b.time_range)));
        others.truncate(MAX_CLASHES);
        clashes = others;
    }
    Ok(Some(Invitation {
        kind: match subject.itip.method {
            Method::Request => InvitationKind::Request,
            Method::Cancel => InvitationKind::Cancel,
        },
        event,
        one_occurrence: subject.itip.occurrences_only,
        organizer: subject.itip.organizer.into(),
        invited: subject.me.map(|(_, guest)| guest.into()),
        answer,
        standing: subject.standing,
        account_id: subject.copy.as_ref().map(|c| c.account_id.clone()),
        calendar_href: subject.copy.map(|c| c.calendar_href),
        clashes,
    }))
}

/// What a calendar file from a mail is: an invitation (or a change, a cancellation), a guest's answer to one of the
/// user's, or neither (a file to import).
#[derive(Serialize, ToSchema)]
pub(crate) struct MailedInvitation {
    #[schema(required)]
    invitation: Option<Invitation>,
    #[schema(required)]
    reply: Option<GuestReply>,
}

/// Reads a calendar file that came by mail beside the user's calendar. A guest's answer is noted in the user's event
/// when the mail is the guest's own (its single sender, not refused by the user's mail server).
#[utoipa::path(
    post,
    path = "/invitation",
    request_body = InvitationFile,
    responses(
        (status = 200, body = MailedInvitation, description = "both null for a file that is neither (one to import)"),
        (status = 500, description = "database error (plain text)")
    )
)]
pub(crate) async fn read_invitation(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(file): Json<InvitationFile>,
) -> Response {
    let reply = match take_reply(&state, &user, &file, false).await {
        Ok(reply) => reply,
        Err(r) => return r,
    };
    let invitation = match &reply {
        Some(_) => None,
        None => match describe(&state, &user.user_id, &file).await {
            Ok(invitation) => invitation,
            Err(r) => return r,
        },
    };
    Json(MailedInvitation { invitation, reply }).into_response()
}

/// The invitation as it is after a change of the user's.
async fn now(state: &AppState, user_id: &str, file: &InvitationFile) -> Response {
    match describe(state, user_id, file).await {
        Ok(Some(invitation)) => Json(invitation).into_response(),
        Ok(None) => conflict("no_invitation"),
        Err(r) => r,
    }
}

/// Answers an invitation: the event goes into the calendar (an accepted or tentative one; a declined one is taken
/// out of it), then the organizer is told by mail.
#[utoipa::path(
    post,
    path = "/invitation/answer",
    request_body = AnswerBody,
    responses(
        (status = 200, body = Invitation, description = "the organizer was told"),
        (status = 400, body = ApiError, description = "`not_an_answer`: `NEEDS-ACTION`; `no_calendar`: none named for a new event"),
        (status = 403, body = ApiError, description = "`read_only`: the calendar is read-only"),
        (status = 404, description = "no such CalDAV or mail account (plain text)"),
        (status = 409, body = ApiError, description = "`no_invitation`: the file is none; `not_invited`: no address of the user's is a guest; `outdated`: the calendar has a later version; `foreign`: it has an event of this UID that somebody else organizes; plain text: the event changed on the server meanwhile, twice"),
        (status = 500, description = "the CalDAV server refused the event, nobody was told (plain text)"),
        (status = 502, body = NotTold, description = "`not_told`: the calendar is as answered, but the mail to the organizer was not sent (`detail` says why); the same request again sends it")
    )
)]
pub(crate) async fn answer_invitation(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(AnswerBody {
        invitation: file,
        answer,
        account_id,
        calendar_href,
        lang,
    }): Json<AnswerBody>,
) -> Response {
    if answer == PartStat::NeedsAction {
        return super::bad_request("not_an_answer");
    }
    let subject = match subject(&state, &user.user_id, &file).await {
        Ok(Some(s)) if s.itip.method == Method::Request => s,
        Ok(_) => return conflict("no_invitation"),
        Err(r) => return r,
    };
    let itip = &subject.itip;
    let Some((identity, guest)) = &subject.me else {
        return conflict("not_invited");
    };
    match subject.standing {
        InvitationStanding::Older => return conflict("outdated"),
        InvitationStanding::Foreign => return conflict("foreign"),
        _ => {}
    }
    let source = match SourceMail::named(
        &state,
        &user.user_id,
        file.email_account_id.clone(),
        file.email_mailbox.clone(),
        file.email_uid,
    )
    .await
    {
        Ok(source) => source,
        Err(r) => return r,
    };

    let target = match &subject.copy {
        Some(copy) => Some((copy.account_id.clone(), copy.calendar_href.clone())),
        None if answer == PartStat::Declined => None,
        None => match (
            account_id.filter(|a| !a.is_empty()),
            calendar_href.filter(|h| !h.is_empty()),
        ) {
            (Some(account), Some(href)) => Some((account, href)),
            _ => return super::bad_request("no_calendar"),
        },
    };
    let mut server_tells = false;
    if let Some((account_id, calendar_href)) = target {
        let (account, client) = match require_account_client(&state, &user, &account_id).await {
            Ok(c) => c,
            Err(r) => return r,
        };
        if let Err(r) = require_writable(&state, account.id(), &calendar_href).await {
            return r;
        }
        if let (Some(copy), InvitationStanding::Same) = (&subject.copy, subject.standing) {
            server_tells = itip::is_scheduled_by_server(&copy.raw)
                && client.schedules_itself(&calendar_href).await;
        }
        let change = if server_tells {
            Change::Put(Box::new(|raw| {
                itip::with_my_answer(raw, &guest.email, &answer, &itip.occurrence_key())
            }))
        } else if answer == PartStat::Declined {
            Change::Remove
        } else {
            Change::Put(Box::new(|raw| {
                itip.accepted(Some(raw), &guest.email, &answer)
            }))
        };
        let written = write(
            &state,
            &user,
            &account,
            &client,
            &calendar_href,
            itip,
            subject.copy.is_some(),
            change,
            || itip.accepted(None, &guest.email, &answer),
        )
        .await;
        if let Err(r) = written {
            return r;
        }
        if let Some(source) = &source
            && answer != PartStat::Declined
        {
            source
                .link(&state.db, account.id(), &calendar_href, &itip.uid)
                .await;
        }
    }

    if !server_tells {
        let name = if identity.name.trim().is_empty() {
            &identity.email
        } else {
            &identity.name
        };
        let event = event_of(itip, file.tz).await;
        let (subject, text) = answer_text(lang.as_deref(), name, &answer, event.as_ref());
        let sent = send_calendar_mail(
            &state,
            &user.user_id,
            CalendarMail {
                identity_id: &identity.identity_id,
                to: std::slice::from_ref(&itip.organizer),
                subject: &subject,
                text: &text,
                method: "REPLY",
                ics: &itip.reply(guest, &answer),
            },
        )
        .await;
        if let Err(refused) = sent {
            return not_told(refused).await;
        }
    }
    if let Err(r) = remember(&state, &user.user_id, itip, &answer).await {
        return r;
    }
    now(&state, &user.user_id, &file).await
}

/// The 502 for a mail that was not sent, with what the mail server said.
pub(super) async fn not_told(refused: Response) -> Response {
    let why = axum::body::to_bytes(refused.into_body(), 4096)
        .await
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    (
        StatusCode::BAD_GATEWAY,
        Json(NotTold {
            error: "not_told",
            detail: why,
        }),
    )
        .into_response()
}

/// The subject and text of the mail with an answer, for people (programs read the calendar part).
fn answer_text(
    lang: Option<&str>,
    name: &str,
    answer: &PartStat,
    event: Option<&EventJson>,
) -> (String, String) {
    let german = lang == Some("de");
    let title = event.map_or("", |e| e.summary.as_str());
    let (word, sentence) = match (answer, german) {
        (PartStat::Accepted, false) => ("Accepted", "has accepted the invitation"),
        (PartStat::Tentative, false) => ("Maybe", "may attend"),
        (_, false) => ("Declined", "has declined the invitation"),
        (PartStat::Accepted, true) => ("Zugesagt", "hat die Einladung angenommen"),
        (PartStat::Tentative, true) => ("Vielleicht", "kommt vielleicht"),
        (_, true) => ("Abgesagt", "hat die Einladung abgelehnt"),
    };
    let when = event.map_or(String::new(), |e| when_text(german, e));
    (
        format!("{word}: {title}"),
        format!("{name} {sentence}.\r\n\r\n{title}\r\n{when}\r\n"),
    )
}

/// What an answer or a cancellation does to the copy in the calendar.
enum Change<'a> {
    Put(Box<dyn Fn(&str) -> String + Send + Sync + 'a>),
    /// what the invitation is about goes: the event, or one occurrence of it
    Remove,
}

/// Writes the user's copy: `change` over the one that is there (read anew, `If-Match`), else `fresh` as a new object.
#[allow(clippy::too_many_arguments)]
async fn write(
    state: &AppState,
    user: &CurrentUser,
    account: &db::CalDavAccount,
    client: &crate::caldav::CalDavClient,
    calendar_href: &str,
    itip: &Itip,
    is_there: bool,
    change: Change<'_>,
    fresh: impl Fn() -> String,
) -> Result<(), Response> {
    let uid = itip.uid.as_str();
    let href = resolve_event_href(state, account.id(), calendar_href, uid).await;
    let failed = |e: anyhow::Error| {
        eprintln!("[invitation] writing {uid}: {e}");
        write_error("Failed to save event", &e)
    };
    let stored = if is_there {
        fetch_event_ical(state, client, account.id(), calendar_href, uid)
            .await
            .map_err(failed)?
    } else {
        None
    };
    // the server's copy may be newer than the cached one the user was shown
    if let Some((raw, _)) = &stored {
        if !itip.is_of(raw) {
            return Err(conflict("foreign"));
        }
        if itip.standing(Some(raw)) == Standing::Older {
            return Err(conflict("outdated"));
        }
    }
    let written = match (stored, change) {
        (Some(stored), Change::Put(build)) => {
            put_over(
                state,
                client,
                account.id(),
                calendar_href,
                uid,
                &href,
                stored,
                build,
            )
            .await
        }
        (Some(stored), Change::Remove) if itip.removed_from(&stored.0).is_some() => {
            put_over(
                state,
                client,
                account.id(),
                calendar_href,
                uid,
                &href,
                stored,
                |raw| itip.removed_from(raw).unwrap_or_else(|| raw.to_owned()),
            )
            .await
        }
        (Some((_, etag)), Change::Remove) => {
            delete_object(client, &href, etag.as_deref())
                .await
                .map_err(failed)?;
            let _ = db::delete_cached_event(&state.db, account.id(), calendar_href, uid).await;
            state.sse_broadcaster.send(
                &user.user_id,
                crate::sse::SseMessage::EventRemoved {
                    account_id: account.id().as_str().to_owned(),
                    uid: uid.to_owned(),
                    calendar_href: calendar_href.to_owned(),
                },
            );
            return Ok(());
        }
        (None, Change::Remove) => return Ok(()),
        (None, Change::Put(_)) => {
            let ical = fresh();
            client
                .put_event(&href, &ical, Precondition::New)
                .await
                .map(|etag| (ical, etag))
        }
    };
    let (ical, etag) = written.map_err(failed)?;
    optimistic_upsert(
        state,
        &user.user_id,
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
        .trigger(&user.user_id, SyncTrigger::Incremental);
    Ok(())
}

/// Takes an event its organizer cancelled (or one occurrence of it) out of the calendar. Nobody is told.
#[utoipa::path(
    post,
    path = "/invitation/remove",
    request_body = InvitationFile,
    responses(
        (status = 200, body = Invitation),
        (status = 403, body = ApiError, description = "`read_only`: the calendar is read-only"),
        (status = 409, body = ApiError, description = "`no_invitation`: the file is no cancellation; `outdated`: the calendar has a later version; `foreign`: somebody else organizes the event it has; plain text: the event changed on the server meanwhile, twice"),
        (status = 500, description = "the CalDAV server refused it (plain text)")
    )
)]
pub(crate) async fn remove_cancelled(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(file): Json<InvitationFile>,
) -> Response {
    let subject = match subject(&state, &user.user_id, &file).await {
        Ok(Some(s)) if s.itip.method == Method::Cancel => s,
        Ok(_) => return conflict("no_invitation"),
        Err(r) => return r,
    };
    match subject.standing {
        InvitationStanding::Older => return conflict("outdated"),
        InvitationStanding::Foreign => return conflict("foreign"),
        _ => {}
    }
    if let Some(copy) = &subject.copy {
        let (account, client) = match require_account_client(&state, &user, &copy.account_id).await
        {
            Ok(c) => c,
            Err(r) => return r,
        };
        if let Err(r) = require_writable(&state, account.id(), &copy.calendar_href).await {
            return r;
        }
        let written = write(
            &state,
            &user,
            &account,
            &client,
            &copy.calendar_href,
            &subject.itip,
            true,
            Change::Remove,
            String::new,
        )
        .await;
        if let Err(r) = written {
            return r;
        }
    }
    now(&state, &user.user_id, &file).await
}

/// This file's routes, relative to `/api` (api.rs).
pub(super) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(read_invitation))
        .routes(routes!(answer_invitation))
        .routes(routes!(remove_cancelled))
}

#[cfg(test)]
#[path = "invitations_tests.rs"]
pub(super) mod tests;
