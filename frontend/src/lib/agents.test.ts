import '../test-messages.ts';
import { expect, test } from 'vitest';
import { accessLines, agentAskError, noAccess, reachesNothing, wikiAccess, withAllWikis, withWikiAdd, withWikiRead } from './agents.ts';
import type { WikiSpace } from './wiki.ts';

const spaces: WikiSpace[] = [
  { id: 'home', name: '', personal: true, role: 'owner' },
  { id: 'fam', name: 'Family', personal: false, role: 'editor' },
  { id: 'club', name: 'Club', personal: false, role: 'viewer' },
];

test('adding to a wiki is reading it too, and nothing is allowed by itself', () => {
  expect(reachesNothing(noAccess())).toBe(true);
  expect(accessLines(noAccess(), spaces)).toEqual([]);
  const adds = withWikiAdd(noAccess(), 'fam', true);
  expect(adds.wikis).toEqual([{ space: 'fam', add: true }]);
  expect(withWikiAdd(adds, 'fam', false).wikis).toEqual([{ space: 'fam', add: false }]);
  const none = withWikiRead(adds, 'fam', false);
  expect(reachesNothing(none)).toBe(true);
});

test('every wiki: those chosen one by one are only the ones it adds to', () => {
  let access = withWikiAdd(withWikiRead(noAccess(), 'home', true), 'fam', true);
  access = withAllWikis(access, true);
  expect(access).toEqual({ all_wikis: true, wikis: [{ space: 'fam', add: true }] });
  expect(wikiAccess(access, spaces).map((w) => [w.name, w.read, w.add, w.writable])).toEqual([
    ['My wiki', true, false, true], ['Family', true, true, true], ['Club', true, false, false],
  ]);
  expect(accessLines(access, spaces)).toEqual(['Reads all your wikis', 'Adds pages to Family']);
  expect(withWikiAdd(access, 'fam', false).wikis).toEqual([]);
  expect(withAllWikis(access, false).wikis).toEqual([{ space: 'fam', add: true }]);
});

test('why an agent cannot be connected', () => {
  const said = (error: string) => agentAskError({ body: { error } }, 'https://claude.ai/oauth/client.json');
  expect(said('client_unreachable')).toContain('claude.ai');
  expect(agentAskError({ body: null }, null)).toBe(said('request'));
  expect(new Set(['client_unreachable', 'client', 'redirect', 'resource', 'request'].map(said)).size).toBe(5);
});
