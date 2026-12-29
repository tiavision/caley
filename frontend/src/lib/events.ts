// Pure helpers for the event components (src/components/event-detail.html, event-form.html) and the
// calendar and search pages. Exported to templates through src/sinter.helpers.ts; nothing here touches
// the DOM, storage or the network.
import { m } from '@tiaforge-ui/sinter/messages';
import type {
  AlarmFields, AttendeeFields, CalDavAccountJson, CalendarJson, ContactJson, DayEventsJson, EventJson, PartStat, RecurrenceInfo,
} from '../types/calendar.ts';
import { dateFromEventValue, localDateIso } from './format.ts';
import { browserTimeZone, dateFormat } from './date-format.ts';

// ── Calendars ───────────────────────────────────────────────────────────────

/** The "Create calendar" dialog (src/components/create-calendar-dialog.html). */
export interface CalendarDraft { name: string; account_id: string; color: string; useColor: boolean }

/** An empty draft in the first account. */
export function newCalendarDraft(accounts: readonly Pick<CalDavAccountJson, 'account_id'>[]): CalendarDraft {
  return { name: '', account_id: accounts[0]?.account_id ?? '', color: '#4a90d9', useColor: false };
}

/** POST /api/calendar (form encoded): the color only when chosen. */
export function newCalendarBody(d: CalendarDraft): { name: string; account_id: string; color: string | null } {
  return { name: d.name.trim(), account_id: d.account_id, color: d.useColor && d.color ? d.color : null };
}

// ── Keys ────────────────────────────────────────────────────────────────────

/** A calendar's identity, as the search `cal` parameter and the form's calendar select carry it. */
export function calendarKey(c: Pick<CalendarJson, 'account_id' | 'href'>): string {
  return `${c.account_id}\0${c.href}`;
}

/** One occurrence of an event (recurring events repeat uid and differ by dtstart). */
export function eventKey(ev: Pick<EventJson, 'account_id' | 'calendar_href' | 'uid' | 'dtstart'>): string {
  return `${ev.account_id}\0${ev.calendar_href}\0${ev.uid}\0${ev.dtstart}`;
}

type EventId = Pick<EventJson, 'account_id' | 'calendar_href' | 'uid'>;

/** Whether `ev` is the event `id` names (every occurrence of a series is). */
export function sameEvent(ev: EventId | null, id: EventId): boolean {
  return !!ev && ev.account_id === id.account_id && ev.calendar_href === id.calendar_href && ev.uid === id.uid;
}

/** The calendar's name for an event, or ''. */
export function calendarName(calendars: readonly CalendarJson[], ev: Pick<EventJson, 'account_id' | 'calendar_href'>): string {
  return calendars.find((c) => c.account_id === ev.account_id && c.href === ev.calendar_href)?.name ?? '';
}

// ── Event detail ────────────────────────────────────────────────────────────

export type Tone = 'success' | 'danger' | 'warning' | 'neutral';

export function partstatTone(partstat: PartStat): Tone {
  if (partstat === 'ACCEPTED') return 'success';
  if (partstat === 'DECLINED') return 'danger';
  if (partstat === 'TENTATIVE') return 'warning';
  return 'neutral';
}

export function partstatLabel(partstat: PartStat): string {
  // messages by name, so the page's language file holds what it uses
  switch (partstat) {
    case 'ACCEPTED': return m.event_attendeeStatusAccepted();
    case 'DECLINED': return m.event_attendeeStatusDeclined();
    case 'TENTATIVE': return m.event_attendeeStatusTentative();
    default: return m.event_attendeeStatusNeedsAction();
  }
}

export function attendeeLabel(a: Pick<AttendeeFields, 'cn' | 'email'>): string {
  return a.cn ? `${a.cn} <${a.email}>` : a.email;
}

/** Long date of an event's start in the viewer's zone (timed values) or as written (all-day). */
export function eventDateLong(dtstart: string, locale: string): string {
  if (dtstart.includes('T') && dtstart.includes('-')) {
    const d = dateFromEventValue(dtstart);
    if (d) return dateFormat(locale, { dateStyle: 'long' }).format(d);
  }
  const datePart = dtstart.split('T')[0]!.replace(/(\d{4})(\d{2})(\d{2})/, '$1-$2-$3');
  const [y, mo, d] = datePart.split('-').map(Number);
  if (!y || !mo || !d) return dtstart;
  return dateFormat(locale, { dateStyle: 'long' }).format(new Date(y, mo - 1, d));
}

// ── Event form ──────────────────────────────────────────────────────────────

/** The recurrence builder's fields (src/components/event-form.html). */
export interface RecurrenceDraft {
  freq: string;
  interval: number | null;
  by_day: string[];
  monthly_mode: 'by_day' | 'by_setpos';
  monthday: number | null;
  setpos: string;
  setpos_day: string;
  end_type: 'never' | 'count' | 'until';
  count: number | null;
  until: string;
}

/** What src/components/event-form.html edits; eventFormBody() turns it into the POST /api/event form. */
export interface EventDraft {
  mode: 'create' | 'edit';
  scope: 'series' | 'this_instance';
  uid: string;
  summary: string;
  /** the first day (YYYY-MM-DD) */
  date: string;
  /** the last day of an all-day event, the day a timed one ends on (YYYY-MM-DD, not before `date`) */
  end_date: string;
  /** days from `date` to `end_date`, kept when the start date changes (the event moves, its length stays) */
  span_days: number;
  /** the end time was filled in by the form (withStartTime()), not given: a new start time fills it in again */
  auto_end: boolean;
  /** the event as stored repeats (not the recurrence as edited in the form): what Delete removes, the series */
  repeats: boolean;
  is_all_day: boolean;
  start_time: string;
  end_time: string;
  location: string;
  description: string;
  tz: string;
  original_tz: string;
  original_dtstart: string;
  original_calendar_href: string;
  original_account_id: string;
  /** calendarKey() of the target calendar */
  cal: string;
  alarms: AlarmFields[];
  attendees: AttendeeFields[];
  /** EventJson's (guests.ts) */
  organizer: string;
  server_tells: boolean;
  rec: RecurrenceDraft;
}

export const WEEKDAYS: ReadonlyArray<{ code: string; label: () => string }> = [
  { code: 'MO', label: m.event_dayMo }, { code: 'TU', label: m.event_dayTu }, { code: 'WE', label: m.event_dayWe },
  { code: 'TH', label: m.event_dayTh }, { code: 'FR', label: m.event_dayFr }, { code: 'SA', label: m.event_daySa },
  { code: 'SU', label: m.event_daySu },
];

/** Weekday codes with their short names, Monday first. */
export function weekdays(): Array<{ code: string; label: string }> {
  return WEEKDAYS.map((d) => ({ code: d.code, label: d.label() }));
}

function userTz(): string {
  return browserTimeZone() || 'UTC';
}

/** YYYY-MM-DD `n` days after `iso` (calendar days: no time of day, no DST). */
export function shiftIso(iso: string, n: number): string {
  const [y, mo, d] = iso.split('-').map(Number);
  if (!y || !mo || !d) return iso;
  return new Date(Date.UTC(y, mo - 1, d + n)).toISOString().slice(0, 10);
}

/** Calendar days from `a` to `b` (both YYYY-MM-DD); 0 when either is not a date. */
export function daysBetween(a: string, b: string): number {
  const t = (iso: string) => { const [y, mo, d] = iso.split('-').map(Number); return y && mo && d ? Date.UTC(y, mo - 1, d) : NaN; };
  const days = Math.round((t(b) - t(a)) / 86400000);
  return Number.isFinite(days) ? days : 0;
}

/** The form's end before its start: the end date before the start date, or on the same day an end time before the start time. */
export function endsBeforeStart(d: Pick<EventDraft, 'date' | 'end_date' | 'is_all_day' | 'start_time' | 'end_time'>): boolean {
  if (d.end_date && d.end_date < d.date) return true;
  return !d.is_all_day && (!d.end_date || d.end_date === d.date) && !!d.start_time && !!d.end_time && d.end_time < d.start_time;
}

function emptyRecurrence(): RecurrenceDraft {
  return {
    freq: '', interval: 1, by_day: [], monthly_mode: 'by_day', monthday: 1, setpos: '1', setpos_day: 'MO',
    end_type: 'never', count: 1, until: '',
  };
}

function recurrenceDraft(rec: RecurrenceInfo | null): RecurrenceDraft {
  const r = emptyRecurrence();
  if (!rec?.freq) return r;
  r.freq = rec.freq;
  r.interval = rec.interval || 1;
  if (rec.freq === 'WEEKLY') r.by_day = rec.by_day ? [...rec.by_day] : [];
  if (rec.freq === 'MONTHLY') {
    if (rec.by_set_pos?.length) { r.monthly_mode = 'by_setpos'; r.setpos = String(rec.by_set_pos[0]); r.setpos_day = rec.by_day?.[0] || 'MO'; }
    else { r.monthly_mode = 'by_day'; r.monthday = rec.by_month_day?.[0] || 1; }
  }
  if (rec.count) { r.end_type = 'count'; r.count = rec.count; }
  else if (rec.until) { r.end_type = 'until'; r.until = rec.until.split(' ')[0]!; }
  return r;
}

/** The server's alarm time (`20240101T100000Z` or ISO) as a datetime-local value in the viewer's zone. */
function alarmInputValue(dt: string): string {
  if (!dt) return '';
  const iso = dt.replace(/^(\d{4})(\d{2})(\d{2})T(\d{2})(\d{2})(\d{2})Z?$/, '$1-$2-$3T$4:$5:$6Z');
  const d = new Date(iso);
  if (isNaN(d.getTime())) return '';
  return new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 16);
}

/** The collections an event may go to: those that take events (a task list does not) and are not read-only (by the
 * server or the user's switch): the event form's and the import's choices. */
export function eventCalendars<C extends Pick<CalendarJson, 'has_events' | 'read_only'>>(calendars: readonly C[]): C[] {
  return calendars.filter((c) => c.has_events && !c.read_only);
}

/**
 * A new event on `date` (YYYY-MM-DD) in the remembered calendar `defaultCal` (a calendarKey) when it is
 * still active, else the first active calendar, else the first one; only calendars that take events.
 */
export function newEventDraft(allCalendars: readonly CalendarJson[], date: string, defaultCal: string): EventDraft {
  const calendars = eventCalendars(allCalendars);
  const stored = defaultCal ? calendars.find((c) => calendarKey(c) === defaultCal && c.is_active) : undefined;
  const selected = stored ?? calendars.find((c) => c.is_active) ?? calendars[0];
  return {
    mode: 'create', scope: 'series', uid: '', summary: '', date, end_date: date, span_days: 0, auto_end: false, repeats: false, is_all_day: true, start_time: '', end_time: '',
    location: '', description: '', tz: userTz(), original_tz: '', original_dtstart: '', original_calendar_href: '',
    original_account_id: '', cal: selected ? calendarKey(selected) : '', alarms: [], attendees: [], organizer: '', server_tells: false, rec: emptyRecurrence(),
  };
}

/** Today in the viewer's zone as YYYY-MM-DD (pass `$now`). */
export function todayIso(now: Date): string {
  return localDateIso(now);
}

/** An occurrence's original start (an override moved elsewhere: its RECURRENCE-ID), naming it to the server. */
export function occurrenceStart(ev: EventJson): string {
  return ev.recurrence_id || ev.dtstart;
}

/** The zone of `occurrenceStart(ev)`. */
export function occurrenceTz(ev: EventJson): string {
  return ev.recurrence_id ? ev.recurrence_tz : ev.tz || '';
}

/**
 * Edits `ev`, the whole series or this one occurrence. The event is always saved in the browser's zone
 * (re-anchoring it); the master's original zone is kept only for RECURRENCE-ID/EXDATE targeting.
 */
export function editEventDraft(ev: EventJson, scope: 'series' | 'this_instance'): EventDraft {
  const dtstart = scope === 'series' && ev.is_recurring && ev.master_dtstart ? ev.master_dtstart : ev.dtstart;
  let date = dtstart.split('T')[0] || '', start = '', end = '';
  // the length in days, from this occurrence (a series' master has the same): DTEND of an all-day event is the day
  // after its last, a timed one ends on the day of its end
  let span = 0;
  if (ev.is_all_day) {
    const endDay = ev.dtend.split('T')[0] ?? '';
    if (endDay) span = Math.max(0, daysBetween(ev.dtstart.split('T')[0] ?? '', endDay) - 1);
  } else {
    const hm = (d: Date) => String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0');
    const s = dateFromEventValue(dtstart);
    const e = ev.dtend ? dateFromEventValue(ev.dtend) : null;
    const occStart = dateFromEventValue(ev.dtstart);
    if (s) { date = localDateIso(s); start = hm(s); }
    if (e) end = hm(e);
    if (e && occStart) span = Math.max(0, daysBetween(localDateIso(occStart), localDateIso(e)));
  }
  return {
    mode: 'edit', scope, uid: ev.uid, summary: ev.summary, date, end_date: shiftIso(date, span), span_days: span, auto_end: false, repeats: ev.is_recurring,
    is_all_day: ev.is_all_day, start_time: start, end_time: end,
    // an occurrence names its original start (an override moved it elsewhere: its dtstart is where it is now)
    location: ev.location, description: ev.description, tz: userTz(), original_tz: occurrenceTz(ev),
    original_dtstart: occurrenceStart(ev), original_calendar_href: ev.calendar_href, original_account_id: ev.account_id,
    cal: calendarKey({ account_id: ev.account_id, href: ev.calendar_href }),
    alarms: ev.alarms.map((a) => ({ ...a, datetime: a.direction === 'absolute' ? alarmInputValue(a.datetime) : a.datetime })),
    attendees: ev.attendees.map((a) => ({ ...a })), organizer: ev.organizer, server_tells: ev.server_tells,
    rec: scope === 'series' && ev.is_recurring ? recurrenceDraft(ev.recurrence) : emptyRecurrence(),
  };
}

export function newAlarm(): AlarmFields {
  return { direction: 'before-start', value: '15', unit: '1', datetime: '' };
}

export function newAttendee(): AttendeeFields {
  return { cn: '', email: '', partstat: 'NEEDS-ACTION' };
}

// ── Moving an event to another day (dragged in the week or month grid) ──────────────────────────────────────

/** A chip of the week or month grid: an event of several days has one on each of its days. */
export function chipKey(iso: string, ev: Pick<EventJson, 'account_id' | 'calendar_href' | 'uid' | 'dtstart'>): string {
  return `${iso}\0${eventKey(ev)}`;
}

/** The chip being dragged: its event and the day it is on. */
export interface MovingChip { event: EventJson; day: string }

/** The chip of `key` (chipKey()) in the days shown, or null. */
export function chipByKey(days: readonly DayEventsJson[], key: string): MovingChip | null {
  for (const day of days) for (const ev of day.events) if (chipKey(day.date_iso, ev) === key) return { event: ev, day: day.date_iso };
  return null;
}

/** The event of `key` (eventKey()) in the days shown, or null. */
export function eventByKey(days: readonly DayEventsJson[], key: string): EventJson | null {
  for (const day of days) for (const ev of day.events) if (eventKey(ev) === key) return ev;
  return null;
}

/** The day an event (this occurrence) starts on, in the viewer's time: the day the grids show it under first. */
export function eventDay(ev: EventJson): string {
  if (ev.is_all_day) return ev.dtstart.split('T')[0] ?? '';
  const d = dateFromEventValue(ev.dtstart);
  return d ? localDateIso(d) : ev.dtstart.split('T')[0] ?? '';
}

/**
 * The URL's `event` parameter for an open event (the calendar and search pages: Back closes it, a reload opens it
 * again): the day it starts on (eventDay(), which GET /events is asked for on a reload), then the event, as eventKey()
 * names it.
 */
export function eventParam(ev: EventJson): string {
  return `${eventDay(ev)}|${ev.account_id}|${ev.calendar_href}|${ev.uid}|${ev.dtstart}`;
}

/** The calendar page at an open event, in place of a link to it (`?uid=`). */
export function eventHref(ev: EventJson): string {
  return `?${new URLSearchParams({ event: eventParam(ev) })}`;
}

/** The day a URL's `event` parameter (eventParam()) names, or '' (a hand-written one). */
export function eventParamDay(param: string | undefined): string {
  const day = (param ?? '').slice(0, 10);
  return /^\d{4}-\d{2}-\d{2}$/.test(day) ? day : '';
}

/** The event `param` (eventParam()) names among `days`, or null. */
export function eventByParam(days: readonly DayEventsJson[] | null, param: string | undefined): EventJson | null {
  for (const day of days ?? []) for (const ev of day.events) if (eventParam(ev) === param) return ev;
  return null;
}

/** Whether `ev` is the event the URL's `event` parameter names (its dialog is open). */
export function isOpenEvent(ev: EventJson | null, param: string | undefined): boolean {
  return !!ev && !!param && eventParam(ev) === param;
}

/**
 * The save of an event whose chip on `chip.day` was dropped on `date` (POST /event, the form's fields): the event
 * moves by as many days as the chip did (an event of several days dragged by its second day's chip onto the next
 * day moves one day), its times, length in days and everything else kept.
 * An occurrence of a recurring event moves alone (`this_instance`); the series is changed in the form.
 */
export function movedEventBody(chip: MovingChip | null, date: string): Record<string, string | string[]> {
  if (!chip) return {};
  const ev = chip.event;
  const draft = editEventDraft(ev, ev.is_recurring ? 'this_instance' : 'series');
  return eventFormBody(shiftedDraft(draft, chip.day, date));
}

/** The draft moved by as many days as from `from` to `to`. */
export function shiftedDraft(draft: EventDraft, from: string, to: string): EventDraft {
  const start = shiftIso(draft.date, daysBetween(from, to));
  return { ...draft, date: start, end_date: shiftIso(start, draft.span_days) };
}

/**
 * The draft with the start time `start` (HH:MM): an empty end time, or one the form filled in itself (`auto_end`),
 * becomes half an hour later, on the next day when that is past midnight (23:45 to 00:15) of a one-day event. The
 * days the event spans stay (an end date the user picked); only the day the form added for a filled-in end past
 * midnight goes again. An end time the user gave stays as it is: one before the start is shown as an error
 * (endsBeforeStart()), never moved to another day unasked.
 */
export function withStartTime<D extends Pick<EventDraft, 'date' | 'end_date' | 'span_days' | 'start_time' | 'end_time' | 'auto_end'>>(d: D, start: string): D {
  const next = { ...d, start_time: start };
  if (!start || (next.end_time && !next.auto_end)) return next;
  // the span without the day the form added for its own end past midnight
  const added = d.auto_end && !!d.end_time && !!d.start_time && d.end_time < d.start_time && d.span_days === 1;
  const span = added ? 0 : d.span_days;
  next.end_time = halfHourAfter(start);
  next.auto_end = true;
  next.span_days = span === 0 && next.end_time < start ? 1 : span;
  next.end_date = shiftIso(next.date, next.span_days);
  return next;
}

/**
 * The draft `d` (as it was before the switch) switched to all day (`on`) or to times. An all-day event covers the
 * days the timed one was on, so an end at midnight, or a night shorter than a day (22:00 to 02:00), leaves out the
 * day it ends; switched back to times, an end time before the start time gets that day back.
 */
export function withAllDay(d: EventDraft, on: boolean): EventDraft {
  const next = { ...d, is_all_day: on };
  if (on === d.is_all_day) return next;
  const overnight = !!d.start_time && !!d.end_time && d.end_time < d.start_time;
  if (on && d.span_days > 0 && (d.end_time === '00:00' || (d.span_days === 1 && overnight))) next.span_days = d.span_days - 1;
  else if (!on && overnight) next.span_days = d.span_days + 1;
  next.end_date = shiftIso(d.date, next.span_days);
  return next;
}

/** HH:MM thirty minutes after `start` (HH:MM), wrapping at midnight. */
export function halfHourAfter(start: string): string {
  const [h, min] = start.split(':').map(Number);
  const total = (h ?? 0) * 60 + (min ?? 0) + 30;
  return String(Math.floor(total / 60) % 24).padStart(2, '0') + ':' + String(total % 60).padStart(2, '0');
}

/** The RecurrenceInfo JSON the server takes in `recurrence`, or '' for none. */
export function recurrenceJson(r: RecurrenceDraft): string {
  if (!r.freq) return '';
  const obj: RecurrenceInfo = {
    freq: r.freq, interval: r.interval || 1, by_day: [], by_month_day: [], by_month: [], by_set_pos: [], until: null, count: null,
  };
  if (r.freq === 'WEEKLY') obj.by_day = [...r.by_day];
  if (r.freq === 'MONTHLY') {
    if (r.monthly_mode === 'by_setpos') { obj.by_set_pos = [Number(r.setpos)]; obj.by_day = [r.setpos_day]; }
    else obj.by_month_day = [r.monthday ?? 1];
  }
  if (r.end_type === 'count') obj.count = r.count;
  else if (r.end_type === 'until') obj.until = r.until || null;
  return JSON.stringify(obj);
}

/** The POST /api/event form (sent with data-sn-encoding="form": arrays become repeated keys). */
export function eventFormBody(d: EventDraft): Record<string, string | string[]> {
  const [account_id = '', calendar_href = ''] = d.cal.split('\0');
  return {
    uid: d.uid, summary: d.summary, date: d.date, end_date: d.end_date || d.date, is_all_day: d.is_all_day ? 'true' : '',
    start_time: d.start_time, end_time: d.end_time, location: d.location, description: d.description,
    tz: d.tz, original_tz: d.original_tz, scope: d.scope, original_dtstart: d.original_dtstart,
    original_calendar_href: d.original_calendar_href, original_account_id: d.original_account_id,
    account_id, calendar_href, recurrence: recurrenceJson(d.rec),
    alarm_direction: d.alarms.map((a) => a.direction),
    alarm_value: d.alarms.map((a) => String(a.value ?? '')),
    alarm_unit: d.alarms.map((a) => a.unit),
    alarm_datetime: d.alarms.map((a) => a.datetime),
    attendee_cn: d.attendees.map((a) => a.cn),
    attendee_email: d.attendees.map((a) => a.email),
    attendee_partstat: d.attendees.map((a) => a.partstat),
  };
}

/** The repeat interval's unit ("weeks") for a frequency. */
export function intervalUnit(freq: string): string {
  const units: Record<string, () => string> = {
    DAILY: m.event_repeatUnitDaily, WEEKLY: m.event_repeatUnitWeekly, MONTHLY: m.event_repeatUnitMonthly, YEARLY: m.event_repeatUnitYearly,
  };
  return units[freq]?.() ?? '';
}

/** The calendars that take events grouped by account for the form's <optgroup>s, in the order calendars come. */
export function calendarGroups(calendars: readonly CalendarJson[], accounts: readonly CalDavAccountJson[]): Array<{ account_id: string; label: string; calendars: CalendarJson[] }> {
  const groups: Array<{ account_id: string; label: string; calendars: CalendarJson[] }> = [];
  for (const cal of eventCalendars(calendars)) {
    let g = groups.find((x) => x.account_id === cal.account_id);
    if (!g) {
      g = { account_id: cal.account_id, label: accounts.find((a) => a.account_id === cal.account_id)?.display_name || cal.account_id, calendars: [] };
      groups.push(g);
    }
    g.calendars.push(cal);
  }
  return groups;
}

// ── Summary suggestions: "10 Lunch" offers 10:00 and 22:00, "tom Lunch" offers tomorrow ──────────

export interface SummarySuggestion {
  label: string;
  /** the typed prefix the suggestion replaces */
  prefixLen: number;
  /** a time suggestion: hours and minutes */
  h?: number;
  m?: number;
  /** a day suggestion: YYYY-MM-DD */
  date?: string;
}

function timeSuggestions(input: string): SummarySuggestion[] {
  const match = input.match(/^(\d{1,2})(?::(\d{0,2}))?(?:[ \t]*(am|pm))?(?=[ \t]|$)/i);
  if (!match) return [];
  const prefixLen = match[0].length;
  const h = parseInt(match[1]!, 10);
  const minStr = match[2] ?? '';
  const min = minStr ? parseInt(minStr.padEnd(2, '0'), 10) : 0;
  const ampm = (match[3] ?? '').toLowerCase();
  if (isNaN(h) || h > 23 || isNaN(min) || min > 59) return [];
  const make = (hour: number, minute: number): SummarySuggestion => ({
    h: hour, m: minute, prefixLen,
    label: dateFormat(undefined, { hour: '2-digit', minute: '2-digit' }).format(new Date(2024, 0, 1, hour, minute)),
  });
  if (ampm === 'am') return h <= 12 ? [make(h === 12 ? 0 : h, min)] : [];
  if (ampm === 'pm') return h <= 12 ? [make(h === 12 ? 12 : h + 12, min)] : [];
  if (h > 12 || h === 0 || h === 12) return [make(h, min)];
  return [make(h, min), make(h + 12, min)];
}

function daySuggestions(input: string, locale: string, today: Date): SummarySuggestion[] {
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });
  // Jan 7 2024 is a Sunday (dayIndex 0) … Jan 13 a Saturday (6); -1 today, -2 tomorrow.
  const names: Array<{ name: string; dayIndex: number }> = [
    { name: rtf.format(0, 'day').toLowerCase(), dayIndex: -1 },
    { name: rtf.format(1, 'day').toLowerCase(), dayIndex: -2 },
  ];
  for (let i = 0; i < 7; i++) {
    const date = new Date(2024, 0, 7 + i);
    const long = dateFormat(locale, { weekday: 'long' }).format(date).toLowerCase();
    const short = dateFormat(locale, { weekday: 'short' }).format(date).toLowerCase().replace(/\.$/, '');
    names.push({ name: long, dayIndex: i });
    if (short !== long) names.push({ name: short, dayIndex: i });
  }
  const lower = input.toLowerCase();
  const space = lower.search(/[ \t]/);
  const wordLen = space < 0 ? lower.length : space;
  const typed = lower.slice(0, wordLen);
  if (!typed || (space >= 0 && lower.slice(space + 1).trimStart().length > 0)) return [];

  const seen = new Set<number>();
  const out: SummarySuggestion[] = [];
  for (const { name, dayIndex } of names) {
    if (!name.startsWith(typed)) continue;
    if (dayIndex >= 0) {
      if (seen.has(dayIndex)) continue;
      seen.add(dayIndex);
    }
    let ahead = 0;
    if (dayIndex === -2) ahead = 1;
    else if (dayIndex >= 0) ahead = (dayIndex - today.getDay() + 7) % 7 || 7;
    const target = new Date(today.getFullYear(), today.getMonth(), today.getDate() + ahead);
    out.push({
      date: localDateIso(target), prefixLen: wordLen,
      label: dateFormat(undefined, { weekday: 'long', month: 'short', day: 'numeric' }).format(target),
    });
  }
  return out;
}

/** Time suggestions for a leading time, else day suggestions for a leading day word. */
export function summarySuggestions(summary: string, locale: string, now: Date): SummarySuggestion[] {
  const times = timeSuggestions(summary);
  return times.length ? times : daySuggestions(summary, locale, now);
}

/** The draft with the suggestion applied: the prefix leaves the summary and sets the time or the day. */
export function applySummarySuggestion(d: EventDraft, s: SummarySuggestion): EventDraft {
  const next = { ...d, summary: d.summary.slice(s.prefixLen).trimStart() };
  if (s.date) { next.date = s.date; next.end_date = shiftIso(s.date, d.span_days); }
  if (s.h != null) {
    const pad = (n: number) => String(n).padStart(2, '0');
    next.is_all_day = false;
    next.end_time = '';
    return withStartTime(next, pad(s.h) + ':' + pad(s.m ?? 0));
  }
  return next;
}

// ── Attendee suggestions from the contacts ──────────────────────────────────

export function attendeeSuggestions(contacts: readonly ContactJson[], query: string): Array<{ cn: string; email: string }> {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  const out: Array<{ cn: string; email: string }> = [];
  for (const c of contacts) {
    const emailHit = c.emails.find((e) => e.value.toLowerCase().includes(q));
    if (!emailHit && !c.fn_name.toLowerCase().includes(q)) continue;
    const email = emailHit?.value ?? c.emails[0]?.value ?? '';
    if (email) out.push({ cn: c.fn_name, email });
    if (out.length === 8) break;
  }
  return out;
}

// ── Search page ─────────────────────────────────────────────────────────────

/** The calendar menu's label: the count while some calendars are chosen and others not (none chosen: every one). */
export function calendarsLabel(chosen: number, all: number): string {
  return !all || !chosen || chosen === all ? m.search_calendars() : `${m.search_calendars()} (${chosen}/${all})`;
}
