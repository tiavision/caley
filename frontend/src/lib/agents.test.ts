import '../test-messages.ts';
import { expect, test } from 'vitest';
import type { CalendarJson } from '../types/calendar.ts';
import { accessAreas, accessLines, agentAskError, noAccess, reachesNothing, withAdd, withAll, withRead, type AgentAccess } from './agents.ts';
import type { WikiSpace } from './wiki.ts';

const spaces: WikiSpace[] = [
  { id: 'home', name: '', personal: true, role: 'owner' },
  { id: 'fam', name: 'Family', personal: false, role: 'editor' },
  { id: 'club', name: 'Club', personal: false, role: 'viewer' },
];

const collection = { account_id: 'a|b', color: null, is_active: true, has_events: true, has_tasks: true, read_only: false, server_read_only: false };
const calendars: CalendarJson[] = [
  { ...collection, href: '/work/', name: 'Work' },
  { ...collection, href: '/family/', name: 'Family plans', shared: true },
  { ...collection, href: '/birthdays/', name: 'Birthdays', has_tasks: false, read_only: true },
  { ...collection, href: '/hidden/', name: 'Hidden', is_active: false },
];
const reach = { wikis: spaces, calendars };
const area = (access: AgentAccess, name: string) => accessAreas(access, reach).find((a) => a.area === name)!;

test('adding is reading too, and nothing is allowed by itself', () => {
  expect(reachesNothing(noAccess())).toBe(true);
  expect(accessLines(noAccess(), reach)).toEqual([]);
  const adds = withAdd(noAccess(), 'wikis', 'fam', true);
  expect(adds.wikis).toEqual([{ space: 'fam', add: true }]);
  expect(withAdd(adds, 'wikis', 'fam', false).wikis).toEqual([{ space: 'fam', add: false }]);
  expect(reachesNothing(withRead(adds, 'wikis', 'fam', false))).toBe(true);
});

test('all of an area: those chosen one by one are only the ones it adds to', () => {
  let access = withAdd(withRead(noAccess(), 'wikis', 'home', true), 'wikis', 'fam', true);
  access = withAll(access, 'wikis', true);
  expect(access).toMatchObject({ all_wikis: true, wikis: [{ space: 'fam', add: true }] });
  expect(area(access, 'wikis').rows.map((w) => [w.name, w.read, w.add, w.addable])).toEqual([
    ['My wiki', true, false, true], ['Family', true, true, true], ['Club', true, false, false],
  ]);
  expect(accessLines(access, reach)).toEqual(['Wikis: reads all; adds to Family']);
  expect(withAdd(access, 'wikis', 'fam', false).wikis).toEqual([]);
  expect(withAll(access, 'wikis', false).wikis).toEqual([{ space: 'fam', add: true }]);
});

test('calendars and task lists: it adds only where nobody else looks', () => {
  const [work, family, birthdays, none] = area(noAccess(), 'calendars').rows;
  expect([work, family, birthdays].map((r) => [r!.name, r!.addable])).toEqual([['Work', true], ['Family plans', false], ['Birthdays', false]]);
  // (what is switched off is not offered)
  expect(none).toBeUndefined();
  const access = withRead(withAdd(noAccess(), 'calendars', work!.key, true), 'task_lists', family!.key, true);
  expect(access).toMatchObject({
    calendars: [{ account_id: 'a|b', href: '/work/', add: true }], task_lists: [{ account_id: 'a|b', href: '/family/', add: false }],
  });
  expect(accessLines(access, reach)).toEqual(['Calendars: reads Work; adds to Work', 'Task lists: reads Family plans']);
  expect(accessAreas(noAccess(), { wikis: spaces, calendars: [] }).map((a) => a.area)).toEqual(['wikis']);
});

test('one that reads calendars adds pages to the own wiki only', () => {
  const both = withAdd(withAdd(noAccess(), 'wikis', 'fam', true), 'wikis', 'home', true);
  const reads = withAll(both, 'calendars', true);
  expect(reads.wikis).toEqual([{ space: 'fam', add: false }, { space: 'home', add: true }]);
  expect(area(reads, 'wikis').rows.map((w) => w.addable)).toEqual([true, false, false]);
  expect(withAll(withAll(both, 'wikis', true), 'calendars', true).wikis).toEqual([{ space: 'home', add: true }]);
  // tasks are the user's own words
  expect(withAll(both, 'task_lists', true).wikis).toEqual(both.wikis);
});

test('why an agent cannot be connected', () => {
  const said = (error: string) => agentAskError({ body: { error } }, 'https://claude.ai/oauth/client.json');
  expect(said('client_unreachable')).toContain('claude.ai');
  expect(agentAskError({ body: null }, null)).toBe(said('request'));
  expect(new Set(['client_unreachable', 'client', 'redirect', 'resource', 'request'].map(said)).size).toBe(5);
});
