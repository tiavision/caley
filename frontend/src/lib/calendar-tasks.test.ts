import { expect, test } from 'vitest';
import { movedTaskBody, type TaskJson } from './calendar-tasks.ts';

const task = (due: TaskJson['due'], dtstart: TaskJson['dtstart']): TaskJson => ({
  key: 'acc|/l/t.ics', account_id: 'acc', calendar_href: '/l/', href: '/l/t.ics', summary: 'T', status: 'needs-action',
  due, dtstart, color: '', list_name: 'L', days_late: 0,
});

test('a dragged task gets the new DUE alone, its time and zone kept', () => {
  const t = task({ date: '2026-12-10', time: '18:00', tz: 'Europe/Berlin' }, { date: '2026-11-30', time: '09:00', tz: 'Europe/Berlin' });
  expect(movedTaskBody({ task: t, day: '2026-12-10' }, '2026-12-04')).toEqual({
    account_id: 'acc', href: '/l/t.ics', due: { date: '2026-12-04', time: '18:00', tz: 'Europe/Berlin' },
  });
  expect(movedTaskBody({ task: task(null, { date: '2026-11-30', time: null, tz: null }), day: '2026-11-30' }, '2026-12-01')).toEqual({
    account_id: 'acc', href: '/l/t.ics', dtstart: { date: '2026-12-01', time: null, tz: null },
  });
});

test('a DTSTART that would come after the new DUE moves along by as many days', () => {
  const t = task({ date: '2026-12-10', time: '18:00', tz: 'Europe/Berlin' }, { date: '2026-11-30', time: '09:00', tz: 'Europe/Berlin' });
  expect(movedTaskBody({ task: t, day: '2026-12-10' }, '2026-11-28')).toEqual({
    account_id: 'acc', href: '/l/t.ics',
    due: { date: '2026-11-28', time: '18:00', tz: 'Europe/Berlin' },
    dtstart: { date: '2026-11-18', time: '09:00', tz: 'Europe/Berlin' },
  });
  // across the end of daylight saving time: whole days
  const d = task({ date: '2026-11-02', time: null, tz: null }, { date: '2026-10-30', time: null, tz: null });
  expect(movedTaskBody({ task: d, day: '2026-11-02' }, '2026-10-20').dtstart).toEqual({ date: '2026-10-17', time: null, tz: null });
});
