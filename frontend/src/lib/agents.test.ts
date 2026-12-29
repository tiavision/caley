import '../test-messages.ts';
import { expect, test } from 'vitest';
import type { CalendarJson } from '../types/calendar.ts';
import { accessAreas, accessLines, agentAskError, agentDid, mailPeriods, noAccess, reachesNothing, readsEverything, agentWikiLevel, agentWikiLevels, agentWikiWarning, withAdd, withAll, withContacts, withEverything, withRead, withWikiLevel, type AgentAccess } from './agents.ts';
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
const mail = [{ account_id: 'm1', display_name: 'Work mail' }, { account_id: 'm2', display_name: 'Home mail' }];
const reach = { wikis: spaces, calendars, mail };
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
  expect(accessAreas(noAccess(), { wikis: spaces, calendars: [], mail: [] }).map((a) => a.area)).toEqual(['wikis']);
});

test('one that reads more than wikis adds pages to the own wiki only, unless chosen on purpose', () => {
  const both = withAdd(withAdd(noAccess(), 'wikis', 'fam', true), 'wikis', 'home', true);
  const reads = withAll(both, 'calendars', true);
  expect(reads.wikis).toEqual([{ space: 'fam', add: false }, { space: 'home', add: true }]);
  expect(area(reads, 'wikis').rows.map((w) => [w.add, w.addable, !!w.warning])).toEqual([[true, true, false], [false, true, false], [false, false, false]]);
  expect(withAll(withAll(both, 'wikis', true), 'calendars', true).wikis).toEqual([{ space: 'home', add: true }]);
  expect(withAll(both, 'task_lists', true).wikis).toEqual(reads.wikis);
  expect(withContacts(both, true).wikis).toEqual(reads.wikis);
  const chosen = withAdd(reads, 'wikis', 'fam', true);
  expect(chosen.wikis).toEqual([{ space: 'home', add: true }, { space: 'fam', add: true, on_purpose: true }]);
  expect(area(chosen, 'wikis').rows.map((w) => [w.add, !!w.warning])).toEqual([[true, false], [true, true], [false, false]]);
  // (it stays so when it reads still more)
  expect(withContacts(chosen, true).wikis).toEqual(chosen.wikis);
  expect(withAdd(chosen, 'wikis', 'fam', false).wikis).toEqual(reads.wikis!.toReversed());
  expect(withContacts(both, false).wikis).toEqual(both.wikis);
  expect(withAll(both, 'wikis', true).wikis).toEqual(both.wikis);
});

test('what an agent may do in one wiki', () => {
  const plain = withWikiLevel(noAccess(), 'fam', 'add');
  expect(plain.wikis).toEqual([{ space: 'fam', add: true }]);
  expect(agentWikiWarning(plain, 'fam', 'add')).toContain('Shared with others');
  const mailToo = withAll(noAccess(), 'mail', true);
  expect(agentWikiLevel(mailToo, 'fam')).toBe('none');
  const chosen = withWikiLevel(mailToo, 'fam', 'add');
  expect(chosen.wikis).toEqual([{ space: 'fam', add: true, on_purpose: true }]);
  expect(agentWikiLevel(chosen, 'fam')).toBe('add');
  expect(agentWikiWarning(chosen, 'fam', 'add')).toContain('private');
  expect([agentWikiWarning(chosen, 'fam', 'read'), agentWikiWarning(chosen, 'home', 'add')]).toEqual(['', '']);
  // (stored without the choice, it counts for nothing, as on the server)
  expect(agentWikiLevel({ ...mailToo, wikis: [{ space: 'fam', add: true }] }, 'fam')).toBe('read');
  expect(withWikiLevel(chosen, 'fam', 'none').wikis).toEqual([]);
  const all = withAll(chosen, 'wikis', true);
  expect(agentWikiLevels(all, true).map((l) => l.value)).toEqual(['read', 'add']);
  expect(agentWikiLevels(chosen, false).map((l) => l.value)).toEqual(['none', 'read']);
  expect(agentWikiLevel(withWikiLevel(all, 'fam', 'read'), 'fam')).toBe('read');
});

test('mail: some accounts, the last 30 days unless said otherwise, and only the own wiki', () => {
  const both = withAdd(withAdd(noAccess(), 'wikis', 'fam', true), 'wikis', 'home', true);
  const access = withAdd(withRead(both, 'mail', 'm2', true), 'mail', 'm1', true);
  expect(access).toMatchObject({ mail: [{ account_id: 'm2', add: false }, { account_id: 'm1', add: true }], mail_days: 30 });
  expect(access.wikis).toEqual([{ space: 'fam', add: false }, { space: 'home', add: true }]);
  expect(accessLines({ ...access, wikis: [], mail_contacts_only: true, contacts: true }, reach)).toEqual([
    'Mail: reads Work mail, Home mail; only the last 30 days; only from contacts; saves drafts in Work mail', 'Contacts: reads all',
  ]);
  const chosen = (days: number | null | undefined) => mailPeriods(days).filter((p) => p.chosen).map((p) => p.days);
  expect([chosen(30), chosen(14), chosen(null), chosen(undefined)]).toEqual([['30'], ['14'], [''], ['']]);
});

test('everything is reading everything; adding is chosen by itself', () => {
  const all = withEverything(withAdd(noAccess(), 'wikis', 'home', true), true);
  expect(all).toMatchObject({ all_wikis: true, all_calendars: true, all_task_lists: true, all_mail: true, contacts: true, mail_days: null });
  expect(readsEverything(all)).toBe(true);
  expect(accessLines(all, reach).filter((l) => l.includes('adds') || l.includes('drafts'))).toEqual(['Wikis: reads all; adds to My wiki']);
  expect(readsEverything({ ...all, mail_days: 30 })).toBe(false);
  expect(reachesNothing(withEverything(withEverything(noAccess(), true), false))).toBe(true);
});

test('what an agent did, in words', () => {
  const did = { id: 1, at: 0, tool: 'mail_read', url: null, times: 1 };
  expect([agentDid(did), agentDid({ ...did, times: 3 }), agentDid({ ...did, tool: 'new_tool' })]).toEqual(['Read a mail', 'Read a mail (3×)', 'new_tool']);
});

test('why an agent cannot be connected', () => {
  const said = (error: string) => agentAskError({ body: { error } }, 'https://claude.ai/oauth/client.json');
  expect(said('client_unreachable')).toContain('claude.ai');
  expect(agentAskError({ body: null }, null)).toBe(said('request'));
  expect(new Set(['client_unreachable', 'client', 'redirect', 'resource', 'request'].map(said)).size).toBe(5);
});
