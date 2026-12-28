import { expect, test } from 'vitest';
import '../test-messages.ts';
import {
  byOrder, editTaskDraft, listCounts, newTaskDraft, parentChoices, priorityMark, repeatChoice, reminderHint, smartOf, realListOf, taskBody,
  taskView, treeOf, withView, writableLists, type Task,
} from './tasks.ts';
import { eventCalendars } from './events.ts';
import type { CalendarJson } from '../types/calendar.ts';

const lists: CalendarJson[] = [
  { account_id: 'acc', href: '/work/', name: 'Work', color: null, is_active: true, has_events: false, has_tasks: true, read_only: false, server_read_only: false },
  { account_id: 'acc', href: '/home/', name: 'Home', color: null, is_active: true, has_events: true, has_tasks: true, read_only: false, server_read_only: false },
];

function task(uid: string, extra: Partial<Task> = {}): Task {
  return {
    key: `acc|/work/${uid}.ics`, uid, account_id: 'acc', calendar_href: '/work/', href: `/work/${uid}.ics`, summary: uid,
    description: '', location: '', status: 'needs-action', priority: 0, percent: 0, due: null, dtstart: null, completed: null,
    parent_uid: null, sort_order: null, categories: [], rrule: null, repeats: null, has_alarm: false, hide_subtasks: false,
    color: '', list_name: 'Work', read_only: false, days_late: 0, url: null, mail_mid: null, ...extra,
  };
}

test('the URL names a smart list or a task list; none is Today', () => {
  expect(smartOf(undefined)).toBe('today');
  expect(smartOf('important')).toBe('important');
  expect(smartOf('acc|/work/')).toBeNull();
  expect(realListOf('acc|/work/')).toBe('acc|/work/');
  expect(realListOf('')).toBeNull();
});

test('the view: the URL, else the one remembered for the list, else the list', () => {
  const views = withView({}, 'acc|/work/', 'board');
  expect(taskView(null, views, 'acc|/work/')).toBe('board');
  expect(taskView('list', views, 'acc|/work/')).toBe('list');
  expect(taskView(null, views, 'today')).toBe('list');
});

test('priority marks and the manual order (none last)', () => {
  expect([0, 1, 4, 5, 6, 9].map(priorityMark)).toEqual(['', '!!!', '!!!', '!!', '!', '!']);
  const [a, b, c] = [task('a', { sort_order: 5 }), task('b'), task('c', { sort_order: 1 })];
  expect(byOrder([a, b, c]).map((t) => t.uid)).toEqual(['c', 'a', 'b']);
});

test('subtasks follow their parent unless it is collapsed; a parent loop ends', () => {
  const p = task('p'), k = task('k', { parent_uid: 'p' }), g = task('g', { parent_uid: 'k' });
  expect(treeOf([p, k, g], p).map((t) => t.uid)).toEqual(['p', 'k', 'g']);
  expect(treeOf([{ ...p, hide_subtasks: true }, k, g], { ...p, hide_subtasks: true }).map((t) => t.uid)).toEqual(['p']);
  const x = task('x', { parent_uid: 'y' }), y = task('y', { parent_uid: 'x' });
  expect(treeOf([x, y], x).map((t) => t.uid)).toEqual(['x', 'y']);
  // a task cannot become a subtask of itself or of its own subtasks
  expect(parentChoices([p, k, g, task('o')], { uid: 'k', parent: 'p' }).map((t) => t.uid)).toEqual(['p', 'o']);
});

test('counts: open tasks per list and the smart lists', () => {
  const counts = listCounts([
    task('a', { due: { date: '2026-12-01', time: null, tz: null }, priority: 1 }),
    task('b', { dtstart: { date: '2026-12-09', time: null, tz: null } }),
    task('c', { status: 'completed' }),
    task('d', { mail_mid: 'x@y' }),
  ], '2026-12-01');
  expect(counts).toEqual({ today: 1, scheduled: 2, important: 1, mail: 1, 'acc|/work/': 3 });
});

test('a new task: the list shown, else the first; due today in Today', () => {
  const d = newTaskDraft('today', lists, '2026-12-01');
  expect([d.list, d.dueDate]).toEqual(['acc|/work/', '2026-12-01']);
  d.summary = ' Call ';
  expect(taskBody(d, lists, 'Europe/Berlin')).toEqual({ account_id: 'acc', calendar_href: '/work/', summary: 'Call', due: { date: '2026-12-01', time: null, tz: null } });
  expect(newTaskDraft('acc|/home/', lists, '2026-12-01').list).toBe('acc|/home/');
});

test('an edit sends only what changed: an unchanged time is never sent back', () => {
  const t = task('r', { due: { date: '2026-12-01', time: '17:00', tz: 'Europe/Berlin' }, rrule: 'FREQ=WEEKLY;BYDAY=MO', categories: ['a', 'b'], percent: 60 });
  const d = editTaskDraft(t);
  expect(d.repeat).toBe('custom');
  expect(taskBody(d, lists, 'UTC')).toEqual({ account_id: 'acc', href: '/work/r.ics' });
  d.dueTime = '18:00';
  d.tags = 'b, a, c';
  d.repeat = 'none';
  (d as { percent: unknown }).percent = '60';   // a range input's value
  expect(taskBody(d, lists, 'UTC')).toEqual({
    account_id: 'acc', href: '/work/r.ics', due: { date: '2026-12-01', time: '18:00', tz: 'Europe/Berlin' }, categories: ['b', 'a', 'c'], rrule: null,
  });
  d.list = 'acc|/home/';
  d.dueDate = '';
  expect(taskBody(d, lists, 'UTC')).toMatchObject({ calendar_href: '/home/', due: null });
});

test('a changed time keeps the zone it had: a floating time stays floating; a time added gets the viewer\'s', () => {
  const t = task('f', { due: { date: '2026-12-01', time: '17:00', tz: null }, dtstart: { date: '2026-11-30', time: null, tz: null } });
  const d = editTaskDraft(t);
  d.dueDate = '2026-12-03';
  d.startTime = '09:00';
  expect(taskBody(d, lists, 'Europe/Berlin')).toEqual({
    account_id: 'acc', href: '/work/f.ics',
    due: { date: '2026-12-03', time: '17:00', tz: null },
    dtstart: { date: '2026-11-30', time: '09:00', tz: 'Europe/Berlin' },
  });
});

test('the repeat select: plain FREQs, else custom', () => {
  expect([null, 'FREQ=DAILY', 'freq=yearly', 'FREQ=WEEKLY;INTERVAL=2'].map(repeatChoice)).toEqual(['none', 'daily', 'yearly', 'custom']);
});

test('a task made from a mail: the draft has the mail\'s subject, header and link; a new task posts the link, an edit does not', async () => {
  const { mailMid, mailLink, mailTaskDraft, tasksOfMail, locatedHref, makeTaskBlocked } = await import('./mail-tasks.ts');
  expect(mailMid({ message_id: '<a+b@c.example>' })).toBe('a+b@c.example');
  expect(mailMid({ message_id: null })).toBe('');
  expect(mailLink('https://caley.example/', 'a+b@c.example')).toBe('https://caley.example/mail/?mid=a%2Bb%40c.example');
  expect(makeTaskBlocked({ message_id: null }, lists)).toBeTruthy();
  expect(makeTaskBlocked({ message_id: '<x@y>' }, [])).toBeTruthy();
  expect(makeTaskBlocked({ message_id: '<x@y>' }, lists)).toBeNull();

  const d = mailTaskDraft({ message_id: '<x@y>' }, { subject: ' ', from: 'Bob <bob@y>', date: '1 Dec 2026' }, lists, 'acc|/home/', 'https://c.example');
  expect([d.summary, d.list, d.url]).toEqual(['(no subject)', 'acc|/home/', 'https://c.example/mail/?mid=x%40y']);
  expect(d.description).toBe('From: Bob <bob@y>\nDate: 1 Dec 2026\nSubject: (no subject)');
  // a remembered list that is gone: the first
  expect(mailTaskDraft({ message_id: '<x@y>' }, { subject: 'S', from: '', date: '' }, lists, 'acc|/gone/', '').list).toBe('acc|/work/');
  expect(taskBody(d, lists, 'UTC')).toMatchObject({ calendar_href: '/home/', summary: '(no subject)', url: 'https://c.example/mail/?mid=x%40y' });
  expect(taskBody(editTaskDraft(task('e', { url: 'https://c.example/mail/?mid=x%40y', mail_mid: 'x@y' })), lists, 'UTC')).not.toHaveProperty('url');

  expect(tasksOfMail([task('a', { mail_mid: 'x@y' }), task('b', { mail_mid: 'z@y' })], { message_id: '<x@y>' }).map((t) => t.uid)).toEqual(['a']);
  expect(tasksOfMail(null, { message_id: '<x@y>' })).toEqual([]);
  expect(locatedHref({ account_id: 'work', mailbox: 'Archive/2026', uid: 3 })).toBe('?account_id=work&mailbox=Archive%2F2026&uid=3');
});

test('read-only collections are shown but are no target: neither a task list to write to nor an event calendar', () => {
  const shared: CalendarJson = { ...lists[1]!, href: '/shared/', name: 'Shared', read_only: true, server_read_only: true };
  expect(writableLists([...lists, shared]).map((c) => c.name)).toEqual(['Work', 'Home']);
  expect(eventCalendars([...lists, shared]).map((c) => c.name)).toEqual(['Home']);
  // a task of a read-only list opens read-only, with its list's name
  const d = editTaskDraft(task('x', { read_only: true, list_name: 'Shared' }));
  expect([d.readOnly, d.listName]).toEqual([true, 'Shared']);
  expect(newTaskDraft('acc|/shared/', writableLists([...lists, shared]), '2026-12-01').list).toBe('acc|/work/');
});

test('the form says when a task reminds', () => {
  const d = { dueDate: '2026-12-29', dueTime: '', readOnly: false };
  expect(reminderHint(d, 'en-GB')).toContain('9:00');
  expect(reminderHint({ ...d, dueTime: '17:30' }, 'en-GB')).toContain('17:30');
  expect(reminderHint({ ...d, dueDate: '' }, 'en-GB')).toBe('');
  expect(reminderHint({ ...d, hasAlarm: true }, 'en-GB')).toBe('');
});
