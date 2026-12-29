// @vitest-environment node
// Two people in one encrypted wiki, against a stand-in for the server: the key reaches the other only once each trusts the
// other's OpenPGP key, whatever the server says it is, and one who is taken out cannot read what is written afterwards.
import { afterEach, expect, test, vi } from 'vitest';
import * as openpgp from 'openpgp';
import type { CallContext } from '@tiaforge-ui/sinter';
import { generateVaultKey } from './pgp/vault.ts';
import { lock, openVault } from './pgp/session.ts';
import type { StoredPublicKey } from './pgp/public-keys.ts';
import * as wiki from './sealed-wiki.ts';

type User = 'ann' | 'bob';
const S = 'e.S';
const make = async (who: string) => (await openpgp.generateKey({ userIDs: [{ name: who, email: `${who}@idp.example` }], format: 'object' })).privateKey;

async function world() {
  const vaults: Record<User, openpgp.PrivateKey> = { ann: await make('ann'), bob: await make('bob') };
  const shown = { ann: [vaults.ann.toPublic().armor()], bob: [vaults.bob.toPublic().armor()] };
  const stored: Record<User, StoredPublicKey[]> = { ann: [], bob: [] };
  const members = new Map<User, string>(), keys = new Map<User, { key: string; generation: number }>(), offers = new Map<User, { message: string; from: User }>();
  const pages: { id: string; rev: number; data: { head: string; slug: string; body: string } }[] = [];
  const state = { generation: 1, renew: false };
  let me: User = 'ann';
  const person = (id: User) => ({ id, name: id, email: `${id}@idp.example`, keys: shown[id] });
  const fail = (status: number, body: unknown = {}): never => { throw Object.assign(new Error(String(status)), { status, body }); };
  const answer = (address: string, method: string, body: any, headers: Record<string, string> = {}): unknown => {
    const url = new URL(address, 'http://x'), route = `${method} ${url.pathname}`;
    const listed = () => ({ space: 'S', name: 'Us', role: members.get(me), key: keys.get(me)?.key ?? null, key_generation: keys.get(me)?.generation ?? 0,
      offer: offers.has(me) ? { message: offers.get(me)!.message, from: person(offers.get(me)!.from) } : null, ...state });
    if (route === 'GET /api/wiki/encrypted') return members.has(me) ? [listed()] : [];
    if (route === 'POST /api/wiki/encrypted') return members.set(me, 'owner'), listed();
    if (route === 'PUT /api/wiki/encrypted/keys') return keys.set(me, body.keys[0]), offers.delete(me);
    if (route === 'GET /api/wiki/encrypted/person') return person(url.searchParams.get('email')!.split('@')[0] as User);
    if (route === 'GET /api/wiki/encrypted/members') return { generation: state.generation, people: [...members.keys()].map(person) };
    if (route === 'POST /api/wiki/encrypted/member') return members.set(body.user, body.role), offers.set(body.user, { message: body.key, from: me });
    if (route === 'GET /wiki-api/admin/api/me') return { id: me };
    if (route === 'POST /api/wiki/encrypted/renew') {
      if (body.generation !== state.generation) fail(409, { error: 'wiki_key_changed' });
      Object.assign(state, { generation: state.generation + 1, renew: false });
      members.delete(body.remove);
      for (const k of body.keys) if (k.user === me) keys.set(me, { key: k.key, generation: state.generation }); else offers.set(k.user, { message: k.key, from: me });
      return {};
    }
    if (route === 'GET /api/pgp/keys') return stored[me];
    if (route === 'POST /api/pgp/key') {
      stored[me] = [...stored[me].filter((k) => k.email !== body.email), { ...body, trust: 'trusted' }];
      return {};
    }
    if (!members.has(me)) fail(404);
    if (['POST', 'PATCH'].includes(method) && headers['X-Wiki-Key'] !== String(state.generation)) fail(409, { code: 'wiki_key_changed' });
    if (url.pathname.endsWith('/tree')) return { items: pages.map((p) => ({ id: p.id, slug: p.data.slug, title: p.data.head, parent_id: null, depth: 1, children: 0 })) };
    const page = pages.find((p) => p.id === url.pathname.split('/').at(-1));
    if (page && method === 'PATCH') Object.assign(page.data, body.data), page.rev++;
    if (!page && method === 'POST') pages.push({ id: `srv${pages.length}`, rev: 1, data: body.data });
    return structuredClone(page ?? pages.at(-1));
  };
  const ctx = { request: async (address: string, init: { method?: string; headers?: Record<string, string>; body?: unknown } = {}) => answer(address, init.method ?? 'GET', init.body, init.headers) } as unknown as CallContext;
  vi.stubGlobal('fetch', async (address: string, init?: RequestInit) => Response.json(answer(address, init?.method ?? 'GET', init?.body && JSON.parse(String(init.body)))));
  /** From here on the browser is `who`'s. */
  const as = async (who: User) => {
    lock();
    me = who;
    openVault((await generateVaultKey()).key, new Map([['k', vaults[who]]]));
  };
  await as('ann');
  await wiki.create('Us', ctx);
  return { ctx, as, state, shown, stored, keys, members, pages, vaults };
}

const add = { do: 'add', email: 'bob@idp.example', role: 'editor' } as const;
const print = (key: openpgp.Key) => key.getFingerprint().toUpperCase();

afterEach(() => {
  lock();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Ann's wiki with Bob in it, both having confirmed the other's key. */
async function shared() {
  const w = await world();
  const asks = await wiki.changePeople(S, add, [], w.ctx);
  expect(asks.map((a) => [a.name, a.fingerprint, a.change])).toEqual([['bob', print(w.vaults.bob), false]]);
  // (nothing happened yet)
  expect(w.members.has('bob')).toBe(false);
  expect(await wiki.changePeople(S, add, [asks[0]!.fingerprint], w.ctx)).toEqual([]);
  await w.as('bob');
  return w;
}

test('someone added reads and writes once they know whose key it is', async () => {
  const w = await shared();
  const { lock: shut, asked } = await wiki.lockOf(S, w.ctx);
  expect([shut, asked?.fingerprint, asked?.email]).toEqual(['offer', print(w.vaults.ann), 'ann@idp.example']);
  await expect(wiki.tree(S, w.ctx)).rejects.toThrow();
  // another key than the one confirmed is no answer
  expect((await wiki.lockOf(S, w.ctx, 'ABCD')).lock).toBe('offer');
  expect((await wiki.lockOf(S, w.ctx, asked!.fingerprint)).lock).toBe('open');
  await wiki.add('', { title: 'From Bob' }, S, w.ctx);
  // his copy is his own now: it opens without a word of hers
  w.stored.bob = [];
  await w.as('bob');
  expect(await wiki.lockOf(S, w.ctx)).toEqual({ lock: 'open' });
  await w.as('ann');
  expect((await wiki.tree(S, w.ctx)).map((n) => n.title)).toEqual(['From Bob']);
  // she is not asked about him again
  expect(await wiki.changePeople(S, add, [], w.ctx)).toEqual([]);
});

test('a key the server puts in place of the real one is asked about', async () => {
  const w = await shared();
  const evil = await make('bob');
  await w.as('ann');
  w.shown.bob = [evil.toPublic().armor()];
  expect(await wiki.changePeople(S, add, [], w.ctx)).toMatchObject([{ fingerprint: print(evil), change: true }]);
  w.shown.bob = [];
  await expect(wiki.changePeople(S, add, [], w.ctx)).rejects.toThrow('sealed_personNoKey');
  // and an owner's that has not signed what was left is refused
  await w.as('bob');
  w.shown.ann = [evil.toPublic().armor()];
  vi.spyOn(console, 'error').mockImplementation(() => {});
  expect((await wiki.lockOf(S, w.ctx)).lock).toBe('waiting');
});

test('another person than the one asked for is not added, however trusted', async () => {
  const w = await shared();
  await w.as('ann');
  w.members.delete('bob');
  const other = { ...w.ctx, request: (address: string, init?: Parameters<CallContext['request']>[1]) => w.ctx.request(address.replace('carol%40', 'bob%40'), init) } as CallContext;
  await expect(wiki.changePeople(S, { ...add, email: 'carol@idp.example' }, [], other)).rejects.toThrow('another person');
  expect(w.members.has('bob')).toBe(false);
  // (the address as anybody types it)
  expect(await wiki.changePeople(S, { ...add, email: ' Bob@IDP.example ' }, [], { ...w.ctx, request: (address: string, init?: Parameters<CallContext['request']>[1]) => w.ctx.request(address.replace('Bob%40', 'bob%40'), init) } as CallContext)).toEqual([]);
});

test('one taken out has no key to what is written afterwards; what was there stays readable', async () => {
  const w = await shared();
  await wiki.lockOf(S, w.ctx, print(w.vaults.ann));
  await wiki.add('', { title: 'Before', body: 'old' }, S, w.ctx);
  const his = w.keys.get('bob')!;
  await w.as('ann');
  await wiki.tree(S, w.ctx);
  expect(await wiki.changePeople(S, { do: 'remove', person: 'bob' }, [], w.ctx)).toEqual([]);
  expect(w.state.generation).toBe(2);
  const [{ id: before }] = await wiki.tree(S, w.ctx);
  await wiki.change(before, 1, { title: 'After' }, S, w.ctx);
  expect((await wiki.read(before, S, w.ctx)).data).toMatchObject({ title: 'After', body: 'old' });
  // with his copy and all that the server stores
  await w.as('bob');
  w.members.set('bob', 'editor');
  w.keys.set('bob', { ...his, generation: 2 });
  vi.spyOn(console, 'error').mockImplementation(() => {});
  expect((await wiki.tree(S, w.ctx)).map((n) => n.title)).not.toContain('After');
});

test('who stays goes on with the new key without a word, also in the middle of writing', async () => {
  const w = await shared();
  await wiki.lockOf(S, w.ctx, print(w.vaults.ann));
  const page = await wiki.add('', { title: 'A' }, S, w.ctx);
  // (Ann's browser, while Bob's has the first key in memory)
  const bobs = w.keys.get('bob');
  await w.as('ann');
  await wiki.changePeople(S, { do: 'renew' }, [], w.ctx);
  await wiki.change(page.id, 1, { body: 'by Ann' }, S, w.ctx);
  await w.as('bob');
  expect(w.keys.get('bob')).toBe(bobs);
  expect(await wiki.lockOf(S, w.ctx)).toEqual({ lock: 'open' });
  expect(w.keys.get('bob')!.generation).toBe(2);
  // and another, while the second is in memory: the save is refused, and made again with the third
  w.state.generation = 3;
  w.keys.set('bob', { ...w.keys.get('bob')!, generation: 3 });
  expect((await wiki.change(page.id, 2, { body: 'by Bob' }, S, w.ctx)).data.body).toBe('by Bob');
});
