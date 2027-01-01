// @vitest-environment node
// An encrypted wiki against a stand-in for hazel-cms that keeps only what it is sent: everything the wiki page shows is
// made here from ciphertext, and nothing readable is ever in a request.
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import * as openpgp from 'openpgp';
import type { CallContext } from '@tiaforge-ui/sinter';
import * as actions from '../actions/wiki.ts';
import { generateVaultKey } from './pgp/vault.ts';
import { lock, openVault } from './pgp/session.ts';
import * as wiki from './sealed-wiki.ts';
import { wikiSpaces } from './wiki.ts';

interface Page { id: string; rev: number; parent_id: string | null; updated_at: string; published_at: null; data: { head: string; slug: string; body: string; files?: string[] }; old: Page['data'][] }

/** hazel-cms's API as far as an encrypted wiki uses it. */
function server(language: string | null = null) {
  const pages: Page[] = [], sent: string[] = [];
  let wikiKey: string | null = null, keyGeneration = 0, clock = 0;
  const entry = (p: Page) => structuredClone({ ...p, old: undefined });
  const fail = (status: number, body: unknown = {}) => { throw Object.assign(new Error(String(status)), { status, body }); };
  const ctx = { request: async (address: string, init: { method?: string; headers?: Record<string, string>; body?: any } = {}) => {
    sent.push(address + JSON.stringify(init.body ?? ''));
    const url = new URL(address, 'http://x'), method = init.method ?? 'GET', body = init.body;
    if (url.pathname === '/api/user') return { search_language: language };
    if (url.pathname === '/wiki-api/admin/api/changes') return { items: clock ? [{ seq: clock }] : [], next: null };
    const gone = (body?.data?.files ?? []).flatMap((f: string, i: number) => (f.startsWith('GONE') ? [{ path: `/data/files/${i}`, message: 'no such media' }] : []));
    if (gone.length) fail(422, { errors: gone });
    if (url.pathname === '/api/wiki/encrypted/keys') return void ([wikiKey, keyGeneration] = [body.keys[0].key, body.keys[0].generation]);
    if (url.pathname === '/api/wiki/encrypted') {
      const one = { space: 'S', name: body?.name ?? 'Private', role: 'owner', key: wikiKey, key_generation: keyGeneration, generation: 1, offer: null, renew: false };
      return method === 'POST' ? one : [one];
    }
    expect(url.searchParams.get('space')).toBe('S');
    const [, , , , , what, id, more, rev] = url.pathname.split('/').slice(1);
    if (what === 'tree') {
      return { items: pages.map((p) => ({ id: p.id, slug: p.data.slug, path: p.data.slug, title: p.data.head, parent_id: p.parent_id, depth: 1, children: 0 })) };
    }
    if (!id && method === 'POST') {
      const page = { id: `srv${pages.length}`, rev: 1, parent_id: body.parent_id, updated_at: `2026-12-01T00:00:${10 + ++clock}Z`, published_at: null, data: body.data, old: [] };
      pages.push(page);
      return entry(page);
    }
    if (!id) return { items: [...pages].sort((a, b) => b.updated_at.localeCompare(a.updated_at)).map(entry), next: null };
    const page = pages.find((p) => p.id === id) ?? fail(404) as never;
    if (more === 'revisions') return rev ? { rev: Number(rev), data: page.old[Number(rev) - 1] } : { items: [] };
    if (method === 'PATCH') {
      if (init.headers?.['If-Match'] !== `"${page.rev}"`) fail(409, { code: 'conflict', current: entry(page) });
      page.old.push(structuredClone(page.data));
      Object.assign(page, { rev: page.rev + 1, updated_at: `2026-12-01T00:00:${10 + ++clock}Z` });
      Object.assign(page.data, body.data);
    }
    return entry(page);
  } } as unknown as CallContext;
  return { ctx, pages, sent };
}

let mine: openpgp.PrivateKey;
const unlock = async () => openVault((await generateVaultKey()).key, new Map([['k', mine]]));
beforeEach(async () => {
  mine = (await openpgp.generateKey({ userIDs: [{ email: 'me@work.example' }], format: 'object' })).privateKey;
  await unlock();
});
afterEach(() => {
  lock();
  vi.restoreAllMocks();
});

test('pages are written, read, found and linked, and the server sees none of it', async () => {
  const { ctx, sent, pages } = server();
  const { id: space, sealed } = await wiki.create('Private', ctx);
  expect([space, sealed]).toEqual(['e.S', true]);
  const trip = await wiki.add('', { title: 'Lisbon' }, space, ctx);
  const packing = await wiki.add(trip.id, { title: 'Packing', body: `For [the trip](entry:${trip.id}~lisbon): **sunscreen**, [gone](entry:${'0'.repeat(32)})` }, space, ctx);
  await wiki.change(trip.id, 1, { body: 'Take the tram' }, space, ctx);
  await wiki.change(trip.id, 2, { stage: 'open' }, space, ctx);

  expect((await wiki.tree(space, ctx)).map((n) => [n.title, n.path === n.id, n.parent_id])).toEqual([['Lisbon', true, null], ['Packing', true, trip.id]]);
  const page = await wiki.read(packing.id, space, ctx);
  expect(page.breadcrumbs).toEqual([{ id: trip.id, title: 'Lisbon', path: trip.id }]);
  expect(JSON.stringify(page.md)).toContain(`/wiki/?space=e.S&path=${trip.id}`);
  expect(JSON.stringify(page.md)).toContain('#missing');
  // (the text to edit keeps the page's id)
  expect((await wiki.stored(packing.id, space, ctx)).data.body).toContain(`entry:${trip.id}`);
  expect((await wiki.stored(trip.id, space, ctx)).data).toMatchObject({ title: 'Lisbon', body: 'Take the tram', stage: 'open' });

  expect((await wiki.search('TRAM', space, ctx)).map((h) => h.title)).toEqual(['Lisbon']);
  expect((await wiki.search('sunscreen packing', space, ctx)).map((h) => h.title)).toEqual(['Packing']);
  expect(await wiki.search('entry', space, ctx)).toEqual([]);
  expect((await wiki.linkedFrom(trip.id, space, ctx)).map((p) => p.title)).toEqual(['Packing']);
  expect((await wiki.board(space, ctx)).map((c) => [c.title, c.stage])).toEqual([['Lisbon', 'open']]);
  expect((await wiki.recent(space, ctx)).map((p) => p.data.title)).toEqual(['Lisbon', 'Packing']);
  expect((await wiki.version(trip.id, 1, space, ctx)).data).toMatchObject({ title: 'Lisbon', body: '' });
  const [logged] = await wiki.openedLog([{ seq: 1, at: '', op: 'publish', id: 'srv0', title: pages[0]!.data.head, path: `x/${trip.id}`, by: 'u', exists: true }], space, ctx);
  expect(logged).toMatchObject({ id: trip.id, title: 'Lisbon' });
  // a change is found at once
  await wiki.change(trip.id, 3, { body: 'Take the bus' }, space, ctx);
  expect(await wiki.search('tram', space, ctx)).toEqual([]);

  expect(sent.join('\n')).not.toMatch(/lisbon|packing|sunscreen|take the|open"/i);
});

test('pages are found by other forms of a word, and asked for again only after a change', async () => {
  const { ctx, sent } = server('german');
  const { id: space } = await wiki.create('Private', ctx);
  const trip = await wiki.add('', { title: 'Dom', body: 'Der Dom steht in **Köln**.' }, space, ctx);
  await wiki.add('', { title: 'Schule', body: 'Der Lehrer kommt' }, space, ctx);
  const find = async (q: string) => (await wiki.search(q, space, ctx)).map((h) => h.title);
  expect(await find('Koeln')).toEqual(['Dom']);
  expect((await wiki.search('Koeln', space, ctx))[0]!.snippet.parts).toContainEqual({ text: 'Köln', hit: true });
  const from = sent.length;
  expect(await find('Lehrerinnen')).toEqual(['Schule']);
  expect(sent.slice(from).map((s) => s.split('?')[0])).toEqual(['/wiki-api/admin/api/changes']);
  await wiki.change(trip.id, 1, { body: 'Eine Lehrerin' }, space, ctx);
  expect(await find('Lehrerinnen')).toEqual(['Dom', 'Schule']);
  expect(await find('Koeln')).toEqual([]);
  expect(sent.join('\n')).not.toMatch(/lehrer|k(ö|oe)ln/i);
});

test('the server is told which files a text uses, without those that are gone', async () => {
  const { ctx, pages } = server();
  const { id: space } = await wiki.create('Private', ctx);
  const file = (id: string) => `/wiki-api/media/${id.padEnd(26, '0')}/${'a'.repeat(32)}.sealed`;
  const page = await wiki.add('', { title: 'A', body: `![](${file('ONE')}) ![](${file('GONE1')}) [x](${file('TWO')}) ![](${file('ONE')}) [y](${file('GONE2')})` }, space, ctx);
  expect(pages[0]!.data.files).toEqual(['ONE', 'TWO'].map((id) => id.padEnd(26, '0')));
  await wiki.change(page.id, 1, { title: 'B' }, space, ctx);
  expect(pages[0]!.data.files).toHaveLength(2);
  await wiki.change(page.id, 2, { body: 'none' }, space, ctx);
  expect(pages[0]!.data.files).toEqual([]);
});

test('a page saved elsewhere meanwhile is put together with the draft here', async () => {
  const { ctx } = server();
  const { id: space } = await wiki.create('Private', ctx);
  const base = await wiki.add('', { title: 'List', body: 'one\n\ntwo\n\nthree' }, space, ctx);
  await wiki.change(base.id, 1, { body: 'ONE\n\ntwo\n\nthree' }, space, ctx);
  const { saved, merged } = await actions.save(base, 'List', 'one\n\ntwo\n\nTHREE', space, ctx);
  expect(merged).toBeNull();
  expect(saved?.data.body).toBe('ONE\n\ntwo\n\nTHREE');
});

test('one page handed out for another is refused; one with a foreign title is still listed', async () => {
  const { ctx, pages } = server();
  const { id: space } = await wiki.create('Private', ctx);
  const [a, b] = [await wiki.add('', { title: 'A' }, space, ctx), await wiki.add('', { title: 'B' }, space, ctx)];
  [pages[0].data.head, pages[0].data.body] = [pages[1].data.head, pages[1].data.body];
  await expect(wiki.read(a.id, space, ctx)).rejects.toThrow();
  const titles = (await wiki.tree(space, ctx)).map((n) => n.title);
  expect(titles[0]).not.toBe('B');
  expect(titles[1]).toBe('B');
  expect((await wiki.read(b.id, space, ctx)).data.title).toBe('B');
});

test('locked, nothing is read; keys that do not open the wiki say so', async () => {
  const { ctx } = server();
  const { id: space } = await wiki.create('Private', ctx);
  await wiki.add('', { title: 'A' }, space, ctx);
  lock();
  await expect(wiki.tree(space, ctx)).rejects.toThrow();
  await unlock();
  expect(await wiki.lockOf(space, ctx)).toEqual({ lock: 'open' });
  expect((await wiki.tree(space, ctx)).map((n) => n.title)).toEqual(['A']);
  lock();
  vi.spyOn(console, 'error').mockImplementation(() => {});
  mine = (await openpgp.generateKey({ userIDs: [{ email: 'me@work.example' }], format: 'object' })).privateKey;
  await unlock();
  expect(await wiki.lockOf(space, ctx)).toEqual({ lock: 'broken' });
});

test('encrypted wikis are listed after the others, by an id no plain request takes', () => {
  const home = { id: 'home', name: '', personal: true, role: 'owner' as const };
  expect(wikiSpaces([home], [{ space: 'S', name: 'Private', role: 'owner' }]).map((s) => [s.id, s.sealed ?? false])).toEqual([['home', false], ['e.S', true]]);
});
