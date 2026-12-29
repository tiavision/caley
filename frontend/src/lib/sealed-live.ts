// Editing a page of an encrypted wiki together. @tiavision/hazel-cms-live does it in readable wikis against hazel-cms, which
// keeps the shared text (Yjs) and saves it. Here the server only passes on ciphertext (backend/src/wiki/sealed/live.rs says how it
// is told what), so `SealedLive` stands between the two and is that server in the browser: it holds a copy of the shared
// text, encrypts what goes out and opens what comes in, and saves the page. Every browser that edits has such a copy;
// Yjs brings them all to the same text.
//
// The shared text besides the fields has the revision it was last saved as (`base.rev`), so that everyone's next save goes over it.
// What was saved past it (a box ticked, a page restored) one of the browsers puts in: the one that came first, or the one
// that is about to save.
//
// So that the server cannot tell from when and how much comes what is written, a browser sends at an even pace from the
// first letter until some seconds after the last one, whether there is something to say or not, in messages of one size, each with where
// the writer is.
import type { LiveContent, LiveRequest, LiveSocket } from '@tiavision/hazel-cms-live';
import { mergeText, textChanges } from '@tiavision/sinter-richtext';
import * as Y from 'yjs';
import { sealLive, unsealLive } from './sealed.ts';
import * as wiki from './sealed-wiki.ts';
import { wikiConflict, type WikiSaved } from './wiki.ts';

/** Between two messages while somebody else is there, and while nobody is (the server keeps what is typed). */
const BEAT = 140;
const BEAT_ALONE = 1000;
/** How long messages go on after the last edit, at least, and how much longer by chance. */
const AFTER = 2000;
const AFTER_MORE = 2000;
/** How long to wait for word of a save from the browser that made it, before taking it for one from elsewhere: whoever
 *  came first, and the others, who only do it if that one does not. */
const WAIT_FIRST = 1500;
const WAIT_OTHERS = 4000;

/** The kinds of messages to the server. */
const CHANGE = 0, WHOLE = 1, START = 2;
/** hazel-cms's number for "come back at once". */
const RENEW = 4000;

/** Of changes made here, beyond those of the editor. */
const HERE = 'here';

interface Person { connection: number; id: string; name: string | null }
interface Told { type: string; doc: string; connection: number; people: Person[]; changes: number; seq: number }

const join = (...parts: Uint8Array[]): Uint8Array => {
  const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    all.set(p, at);
    at += p.length;
  }
  return all;
};
const number = (n: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, n);
  return bytes;
};
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** What of a page is edited together. */
export const liveContent = (page: WikiSaved): LiveContent => ({ data: { title: page.data.title, body: page.data.body ?? '' }, parent: '', type: '' });

function newText(page: WikiSaved): Y.Doc {
  const text = new Y.Doc();
  text.transact(() => {
    text.getMap('data').set('title', page.data.title);
    text.getMap('data').set('body', new Y.Text(page.data.body ?? ''));
    text.getMap('base').set('rev', page.rev);
  });
  return text;
}

export class SealedLive {
  readonly #space: string;
  readonly #server: string;
  readonly #request: wiki.Request;
  /** The page as last saved, as far as is known here. */
  #saved: WikiSaved;
  /** The shared text; its name is the server's. */
  #text = new Y.Doc();
  #doc = '';
  #wire: Wire | null = null;
  /** One save from elsewhere after the other. */
  #taking: Promise<unknown> = Promise.resolve();

  private constructor(page: WikiSaved, space: string, server: string, request: wiki.Request) {
    [this.#saved, this.#space, this.#server, this.#request] = [page, space, server, request];
  }

  /** `page` as stored in the encrypted wiki `space`. */
  static async of(page: WikiSaved, space: string, request: wiki.Request): Promise<SealedLive> {
    return new SealedLive(page, space, await wiki.serverId(page.id, space, request), request);
  }

  /** The address of the shared text, as of the wiki's key of that number. */
  url(generation = 0): string {
    return `/api/wiki/encrypted/live?${new URLSearchParams({ space: wiki.id(this.#space), page: this.#server, key: String(generation) }).toString()}`;
  }

  /** The session's connection (`LiveOptions.socket`). */
  socket = (): LiveSocket => {
    const wire = new Wire({
      open: async () => {
        const ring = await wiki.keysNow(this.#space, this.#request);
        return { ring, url: this.url(ring.generation) };
      },
      seal: (ring, doc, plain) => sealLive(ring.keys, wiki.id(this.#space), this.#saved.id, doc, plain),
      unseal: (ring, doc, sealed) => unsealLive(ring.keys, wiki.id(this.#space), this.#saved.id, doc, sealed),
      seed: () => Y.encodeStateAsUpdate(newText(this.#saved)),
      join: (doc, log) => this.#join(wire, doc, log),
      take: (update, by) => Y.applyUpdate(this.#text, update, by),
      whole: () => Y.encodeStateAsUpdate(this.#text),
      isSaved: () => this.#rev === this.#saved.rev && this.#title === this.#saved.data.title && this.#body === (this.#saved.data.body ?? ''),
    });
    this.#wire = wire;
    return wire;
  };

  get #title(): string {
    return String(this.#text.getMap('data').get('title') ?? '');
  }

  get #body(): string {
    return String(this.#text.getMap('data').get('body') ?? '');
  }

  get #rev(): number {
    return Number(this.#text.getMap('base').get('rev')) || 0;
  }

  /** The changes the server has, on a new connection: the whole text now, and what of it the server lacks. */
  #join(wire: Wire, doc: string, log: Uint8Array[]): { all: Uint8Array; lacks: Uint8Array | null } {
    const theirs = Y.mergeUpdates(log);
    const again = doc === this.#doc;
    if (!again) {
      this.#text.destroy();
      [this.#text, this.#doc] = [new Y.Doc(), doc];
      this.#text.on('update', (update: Uint8Array, by: unknown) => by === HERE && this.#wire?.change(update));
    }
    const lacks = again ? Y.encodeStateAsUpdate(this.#text, Y.encodeStateVectorFromUpdate(theirs)) : null;
    Y.applyUpdate(this.#text, theirs, wire);
    // (typed, but not saved, before others saved the page: this is the time to put that in)
    if (this.#rev < this.#saved.rev) void this.take(this.#saved);
    return { all: Y.encodeStateAsUpdate(this.#text), lacks };
  }

  /** Changes the shared text for everyone. */
  async #write(rev: number, title: string, body: (now: string) => string | Promise<string>): Promise<void> {
    for (;;) {
      const now = this.#body, to = await body(now), changes = await textChanges(now, to);
      if (this.#body !== now) continue;   // typed meanwhile
      this.#text.transact(() => {
        const data = this.#text.getMap('data'), text = data.get('body');
        if (this.#title !== title) data.set('title', title);
        if (text instanceof Y.Text) {
          for (const c of [...changes].reverse()) {
            text.insert(c.from, c.insert);
            text.delete(c.from + c.insert.length, c.to - c.from);
          }
        }
        if (rev > this.#rev) this.#text.getMap('base').set('rev', rev);
      }, HERE);
      return;
    }
  }

  /** The page was saved: puts that in the shared text, unless whoever saved it is one of those who edit it here. */
  take(page: WikiSaved): Promise<void> {
    if (page.rev >= this.#saved.rev) this.#saved = page;
    const done = this.#taking.then(async () => {
      const first = this.#wire?.isFirst ?? true;
      const until = Date.now() + (this.#wire?.isAlone ?? true ? 0 : first ? WAIT_FIRST : WAIT_OTHERS);
      while (this.#rev < page.rev && Date.now() < until) await wait(50);
      const rev = this.#rev;
      if (!rev || rev >= page.rev) return;
      const was = await wiki.version(this.#saved.id, rev, this.#space, this.#request).catch(() => null);
      const before = was?.data ?? page.data;
      const title = this.#title === before.title ? page.data.title : this.#title;
      await this.#write(page.rev, title, async (now) => (await mergeText(before.body ?? '', now, page.data.body ?? '')).text);
    });
    this.#taking = done.catch(() => null);
    return done;
  }

  /** The page as stored now. */
  async stored(): Promise<WikiSaved> {
    return wiki.stored(this.#saved.id, this.#space, this.#request);
  }

  /** The session's requests, which hazel-cms answers for readable wikis: saving what everyone typed, and dropping it. */
  request(ctx: wiki.Request): LiveRequest {
    return async (_, { method, body }) => {
      if (method === 'DELETE') {
        const page = await this.stored();
        this.#saved = page;
        await this.#write(page.rev, page.data.title, () => page.data.body ?? '');
        return null;
      }
      const { doc, update } = body as { doc: string; update: string };
      if (doc !== this.#doc) throw Object.assign(new Error('another text'), { status: 409, body: { code: 'live_restarted' } });
      Y.applyUpdate(this.#text, Uint8Array.from(atob(update), (c) => c.charCodeAt(0)), this);
      for (let i = 0; ; i++) {
        try {
          const page = await wiki.change(this.#saved.id, this.#rev, { title: this.#title, body: this.#body }, this.#space, ctx);
          this.#saved = page;
          this.#text.transact(() => page.rev > this.#rev && this.#text.getMap('base').set('rev', page.rev), HERE);
          return page;
        } catch (e) {
          const now = wikiConflict(e as { status: number | null; body: unknown });
          if (!now || i === 4) throw e;
          await this.take(now);
        }
      }
    };
  }
}

/** What a connection needs of the shared text it is for. */
interface Shared {
  open(): Promise<{ ring: wiki.Ring; url: string }>;
  seal(ring: wiki.Ring, doc: string, plain: Uint8Array): Promise<Uint8Array>;
  unseal(ring: wiki.Ring, doc: string, sealed: Uint8Array): Promise<Uint8Array>;
  /** The first change, for a text nobody has begun. */
  seed(): Uint8Array;
  join(doc: string, log: Uint8Array[]): { all: Uint8Array; lacks: Uint8Array | null };
  take(update: Uint8Array, by: unknown): void;
  whole(): Uint8Array;
  isSaved(): boolean;
}

/** One connection to the server, which the session takes for one to hazel-cms. */
class Wire implements LiveSocket {
  binaryType: BinaryType = 'arraybuffer';
  onmessage: LiveSocket['onmessage'] = null;
  onclose: LiveSocket['onclose'] = null;
  readonly #shared: Shared;
  #ws: WebSocket | null = null;
  #ring: wiki.Ring | null = null;
  #doc = '';
  #me = 0;
  #people: Person[] = [];
  #cursors = new Map<number, unknown>();
  /** How many of the changes so far are still to come, and those that have. */
  #due = 0;
  #log: Uint8Array[] = [];
  #joined = false;
  /** The first change of the text, when it was this browser that sent one. */
  #seed: Uint8Array = new Uint8Array();
  /** The last change taken in, and whether one could not be read: this browser then cannot speak for the whole. */
  #seen = 0;
  #partial = false;
  /** One thing after the other, in and out. */
  #in: Promise<unknown> = Promise.resolve();
  #out: Promise<unknown> = Promise.resolve();
  /** What is to go out; `theirs`: from the session, which waits to hear that it has arrived. */
  #updates: { update: Uint8Array; theirs: boolean }[] = [];
  #cursor: unknown = null;
  /** How many of the session's changes each message under way has. */
  #under: number[] = [];
  #beat: ReturnType<typeof setTimeout> | undefined;
  #until = 0;
  #waits = false;
  #closed = false;

  constructor(shared: Shared) {
    this.#shared = shared;
    void this.#open();
  }

  get isAlone(): boolean {
    return this.#people.length < 2;
  }

  /** Whether nobody has been here longer. */
  get isFirst(): boolean {
    return this.#people.every((p) => p.connection >= this.#me);
  }

  async #open(): Promise<void> {
    try {
      const { ring, url } = await this.#shared.open();
      if (this.#closed) return;
      this.#ring = ring;
      const ws = (this.#ws = new WebSocket(new URL(url, location.href.replace(/^http/, 'ws'))));
      ws.binaryType = 'arraybuffer';
      ws.onmessage = ({ data }: MessageEvent<string | ArrayBuffer>) => {
        this.#in = this.#in.then(() => (this.#closed ? null : typeof data === 'string' ? this.#told(JSON.parse(data) as Told) : this.#change(new Uint8Array(data)))).catch((e: unknown) => {
          console.error('[wiki] editing together', e);
          this.#lost(RENEW);
        });
      };
      ws.onclose = ({ code }) => void this.#in.then(() => this.#lost(code));
    } catch (e) {
      console.error('[wiki] editing together', e);
      this.#lost(1006);
    }
  }

  #lost(code: number): void {
    if (this.#closed) return;
    this.#end();
    this.#ws?.close();
    this.onclose?.({ code });
  }

  #end(): void {
    this.#closed = true;
    clearTimeout(this.#beat);
  }

  #tell(message: object): void {
    this.onmessage?.({ data: JSON.stringify(message) });
  }

  #give(update: Uint8Array): void {
    this.onmessage?.({ data: update.slice().buffer });
  }

  get #everyone(): object[] {
    return this.#people.map((p) => ({ ...p, cursor: this.#cursors.get(p.connection) ?? null }));
  }

  // From the server -------------------------------------------------------------------------------------------------

  async #told(m: Told): Promise<void> {
    if (m.type === 'hello') {
      [this.#doc, this.#me, this.#people, this.#due] = [m.doc, m.connection, m.people, m.changes];
      if (!m.changes) await this.#message(START, 0, (this.#seed = this.#shared.seed()), null);
    }
    if (m.type === 'people') {
      const known = new Set(this.#people.map((p) => p.connection)), alone = this.isAlone;
      this.#people = m.people;
      if (!this.#joined) return;
      if (alone && !this.isAlone && this.#beat !== undefined) {
        // (at the pace for two from now on)
        clearTimeout(this.#beat);
        this.#next();
      }
      this.#tell({ type: 'people', people: this.#everyone });
      // (so that who has just come sees where this one writes)
      if (m.people.some((p) => !known.has(p.connection)) && this.#cursor) this.#send();
    }
    if (m.type === 'got') {
      this.#seen = m.seq;
      if (!this.#joined) return this.#join([this.#seed]);
      for (let n = this.#under.shift() ?? 0; n > 0; n--) this.#tell({ type: 'got' });
    }
    if (m.type === 'compact' && this.#joined && !this.#partial) await this.#message(WHOLE, this.#seen, this.#shared.whole(), null);
  }

  async #change(data: Uint8Array): Promise<void> {
    const head = new DataView(data.buffer, data.byteOffset), from = head.getUint32(4);
    let update: Uint8Array | null = null, cursor: unknown = null;
    try {
      const plain = await this.#shared.unseal(this.#ring!, this.#doc, data.subarray(8));
      const size = new DataView(plain.buffer, plain.byteOffset).getUint32(0);
      update = plain.slice(4, 4 + size);
      cursor = JSON.parse(new TextDecoder().decode(plain.subarray(4 + size)));
      if (update.length) Y.encodeStateVectorFromUpdate(update);   // (throws for what is no change)
      if (this.#joined && update.length) this.#shared.take(update, this);
    } catch (e) {
      // somebody's page sent what is none, or it was changed on the way
      console.error('[wiki] a change that cannot be read', e);
      [update, this.#partial] = [null, true];
    }
    this.#seen = head.getUint32(0);
    if (this.#joined) {
      if (update?.length) this.#give(update);
      if (update) {
        this.#cursors.set(from, cursor);
        this.#tell({ type: 'cursor', connection: from, cursor });
      }
      return;
    }
    if (update?.length) this.#log.push(update);
    if (--this.#due <= 0) this.#join(this.#log);
  }

  #join(log: Uint8Array[]): void {
    if (!log.length) throw new Error('nothing of the shared text can be read');
    const { all, lacks } = this.#shared.join(this.#doc, log);
    [this.#joined, this.#log] = [true, []];
    if (lacks) this.change(lacks, false);
    this.#tell({ type: 'hello', doc: this.#doc, connection: this.#me, people: this.#everyone });
    this.#give(all);
  }

  // To the server ---------------------------------------------------------------------------------------------------

  /** From the session: a change, or where the user writes. */
  send(data: string | Uint8Array<ArrayBuffer>): void {
    if (typeof data === 'string') {
      this.#cursor = (JSON.parse(data) as { cursor: unknown }).cursor;
    } else {
      this.#shared.take(data, this);
      this.#updates.push({ update: data, theirs: true });
    }
    this.#send();
  }

  /** A change made here, which the session has to hear of, too. */
  change(update: Uint8Array, tells = true): void {
    if (this.#closed || !this.#joined && tells) return;
    if (tells) this.#give(update);
    this.#updates.push({ update, theirs: false });
    this.#send();
  }

  #send(): void {
    this.#waits = true;
    this.#until = Date.now() + AFTER + Math.random() * AFTER_MORE;
    if (this.#beat === undefined && !this.#closed) this.#next();
  }

  #next(): void {
    this.#beat = undefined;
    if (!this.#waits && Date.now() > this.#until) return;
    this.#flush();
    this.#beat = setTimeout(() => this.#next(), this.isAlone ? BEAT_ALONE : BEAT);
  }

  #flush(): void {
    const updates = this.#updates.splice(0);
    this.#waits = false;
    const update = updates.length ? Y.mergeUpdates(updates.map((u) => u.update)) : new Uint8Array();
    this.#message(CHANGE, 0, update, this.#cursor, updates.filter((u) => u.theirs).length).catch((e: unknown) => console.error('[wiki] editing together', e));
  }

  /** Encrypts and sends, after what is being sent. */
  #message(kind: number, seq: number, update: Uint8Array, cursor: unknown, theirs = 0): Promise<void> {
    const plain = join(number(update.length), update, new TextEncoder().encode(JSON.stringify(cursor)));
    const sealing = this.#shared.seal(this.#ring!, this.#doc, plain);
    const sent = this.#out.then(async () => {
      const sealed = await sealing;
      if (this.#ws?.readyState !== WebSocket.OPEN) return;
      if (kind === CHANGE) this.#under.push(theirs);
      this.#ws.send(join(Uint8Array.of(kind), number(seq), sealed) as Uint8Array<ArrayBuffer>);
    });
    this.#out = sent.catch(() => null);
    return sent;
  }

  /** The session ends: what is left goes out, and whether everything is saved now. */
  close(): void {
    if (this.#closed) return;
    this.#end();
    if (this.#joined && this.#updates.length) this.#flush();
    const seen = this.#seen, done = this.#joined && !this.#partial && this.#shared.isSaved();
    void this.#out.then(() => {
      if (done && this.#ws?.readyState === WebSocket.OPEN) this.#ws.send(JSON.stringify({ type: 'clean', seq: seen }));
      this.#ws?.close();
    });
  }
}
