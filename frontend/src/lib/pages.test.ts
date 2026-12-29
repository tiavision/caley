import '../test-messages.ts';
// The small helpers the pages' handlers apply (`x = fn(…)`): calendar, search, contacts, create-calendar dialog.
import { describe, expect, test } from 'vitest';
import type { DayEventsJson } from '../types/calendar.ts';
import { farStep, hasDay, hasGrid, inWeek, monthCells, monthEnd, monthRange, nearMonths, shownDays, stepTo, swipeStep, weekDates } from './calendar.ts';
import {
  applySummarySuggestion, calendarGroups, calendarKey, calendarsLabel, daysBetween, editEventDraft, endsBeforeStart, eventByKey, eventDay, eventFormBody, eventKey,
  chipByKey, chipKey, movedEventBody, newCalendarBody, newCalendarDraft, newEventDraft, sameEvent, shiftIso, withAllDay, withStartTime,
} from './events.ts';
import { weekPositions } from './calendar.ts';
import { eventTimeLabel, formatEventTimes } from './format.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import type { EventJson } from '../types/calendar.ts';
import { addressbooksLabel, sameContact } from './contacts.ts';
import { elementIn } from './dom.ts';

// dispatched, so the event has a target (shortcuts ignore keys typed into fields)
const press = (init: KeyboardEventInit) => { const e = new KeyboardEvent('keydown', init); document.body.dispatchEvent(e); return e; };
const keydown = (key: string, shiftKey = key !== key.toLowerCase()) => press({ key, shiftKey });
const touch = (x: number, y: number) => ({ changedTouches: [{ clientX: x, clientY: y }] }) as unknown as TouchEvent;

describe('calendar', () => {
  // The backend's grid (list_calendar in backend/src/calendar/mod.rs): from the Monday on or before the 1st, whole
  // weeks through the week of the last day. The page builds it itself, so both must agree.
  test('shownDays: the near months first, else the range\'s own response; days in neither left out', () => {
    const day = (iso: string, tag = '') => ({ date_iso: iso, day_name: tag, events: [] }) as unknown as DayEventsJson;
    const range = (start: string, end: string, tag = '') => { const out = []; for (let d = new Date(`${start}T12:00`); d <= new Date(`${end}T12:00`); d.setDate(d.getDate() + 1)) out.push(day(d.toISOString().slice(0, 10), tag)); return out; };
    const near = [...range('2026-11-01', '2026-11-30', 'near'), ...range('2026-12-01', '2026-12-31', 'near')];
    const own = range('2026-10-26', '2026-12-06', 'own');
    const shown = shownDays(near, own, '2026-10-26', '2026-12-06');
    expect(shown.map((d) => d.date_iso)).toEqual(range('2026-10-26', '2026-12-06').map((d) => d.date_iso));
    expect(shown[0]!.day_name).toBe('own'); // October: not near
    expect(shown[6]!.day_name).toBe('near');
    expect(shownDays(near, null, '2026-10-30', '2026-11-02').map((d) => d.date_iso)).toEqual(['2026-11-01', '2026-11-02']);
    expect(hasGrid(near, '2026-11')).toBe(false); // the grid's first row is October's
    expect(hasGrid([...range('2026-10-01', '2026-10-31'), ...near], '2026-11')).toBe(true);
  });

  test('nearMonths, monthEnd, stepTo', () => {
    expect(nearMonths('2026-01', 'month').map((n) => n.ym)).toEqual(['2025-11', '2025-12', '2026-01', '2026-02', '2026-03']);
    expect(nearMonths('2026-12', 'week').map((n) => n.ym)).toEqual(['2026-11', '2026-12', '2027-01']);
    expect(monthEnd('2024-02')).toBe('2024-02-29');
    expect(monthEnd('2026-12')).toBe('2026-12-31');
    expect([stepTo('2026-11', '2026-12'), stepTo('2026-11', '2025-12'), stepTo('2026-11-02', '2026-11-02')]).toEqual([1, -1, 0]);
  });

  test('monthCells: whole weeks around the month, as /api/calendar builds them', () => {
    expect(monthRange('2026-11')).toEqual({ start: '2026-10-26', end: '2026-12-06' }); // starts on a Sunday: 6 rows
    expect(monthRange('2026-06')).toEqual({ start: '2026-06-01', end: '2026-07-05' }); // starts on a Monday
    expect(monthCells('2027-02')).toHaveLength(28); // Monday the 1st, 28 days: exactly 4 rows
    expect(monthRange('2027-02')).toEqual({ start: '2027-02-01', end: '2027-02-28' });
    expect(monthRange('2024-02')).toEqual({ start: '2024-01-29', end: '2024-03-03' }); // leap year
    expect(monthRange('2026-12')).toEqual({ start: '2026-11-30', end: '2027-01-03' }); // across the year
    const nov = monthCells('2026-11');
    expect(nov.filter((c) => c.is_current_month).map((c) => c.day_number)).toEqual(Array.from({ length: 30 }, (_, i) => i + 1));
    expect(nov[0]).toEqual({ date_str: '2026-10-26', day_number: 26, is_current_month: false });
    for (let y = 1990; y <= 2040; y++) {
      for (let mo = 1; mo <= 12; mo++) {
        const ym = `${y}-${String(mo).padStart(2, '0')}`;
        const cells = monthCells(ym);
        const first = new Date(y, mo - 1, 1), days = new Date(y, mo, 0).getDate();
        const offset = (first.getDay() + 6) % 7;
        expect(cells.length).toBe(Math.ceil((offset + days) / 7) * 7);
        expect(new Date(`${cells[0]!.date_str}T12:00`).getDay()).toBe(1); // a Monday
        expect(cells.filter((c) => c.is_current_month)).toHaveLength(days);
        expect(cells[offset]!.date_str).toBe(`${ym}-01`);
      }
    }
  });

  test('weekDates and hasDay', () => {
    expect(weekDates('2026-10-26')).toEqual(['2026-10-26', '2026-10-27', '2026-10-28', '2026-10-29', '2026-10-30', '2026-10-31', '2026-11-01']);
    const days = [{ date_iso: '2026-11-09', day_name: '', is_today: false, events: [] }];
    expect([hasDay(days, '2026-11-09'), hasDay(days, '2026-11-10'), hasDay(null, '2026-11-09')]).toEqual([true, false, false]);
  });

  test('farStep: Shift+N/P move four weeks or three months; plain keys and others do not', () => {
    expect([farStep(keydown('N'), 'week'), farStep(keydown('P'), 'week')]).toEqual([28, -28]);
    expect([farStep(keydown('N'), 'month'), farStep(keydown('P'), 'month')]).toEqual([3, -3]);
    expect(farStep(keydown('n'), 'week')).toBe(0);
    expect(farStep(keydown('N', false), 'week')).toBe(0);          // Caps Lock: plain n (the button's shortcut)
    expect(farStep(press({ key: 'N', shiftKey: true, ctrlKey: true }), 'week')).toBe(0);
  });
  test('inWeek: Monday to Sunday', () => {
    expect(['2026-11-08', '2026-11-09', '2026-11-15', '2026-11-16'].map((d) => inWeek(d, '2026-11-09'))).toEqual([false, true, true, false]);
  });
  test('swipeStep: a week (in days) or a month per swipe, nothing for short or vertical moves', () => {
    expect(swipeStep(200, 100, touch(100, 110), 'week')).toBe(7);
    expect(swipeStep(100, 100, touch(200, 110), 'week')).toBe(-7);
    expect(swipeStep(200, 100, touch(100, 110), 'month')).toBe(1);
    expect(swipeStep(100, 100, touch(130, 100), 'week')).toBe(0);
    expect(swipeStep(100, 100, touch(170, 300), 'month')).toBe(0);
  });
});

describe('events and search', () => {
  const ev = { account_id: 'a', calendar_href: '/c/', uid: 'u' };
  test('sameEvent compares account, calendar and uid', () => {
    expect(sameEvent({ ...ev, dtstart: 'x' } as never, ev)).toBe(true);
    expect(sameEvent({ ...ev, uid: 'v' }, ev)).toBe(false);
    expect(sameEvent(null, ev)).toBe(false);
  });
  test('calendarsLabel shows the count only while some calendars are left out', () => {
    expect(calendarsLabel(3, 3)).toBe('Calendars');
    expect(calendarsLabel(0, 0)).toBe('Calendars');
    expect(calendarsLabel(1, 3)).toBe('Calendars (1/3)');
    expect(calendarsLabel(0, 3)).toBe('Calendars');   // none checked: every calendar
  });
  test('the create-calendar draft starts in the first account; its body sends a color only when chosen', () => {
    expect(newCalendarDraft([{ account_id: 'x' }, { account_id: 'y' }])).toEqual({ name: '', account_id: 'x', color: '#4a90d9', useColor: false });
    expect(newCalendarDraft([]).account_id).toBe('');
    expect(newCalendarBody({ name: ' Work ', account_id: 'x', color: '#ff0000', useColor: false })).toEqual({ name: 'Work', account_id: 'x', color: null });
    expect(newCalendarBody({ name: 'Work', account_id: 'x', color: '#ff0000', useColor: true }).color).toBe('#ff0000');
  });
});

describe('an event moved to another day', () => {
  const ev = (extra: Partial<EventJson> = {}): EventJson => ({
    account_id: 'acc', uid: 'u1', time_range: '', summary: 'Groceries', color: '', dtstart: '2026-11-29', dtend: '', is_all_day: true,
    tz: '', location: 'Market', description: '', is_recurring: false, recurrence: null, calendar_href: '/cal/', master_dtstart: '',
    recurrence_id: '', recurrence_tz: '', alarms: [], attendees: [], start_date: '2026-11-29', end_date: '2026-11-29', ...extra,
  });
  test('found by its key in the days shown; its day', () => {
    const days = [{ date_iso: '2026-11-29', day_name: '', is_today: false, events: [ev()] }] as DayEventsJson[];
    expect(eventByKey(days, eventKey(ev()))?.summary).toBe('Groceries');
    expect(eventByKey(days, 'nope')).toBeNull();
    expect(eventDay(ev())).toBe('2026-11-29');
  });
  test('the save keeps everything but the date; an occurrence moves alone, named by its original start even once moved', () => {
    const plain = movedEventBody({ event: ev(), day: '2026-11-29' }, '2026-11-24');
    expect([plain.date, plain.summary, plain.location, plain.scope, plain.uid]).toEqual(['2026-11-24', 'Groceries', 'Market', 'series', 'u1']);
    // an occurrence an override already moved from the 29th to the 23rd
    const moved = ev({ is_recurring: true, dtstart: '2026-11-23', master_dtstart: '2026-11-01', recurrence_id: '2026-11-29', recurrence_tz: '' });
    const body = movedEventBody({ event: moved, day: '2026-11-23' }, '2026-11-24');
    expect([body.date, body.scope, body.original_dtstart, body.original_tz]).toEqual(['2026-11-24', 'this_instance', '2026-11-29', '']);
    expect(movedEventBody(null, '2026-11-24')).toEqual({});
  });
  test('an event of several days keeps its length, and moves by as many days as the chip dragged', () => {
    const away = ev({ dtstart: '2026-11-28', dtend: '2026-12-01', start_date: '2026-11-28', end_date: '2026-11-30' });
    const body = movedEventBody({ event: away, day: '2026-11-28' }, '2026-12-05');
    expect([body.date, body.end_date]).toEqual(['2026-12-05', '2026-12-07']);
    // its last day's chip one day on: the event one day on
    const last = movedEventBody({ event: away, day: '2026-11-30' }, '2026-12-01');
    expect([last.date, last.end_date]).toEqual(['2026-11-29', '2026-12-01']);
  });
  test('a chip is found by its key with its day', () => {
    const e = ev();
    const days = [{ date_iso: '2026-11-29', day_name: '', is_today: false, events: [e] }] as DayEventsJson[];
    expect(chipByKey(days, chipKey('2026-11-29', e))).toEqual({ event: e, day: '2026-11-29' });
    expect(chipByKey(days, chipKey('2026-11-30', e))).toBeNull();
  });
});

describe('events of several days', () => {
  const ev = (extra: Partial<EventJson> = {}): EventJson => ({
    account_id: 'acc', uid: 'u1', time_range: '', summary: 'Offsite', color: '', dtstart: '2026-11-28', dtend: '2026-12-01', is_all_day: true,
    tz: '', location: '', description: '', is_recurring: false, recurrence: null, calendar_href: '/cal/', master_dtstart: '',
    recurrence_id: '', recurrence_tz: '', alarms: [], attendees: [], start_date: '2026-11-28', end_date: '2026-11-30', ...extra,
  });
  // floating times: parsed as the browser's wall clock, whatever zone the tests run in
  const timed = ev({ is_all_day: false, dtstart: '2026-11-28T14:00:00', dtend: '2026-11-30T12:00:00' });

  test('calendar days: shifted and counted across months and DST', () => {
    expect(shiftIso('2026-11-30', 2)).toBe('2026-12-02');
    expect(shiftIso('2026-03-28', 2)).toBe('2026-03-30');
    expect(daysBetween('2026-11-28', '2026-12-01')).toBe(3);
    expect(daysBetween('2026-10-24', '2026-10-26')).toBe(2);
    expect(daysBetween('', '2026-10-26')).toBe(0);
  });

  test('a new draft is one day; the form sends its end date', () => {
    const draft = newEventDraft([], '2026-11-12', '');
    expect([draft.date, draft.end_date, draft.span_days]).toEqual(['2026-11-12', '2026-11-12', 0]);
    expect(eventFormBody({ ...draft, end_date: '2026-11-14' }).end_date).toBe('2026-11-14');
    expect(eventFormBody({ ...draft, end_date: '' }).end_date).toBe('2026-11-12');
  });

  test('a task list is no calendar for events: not offered, not the default', () => {
    const cal = (href: string, has_events: boolean, is_active = true) =>
      ({ account_id: 'a', href, name: href, color: null, is_active, has_events, has_tasks: true });
    const calendars = [cal('/tasks/', false), cal('/off/', true, false), cal('/work/', true)];
    expect(newEventDraft(calendars, '2026-11-12', calendarKey(cal('/tasks/', false))).cal).toBe(calendarKey(cal('/work/', true)));
    expect(newEventDraft([cal('/tasks/', false)], '2026-11-12', '').cal).toBe('');
    const groups = calendarGroups(calendars, []);
    expect(groups.flatMap((g) => g.calendars.map((c) => c.href))).toEqual(['/off/', '/work/']);
  });

  test('editing reads the last day: an all-day DTEND is the day after it, a timed event ends on its end\'s day', () => {
    const allDay = editEventDraft(ev(), 'series');
    expect([allDay.date, allDay.end_date, allDay.span_days]).toEqual(['2026-11-28', '2026-11-30', 2]);
    const oneDay = editEventDraft(ev({ dtend: '2026-11-29', end_date: '2026-11-28' }), 'series');
    expect([oneDay.end_date, oneDay.span_days]).toEqual(['2026-11-28', 0]);
    const t = editEventDraft(timed, 'series');
    expect([t.date, t.end_date, t.start_time, t.end_time, t.span_days]).toEqual(['2026-11-28', '2026-11-30', '14:00', '12:00', 2]);
  });

  test('a day picked from the summary moves the end along', () => {
    const draft = { ...newEventDraft([], '2026-11-12', ''), summary: 'fri Trip', end_date: '2026-11-14', span_days: 2 };
    const next = applySummarySuggestion(draft, { label: '', prefixLen: 3, date: '2026-11-13' });
    expect([next.summary, next.date, next.end_date]).toEqual(['Trip', '2026-11-13', '2026-11-15']);
  });

  test('a late start time ends the next day, not before the start', () => {
    const draft = { ...newEventDraft([], '2026-11-12', ''), is_all_day: false };
    const late = withStartTime(draft, '23:45');
    expect([late.start_time, late.end_time, late.end_date, late.span_days, endsBeforeStart(late)]).toEqual(['23:45', '00:15', '2026-11-13', 1, false]);
    const kept = withStartTime({ ...draft, end_time: '11:00' }, '10:00');
    expect([kept.end_time, kept.end_date]).toEqual(['11:00', '2026-11-12']);
    // an end the user gave is not moved to the next day: a start after it is an error
    // the end the form filled in follows a corrected start, back to the start's day
    const corrected = withStartTime(late, '10:00');
    expect([corrected.end_time, corrected.end_date, corrected.span_days]).toEqual(['10:30', '2026-11-12', 0]);
    const later = withStartTime({ ...draft, start_time: '10:00', end_time: '11:00' }, '14:00');
    expect([later.end_time, later.end_date, endsBeforeStart(later)]).toEqual(['11:00', '2026-11-12', true]);
    // an end date the user picked stays when the start time fills in the end time, also when it is changed again
    const span = withStartTime({ ...draft, end_date: '2026-11-14', span_days: 2 }, '09:00');
    expect([span.end_time, span.end_date, span.span_days]).toEqual(['09:30', '2026-11-14', 2]);
    expect(withStartTime(span, '23:45').end_date).toBe('2026-11-14');
    const night = applySummarySuggestion({ ...draft, summary: '23:30 Train' }, { label: '', prefixLen: 5, h: 23, m: 30 });
    expect([night.summary, night.end_time, night.end_date]).toEqual(['Train', '00:00', '2026-11-13']);
  });

  test('switched to all day, an event keeps the days it was on: an end at midnight or a short night leaves out the next day', () => {
    const timed = { ...newEventDraft([], '2026-11-12', ''), is_all_day: false, start_time: '20:00', end_time: '00:00', end_date: '2026-11-13', span_days: 1 };
    expect(withAllDay(timed, true).end_date).toBe('2026-11-12');
    expect(withAllDay({ ...timed, end_time: '02:00' }, true).end_date).toBe('2026-11-12');
    const twoDays = { ...timed, start_time: '09:00', end_time: '17:00' };
    expect(withAllDay(twoDays, true).end_date).toBe('2026-11-13');
    // and back: the day comes back
    expect(withAllDay(withAllDay(timed, true), false).end_date).toBe('2026-11-13');
    expect(withAllDay(withAllDay({ ...timed, end_time: '02:00' }, true), false).end_date).toBe('2026-11-13');
    expect(withAllDay(withAllDay(twoDays, true), false).end_date).toBe('2026-11-13');
  });

  test('the end may not come before the start', () => {
    const base = { date: '2026-11-12', end_date: '2026-11-12', is_all_day: false, start_time: '10:00', end_time: '09:00' };
    expect(endsBeforeStart(base)).toBe(true);
    expect(endsBeforeStart({ ...base, end_date: '2026-11-13' })).toBe(false);   // until 9 the next morning
    expect(endsBeforeStart({ ...base, end_time: '11:00' })).toBe(false);
    expect(endsBeforeStart({ ...base, is_all_day: true, end_date: '2026-11-11' })).toBe(true);
    expect(endsBeforeStart({ ...base, is_all_day: true })).toBe(false);
  });

  test('chips: "Day n of N" for an all-day event, from and until for a timed one; one day as before', () => {
    expect(eventTimeLabel(ev(), '2026-11-29')).toBe(m.event_dayOf({ n: '2', total: '3' }));
    expect(eventTimeLabel(ev())).toBe(m.event_allDay());
    expect(eventTimeLabel(ev({ end_date: '2026-11-28' }), '2026-11-28')).toBe(m.event_allDay());
    const time = (h: number) => new Intl.DateTimeFormat(navigator.language || 'en', { hour: '2-digit', minute: '2-digit' }).format(new Date(2026, 10, 1, h));
    expect(eventTimeLabel(timed, '2026-11-28')).toBe(m.event_fromTime({ time: time(14) }));
    expect(eventTimeLabel(timed, '2026-11-29')).toBe(m.event_dayOf({ n: '2', total: '3' }));
    expect(eventTimeLabel(timed, '2026-11-30')).toBe(m.event_untilTime({ time: time(12) }));
    // an end at midnight: its last day (the day before) says until when
    const toMidnight = ev({ is_all_day: false, dtstart: '2026-11-28T14:00:00', dtend: '2026-11-30T00:00:00', end_date: '2026-11-29' });
    expect(eventTimeLabel(toMidnight, '2026-11-29')).toBe(m.event_untilTime({ time: time(0) }));
  });

  test('the detail shows an all-day event\'s days as a range', () => {
    expect(formatEventTimes(ev()).localText).toContain('30');
    expect(formatEventTimes(ev({ dtend: '2026-11-29' })).localText).not.toContain('–');
  });

  test('the week grid has a position for each of its chips, by day', () => {
    const e = ev();
    const days = ['2026-11-28', '2026-11-29'].map((iso) => ({ date_iso: iso, day_name: '', is_today: false, events: [e] }));
    expect(weekPositions(days as DayEventsJson[])).toEqual({ [chipKey('2026-11-28', e)]: '0:0', [chipKey('2026-11-29', e)]: '1:0' });
  });
});

describe('contacts', () => {
  test('addressbooksLabel and sameContact', () => {
    expect(addressbooksLabel(2, 2)).toBe('Address books');
    expect(addressbooksLabel(1, 2)).toBe('Address books (1/2)');
    const id = { account_id: 'a', uid: '1', addressbook_href: '/ab/' };
    expect(sameContact(id, { ...id })).toBe(true);
    expect(sameContact(id, { ...id, uid: '2' })).toBe(false);
    expect(sameContact(null, id)).toBe(false);
  });
});

test('elementIn finds a descendant as an HTMLElement', () => {
  document.body.innerHTML = '<div class="pane"><button data-pos="0:1"></button></div>';
  expect(elementIn(document.body, "[data-pos='0:1']")?.tagName).toBe('BUTTON');
  expect(elementIn(document.body, '.missing')).toBeNull();
});

test('Delete asks about the event as stored, not the recurrence as edited in the form', () => {
  const ev = {
    account_id: 'acc', uid: 'g1', time_range: '', summary: 'Gym', color: '', dtstart: '2026-11-11T06:30:00', dtend: '2026-11-11T07:30:00',
    is_all_day: false, tz: '', location: '', description: '', is_recurring: true, calendar_href: '/cal/', master_dtstart: '2026-11-09T06:30:00',
    recurrence: { freq: 'DAILY', interval: 1, until: null, count: null, by_day: [], by_month_day: [], by_month: [], by_set_pos: [] },
    recurrence_id: '2026-11-11T06:30:00', recurrence_tz: '', alarms: [], attendees: [], start_date: '2026-11-11', end_date: '2026-11-11',
  } as unknown as EventJson;
  const series = editEventDraft(ev, 'series');
  expect(series.repeats).toBe(true);
  // the repeat cleared in the form: still the series that Delete removes
  expect({ ...series, rec: { ...series.rec, freq: '' } }.repeats).toBe(true);
  expect(editEventDraft({ ...ev, is_recurring: false, recurrence: null }, 'series').repeats).toBe(false);
  expect(newEventDraft([], '2026-11-12', '').repeats).toBe(false);
});
