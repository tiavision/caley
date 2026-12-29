use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub struct Calendar {
    pub name: String,
    pub href: String,
    pub color: Option<String>,
    /// the collection takes VEVENTs (its supported-calendar-component-set; none given: both)
    pub has_events: bool,
    /// the collection takes VTODOs
    pub has_tasks: bool,
    /// its `current-user-privilege-set` grants neither `write`, `write-content` nor `all` (none given: writable)
    pub read_only: bool,
    /// others have it too, as far as the server says (its owner is somebody else, or people are invited to it)
    pub shared: bool,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Alarm {
    pub trigger_type: String,     // "start" | "end" | "absolute"
    pub minutes: Option<i64>,     // for relative: negative = before, positive = after
    pub datetime: Option<String>, // for absolute: UTC ISO 8601 (e.g. "20260514T090000Z")
}

#[derive(Debug, Serialize, Deserialize, Clone, Default, PartialEq, utoipa::ToSchema)]
#[serde(rename_all = "SCREAMING-KEBAB-CASE")]
pub enum PartStat {
    #[default]
    NeedsAction,
    Accepted,
    Declined,
    Tentative,
}

impl PartStat {
    pub fn from_ical(s: &str) -> Self {
        match s {
            "ACCEPTED" => Self::Accepted,
            "DECLINED" => Self::Declined,
            "TENTATIVE" => Self::Tentative,
            _ => Self::NeedsAction,
        }
    }

    pub fn to_ical(&self) -> &'static str {
        match self {
            Self::NeedsAction => "NEEDS-ACTION",
            Self::Accepted => "ACCEPTED",
            Self::Declined => "DECLINED",
            Self::Tentative => "TENTATIVE",
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Attendee {
    pub cn: String,
    pub email: String,
    pub partstat: PartStat,
}

#[derive(Serialize)]
pub struct Event {
    pub uid: String,
    pub summary: String,
    pub description: String,
    pub location: String,
    pub dtstart: String,
    pub dtend: Option<String>,
    pub date: NaiveDate,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    /// UTC epoch seconds for anchored (non-floating) timed events; `None`
    /// for all-day and floating events, whose wall clock has no fixed instant.
    #[serde(skip)]
    pub start_ts: Option<i64>,
    #[serde(skip)]
    pub end_ts: Option<i64>,
    pub is_all_day: bool,
    pub tz: String,
    pub is_recurring: bool,
    pub recurrence: Option<RecurrenceInfo>,
    pub master_dtstart: String,
    /// An occurrence of a recurring event: its original start (its RECURRENCE-ID, formatted as `dtstart` is) and
    /// that start's timezone (as `tz`), also once an override has moved it; empty for other events.
    pub recurrence_id: String,
    pub recurrence_tz: String,
    pub alarms: Vec<Alarm>,
    pub attendees: Vec<Attendee>,
    /// the address of its ORGANIZER, or empty
    pub organizer: String,
    /// a server that exchanges invitations may tell the guests or the organizer of a change (its ORGANIZER is not left
    /// to the client)
    pub server_tells: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RecurrenceInfo {
    pub freq: String,
    pub interval: u32,
    #[schema(required)]
    pub until: Option<String>,
    #[schema(required)]
    pub count: Option<u32>,
    pub by_day: Vec<String>,
    pub by_month_day: Vec<u32>,
    pub by_month: Vec<u32>,
    pub by_set_pos: Vec<i32>,
}

pub struct SyncResult {
    pub new_token: String,
    pub changed: Vec<(String, String, String)>, // (href, etag, raw_ical)
    pub deleted: Vec<String>,
}
