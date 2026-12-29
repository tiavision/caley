export type PartStat = 'NEEDS-ACTION' | 'ACCEPTED' | 'DECLINED' | 'TENTATIVE';

export interface AlarmFields {
  direction: string;
  value: string;
  unit: string;
  datetime: string;
}

export interface AttendeeFields {
  cn: string;
  email: string;
  partstat: PartStat;
}

export interface RecurrenceInfo {
  freq: string;
  interval?: number;
  by_day?: string[];
  by_month_day?: number[];
  by_month?: number[];
  by_set_pos?: number[];
  until?: string | null;
  count?: number | null;
}

export interface EventJson {
  account_id: string;
  uid: string;
  time_range: string;
  summary: string;
  color: string;
  dtstart: string;
  dtend: string;
  /** the first and last day (YYYY-MM-DD, inclusive) the event is on, in the viewer's zone: a multi-day event is in
   * every day's list of /api/events between them */
  start_date: string;
  end_date: string;
  is_all_day: boolean;
  /** IANA name or raw TZID label; '' means floating time (naive dtstart). */
  tz: string;
  location: string;
  description: string;
  is_recurring: boolean;
  recurrence: RecurrenceInfo | null;
  calendar_href: string;
  master_dtstart: string;
  /** an occurrence of a recurring event: its original start (RECURRENCE-ID) and that start's timezone, also once an
   * override moved it (what saving the occurrence alone names); '' for other events */
  recurrence_id: string;
  recurrence_tz: string;
  alarms: AlarmFields[];
  attendees: AttendeeFields[];
  /** who invited, by address; '' for none */
  organizer: string;
  /** the calendar server may tell the guests or the organizer of a change by itself */
  server_tells: boolean;
  /** its calendar is read-only (CalendarJson.read_only): shown, not changed */
  read_only: boolean;
}

export interface SourceEmailJson {
  account_id: string;
  mailbox: string;
  uid: number;
  from: string | null;
  subject: string | null;
  sent_at: number | null;
}

export interface MessageEventGroupJson {
  account_id: string;
  mailbox: string;
  uid: number;
  events: EventJson[];
}

export interface DayEventsJson {
  date_iso: string;
  day_name: string;
  is_today: boolean;
  events: EventJson[];
}

export interface CalendarJson {
  account_id: string;
  href: string;
  name: string;
  color: string | null;
  is_active: boolean;
  /** the collection takes events (VEVENT; its supported component set, none: both) */
  has_events: boolean;
  /** the collection takes tasks (VTODO) */
  has_tasks: boolean;
  /** Caley writes nothing to it: the server's privileges or the user's switch (POST /api/calendar/read-only) */
  read_only: boolean;
  /** the server grants no write privilege: the user cannot make it writable */
  server_read_only: boolean;
  /** others have it too, as far as its server says */
  shared?: boolean;
}

export interface MonthDayJson {
  day_number: number;
  date_str: string;
  is_current_month: boolean;
  event_colors: string[];
}

export interface TypedEntry {
  value: string;
  type_label: string;
  /** a name of the user's own, shown in place of its type */
  name?: string;
}

export interface AddressEntry {
  street: string;
  city: string;
  region: string;
  postal: string;
  country: string;
  type_label: string;
}

export interface ContactJson {
  account_id: string;
  uid: string;
  addressbook_href: string;
  fn_name: string;
  emails: TypedEntry[];
  phones: TypedEntry[];
  addresses: AddressEntry[];
  org: string;
  /** a company, not a person; those whose `org` is its name belong to it */
  company: boolean;
  has_photo: boolean;
  /** the photo's version, for its URL (null without a photo) */
  photo_rev: string | null;
}

export interface AddressbookJson {
  account_id: string;
  href: string;
  name: string;
}

export interface CalDavAccountJson {
  account_id: string;
  display_name: string;
  caldav_base_url: string;
  caldav_username: string;
  has_password: boolean;
  sort_order: number;
  calendars: CalendarJson[];
  addressbooks: AddressbookJson[];
}

export interface ContactsResponse {
  addressbooks: AddressbookJson[];
  contacts: ContactJson[];
}

export interface MonthGridJson {
  month: string;
  month_name: string;
  month_number: number;
  year: number;
  days: MonthDayJson[];
  prev_month: string;
  next_month: string;
}
