// @vitest-environment node
// Two people edit a page of an encrypted wiki together, through a stand-in for the server that keeps and passes on what it is
// sent (backend/src/wiki/sealed/live.rs) and one for hazel-cms's pages: nothing readable is ever in either.
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import { applied, LiveSession, type LiveContent, type LiveCursors, type LiveState } from '@tiavision/hazel-cms-live';
import { importWikiKey, type WikiKeys } from './sealed.ts';
import { liveContent, SealedLive } from './sealed-live.ts';
import type { WikiSaved } from './wiki.ts';

const keys: { ring: { keys: WikiKeys; generation: number } } = vi.hoisted(() => ({ ring: null as never }));
/** The page as the server has it, and every version before. */
const page = vi.hoisted(() => ({ versions: [] as { title: string; body: string }[], saves: 0 }));
vi.mock('./sealed-wiki.ts', () => {
  const now = (): WikiSaved => ({ id: 'p1', rev: page.versions.length, path: 'p1', parent_id: null, data: { slug: 'p1', ...page.versions.at(-1)! } }) as WikiSaved;
  return {
    id: () => 'S',
    serverId: async () => 'srv1',
    keysNow: async () => keys.ring,
    stored: async () => now(),
    version: async (_: string, rev: number) => ({ rev, data: page.versions[rev - 1] }),
    change: async (_: string, rev: number, data: { title: string; body: string }) => {
      page.saves++;
      if (rev !== page.versions.length) throw Object.assign(new Error('conflict'), { status: 409, body: { current: now() } });
      page.versions.push(data);
      return now();
    },
  };
});

/** The relay. */
const server = {
  doc: 'd1', items: [] as { seq: number; from: number; data: Uint8Array }[], last: 0, all: [] as Socket[], next: 1,
  /** Everything it was sent. */
  heard: [] as Uint8Array[],
  tell(m: object) { for (const s of this.all) s.get(JSON.stringify(m)); },
  people() { return this.all.map((s) => ({ connection: s.me, id: `u${s.me}`, name: `Person ${s.me}` })); },
  take(from: Socket, data: string | Uint8Array) {
    if (typeof data === 'string') {
      if (this.all.length === 1) [this.items, this.last, this.doc] = [[], 0, `${this.doc}+`];
      return;
    }
    this.heard.push(data);
    const view = new DataView(data.buffer, data.byteOffset), body = data.slice(5);
    if (data[0] === 1) {
      const seq = view.getUint32(1);
      this.items = [{ seq, from: 0, data: body }, ...this.items.filter((i) => i.seq > seq)];
      return;
    }
    if (data[0] === 2 ? this.items.length : !this.items.length) return;
    const item = { seq: ++this.last, from: from.me, data: body };
    this.items.push(item);
    for (const s of this.all) s === from ? s.get(JSON.stringify({ type: 'got', seq: item.seq })) : s.give(item);
  },
  end(code: number) { for (const s of [...this.all]) s.end(code); },
};

class Socket {
  static OPEN = 1;
  binaryType = '';
  readyState = 0;
  me = 0;
  onmessage: ((e: { data: unknown }) => void) | null = null;
  onclose: ((e: { code: number }) => void) | null = null;
  constructor() {
    setTimeout(() => {
      this.readyState = 1;
      this.me = server.next++;
      server.all.push(this);
      this.get(JSON.stringify({ type: 'hello', doc: server.doc, connection: this.me, people: server.people(), changes: server.items.length }));
      for (const i of server.items) this.give({ ...i, from: 0 });
      server.tell({ type: 'people', people: server.people() });
    });
  }
  get(data: unknown) { setTimeout(() => this.onmessage?.({ data })); }
  give(i: { seq: number; from: number; data: Uint8Array }) {
    const all = new Uint8Array(8 + i.data.length), view = new DataView(all.buffer);
    view.setUint32(0, i.seq);
    view.setUint32(4, i.from);
    all.set(i.data, 8);
    this.get(all.buffer);
  }
  send(data: string | Uint8Array) { server.take(this, data); }
  close() { this.end(1000); }
  end(code: number) {
    if (this.readyState === 3) return;
    this.readyState = 3;
    server.all = server.all.filter((s) => s !== this);
    setTimeout(() => this.onclose?.({ code }));
    server.tell({ type: 'people', people: server.people() });
  }
}

const stored = () => ({ id: 'p1', rev: page.versions.length, path: 'p1', parent_id: null, data: { slug: 'p1', ...page.versions.at(-1)! } }) as WikiSaved;

async function person() {
  const from = stored();
  const sealed = await SealedLive.of(from, 'e.S', { request: (async () => null) as never });
  const p = { says: liveContent(from), state: null as LiveState | null, cursors: {} as LiveCursors };
  const session = new LiveSession({
    url: sealed.url(), socket: sealed.socket, base: p.says,
    onChange: (c) => { p.says = applied(p.says, c); },
    onState: (s) => { p.state = s; },
    onCursors: (c) => { p.cursors = c; },
  });
  const type = (body: string) => session.edit((p.says = { ...p.says, data: { ...p.says.data, body } }) as LiveContent);
  const save = () => session.save<WikiSaved>(p.says, { request: sealed.request({ request: (async () => null) as never }) });
  await until(() => p.state?.status === 'live');
  return { p, session, sealed, type, save, body: () => String(p.says.data.body ?? '') };
}
const until = (ok: () => boolean) => vi.waitFor(() => { if (!ok()) throw new Error(`not yet: ${ok.toString()}`); }, { timeout: 8000, interval: 10 });
const alike = (a: { body(): string }, b: { body(): string }, text: string) => until(() => a.body() === text && b.body() === text);

beforeEach(async () => {
  keys.ring = { keys: await importWikiKey(new Uint8Array(32).fill(7)), generation: 1 };
  [page.versions, page.saves] = [[{ title: 'Plan', body: 'One secret.' }], 0];
  Object.assign(server, { doc: 'd1', items: [], last: 0, all: [], next: 1, heard: [] });
  vi.stubGlobal('WebSocket', Socket);
  vi.stubGlobal('location', { href: 'https://app.example/wiki/' });
});
afterEach(() => vi.unstubAllGlobals());

test('what one types the other sees, wherever both write; a save is a version for both', async () => {
  const [a, b] = await Promise.all([person(), person()]);
  a.type('Zero. One secret.');
  b.type('One secret. Two.');
  await alike(a, b, 'Zero. One secret. Two.');
  b.session.point({ field: 'body', from: 3, to: 3 });
  await until(() => a.p.cursors.body?.cursors[0]?.from === 3);

  const saved = await a.save();
  expect([saved.rev, page.versions.at(-1)]).toEqual([2, { title: 'Plan', body: 'Zero. One secret. Two.' }]);
  b.type(`${b.body()} Three.`);
  // (over the version the other one has just made)
  await until(() => a.body().endsWith('Three.'));
  expect((await b.save()).rev).toBe(3);
  expect(page.saves).toBe(2);

  // the second one out leaves nothing behind
  a.session.close();
  await until(() => server.all.length === 1);
  expect(server.items.length).toBeGreaterThan(0);
  b.session.close();
  await until(() => !server.all.length && !server.items.length);
});

test('the server gets ciphertext, at an even pace and of one size', async () => {
  const [a, b] = await Promise.all([person(), person()]);
  server.heard = [];
  a.type('One secret!');
  await until(() => b.body() === 'One secret!');
  // nothing is typed any more, and still it goes on
  await until(() => server.heard.length > 8);
  a.session.point({ field: 'body', from: 1, to: 9 });
  await until(() => !!b.p.cursors.body);
  expect(new Set(server.heard.map((m) => m.length)).size).toBe(1);
  const readable = server.heard.map((m) => new TextDecoder('latin1').decode(m)).join('');
  for (const word of ['secret', 'body', 'cursor']) expect(readable).not.toContain(word);
  a.session.close();
  b.session.close();
});

test('unsaved text waits for the next one, and takes in what was saved meanwhile', async () => {
  const a = await person();
  a.type('One secret. More.');
  await until(() => server.items.length > 1);
  a.session.close();
  await until(() => !server.all.length);
  expect(server.items.length).toBeGreaterThan(1);
  // meanwhile the page is saved elsewhere, as when a box is ticked
  page.versions.push({ title: 'New plan', body: 'Zero. One secret.' });
  const b = await person();
  await until(() => b.body() === 'Zero. One secret. More.');
  expect(b.p.says.data.title).toBe('New plan');
  expect((await b.save()).rev).toBe(3);
  b.session.close();
  await until(() => !server.all.length);
});

test('a page saved elsewhere joins the text once, whoever puts it in', async () => {
  const [a, b] = await Promise.all([person(), person()]);
  a.type('One secret. Mine.');
  await alike(a, b, 'One secret. Mine.');
  page.versions.push({ title: 'Plan', body: 'Zero. One secret.' });
  await Promise.all([a.sealed.take(stored()), b.sealed.take(stored())]);
  await alike(a, b, 'Zero. One secret. Mine.');

  // a save that runs into one
  page.versions.push({ title: 'Plan', body: 'Zero. One secret. End.' });
  const saved = await a.save();
  expect(saved.rev).toBe(4);
  expect(saved.data.body).toMatch(/^Zero\. One secret\.( Mine\. End\.| End\. Mine\.)$/);
  await until(() => b.body() === saved.data.body);
  a.session.close();
  b.session.close();
});

test('one takes back what they typed, and the other\'s text stays', async () => {
  const [a, b] = await Promise.all([person(), person()]);
  a.type('One secret. Mine.');
  await until(() => b.body() === 'One secret. Mine.');
  b.type('Theirs. One secret. Mine.');
  await until(() => a.body() === 'Theirs. One secret. Mine.');
  a.session.withdraw();
  // (as Cancel does: it closes at once)
  a.session.close();
  await until(() => b.body() === 'Theirs. One secret.');
  expect((await b.save()).data.body).toBe('Theirs. One secret.');
  b.session.close();
});

test('discarding takes everyone back to the last version', async () => {
  const [a, b] = await Promise.all([person(), person()]);
  a.type('Nonsense.');
  await until(() => b.body() === 'Nonsense.');
  await b.session.discard(b.sealed.request({ request: (async () => null) as never }));
  await alike(a, b, 'One secret.');
  a.session.close();
  b.session.close();
});

test('with a new key the text goes on, and what was typed without a connection goes out', async () => {
  const [a, b] = await Promise.all([person(), person()]);
  a.type('One secret. Before.');
  await until(() => b.body() === 'One secret. Before.');
  keys.ring = { keys: await importWikiKey(new Uint8Array(32).fill(9), new Uint8Array(32).fill(7)), generation: 2 };
  server.heard = [];
  server.end(4009);
  a.type('One secret. Before. Between.');
  await until(() => server.all.length === 2);
  b.type(`Zero. ${b.body()}`);
  await alike(a, b, 'Zero. One secret. Before. Between.');
  expect(server.heard.length).toBeGreaterThan(0);
  a.session.close();
  b.session.close();
});

test('the whole text in the place of the changes says the same, and rubbish hurts nobody', async () => {
  const a = await person();
  for (const word of ['a', 'b', 'c']) a.type(`${a.body()} ${word}`);
  await until(() => server.items.length > 1);
  const before = server.items.length;
  server.tell({ type: 'compact' });
  await until(() => server.items.length < before);
  server.all[0]!.give({ seq: ++server.last, from: 99, data: new Uint8Array(540) });
  const b = await person();
  expect(b.body()).toBe('One secret. a b c');
  a.type(`${a.body()} d`);
  await until(() => b.body() === 'One secret. a b c d');
  a.session.close();
  b.session.close();
});
