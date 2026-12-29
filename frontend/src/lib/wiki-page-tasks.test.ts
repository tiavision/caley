import { expect, test } from 'vitest';
import type { CalendarJson } from '../types/calendar.ts';
import { pageTaskDraft, taskPage, taskPageHref, tasksOfPage, wikiPageUrl } from './wiki-links.ts';

test("a task about a page leads to it by the page's id", () => {
  const list = { account_id: 'acc', href: '/cal/work/', name: 'Work' } as CalendarJson;
  const own = pageTaskDraft({ id: 'p1', title: 'Lisbon' }, '', [list], '2026-12-31', '', 'https://c.example');
  expect(own).toMatchObject({ summary: 'Lisbon', dueDate: '2027-01-01', list: 'acc|/cal/work/', url: 'https://c.example/wiki/?id=p1' });
  expect(taskPage({ url: `https://c.example${wikiPageUrl('p1', 'S 1')}` })).toEqual({ id: 'p1', space: 'S 1' });
  expect(taskPage({ url: 'https://c.example/de/wiki/?id=p1' })).toEqual({ id: 'p1', space: '' });
  for (const url of [null, 'https://c.example/wiki/?path=lisbon', 'https://c.example/tasks/?id=p1', 'javascript:/wiki/?id=p1']) {
    expect(taskPage({ url })).toBeNull();
    expect(taskPageHref({ url })).toBe('');
  }
  expect(tasksOfPage([own, { url: null }, { url: 'https://c.example/wiki/?id=p2' }], 'p1')).toEqual([own]);
});
