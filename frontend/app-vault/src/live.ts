// A wiki page written together with others, for the app's editor: the web's session (@tiavision/hazel-cms-live, and
// src/lib/sealed-live.ts in an encrypted wiki), as src/components/wiki-editor.ts holds it. The editor is the app's own,
// on another thread, so the two say how far they have seen each other: a change of the others has a number (`n`), an edit
// names the last one it stands on (`seen`). An edit from before a change is let go: the app puts the change into its text
// and sends that (core's Together.kt).
import { applied, colorsOf, cursorsIn, LiveError, LiveSession, liveUrl, type LiveContent, type LiveCursors, type LiveRequest, type LiveSocket, type LiveState } from '@tiavision/hazel-cms-live';
import { textChanges } from '@tiavision/sinter-richtext';
import type { CallContext } from '@tiaforge-ui/sinter';
import { SealedLive } from '../../src/lib/sealed-live.ts';
import { wikiSealed, type WikiSaved } from '../../src/lib/wiki.ts';

const API = '/wiki-api/admin/api';
/** How long what was typed has to stand before the app is told that the server has it. */
const KEPT = 250;

export type Place = { from: number; to: number } | null;
interface Text { title: string; body: string }
/** `live`: the app's name for it; `base`: what the text is an edit of. */
export interface Opening extends Text { live: string; space: string; page: string; base: Text }
export interface Edit extends Text { no: number; seen: number; at: Place }

class Together {
  readonly name: string;
  readonly #space: string;
  readonly #page: string;
  #says: Text;
  /** The page's other fields, which are nobody's to edit here. */
  #rest: LiveContent = { data: {}, parent: '', type: '' };
  #session: LiveSession | null = null;
  #sealed: SealedLive | null = null;
  #cursors: LiveCursors = {};
  #state: LiveState = { status: 'connecting', people: [] };
  #n = 0;
  #no = 0;
  /** Changes the server has not said it has, of a connection that is there. */
  #unheard = 0;
  #ready = false;
  #kept: ReturnType<typeof setTimeout> | undefined;
  #closed = false;
  /** The page as last saved, as far as is known here. */
  #last: WikiSaved | null = null;

  /** @param before the same page's text before the app was left for a while */
  constructor(o: Opening, ctx: CallContext, before: Together | null) {
    [this.name, this.#space, this.#page] = [o.live, o.space, o.page];
    this.#says = { title: o.title, body: o.body };
    this.#open(o.base, ctx, before).catch((e: unknown) => {
      console.error('[wiki] no live editing', e);
      if (!this.#closed) this.#tell('state', { status: 'ended', reason: 'unavailable', people: [] });
    });
  }

  get isSealed(): boolean {
    return wikiSealed(this.#space);
  }

  #tell(type: string, what: object): void {
    window.app.live(this.name, JSON.stringify({ type, ...what }));
  }

  async #open(base: Text, ctx: CallContext, before: Together | null): Promise<void> {
    const url = `${API}/collections/pages/entries/${encodeURIComponent(this.#page)}${this.#space ? `?space=${encodeURIComponent(this.#space)}` : ''}`;
    if (this.isSealed) {
      const { stored } = await import('../../src/lib/sealed-wiki.ts');
      const page = await stored(this.#page, this.#space, ctx);
      this.#sealed = await SealedLive.of(page, this.#space, ctx);
      this.stored = () => this.#sealed!.stored();
      this.#saved(page);
    } else {
      this.stored = async (c) => (await c.request(url)) as WikiSaved;
      const page = await this.stored(ctx);
      this.#rest = { data: page.data, parent: page.parent_id ?? '', type: '' };
      this.#saved(page);
    }
    if (this.#closed) return;
    const sealed = this.#sealed;
    // (saved since, what was typed then is not to be taken back)
    const resume = before?.#session && !differs(before.#last!, this.#last!) ? before.#session : null;
    this.#session = new LiveSession({
      ...(resume ? { resume } : {}),
      url: sealed?.url() ?? liveUrl(API, { collection: 'pages', id: this.#page, space: this.#space }),
      socket: (to) => this.#watched(sealed ? sealed.socket() : (new WebSocket(to) as LiveSocket)),
      base: this.#content(base),
      content: this.#content(this.#says),
      onChange: (change) => {
        const from = this.#says, to = applied(this.#content(from), change).data;
        this.#says = { title: String(to.title ?? ''), body: String(to.body ?? '') };
        const changes = textChanges(from.body, this.#says.body);
        if (changes.length || from.title !== this.#says.title) this.#tell('change', { n: ++this.#n, no: this.#no, from, title: this.#says.title, changes });
      },
      onState: (state) => {
        this.#state = state;
        this.#ready = state.status === 'live';
        this.#people();
        this.#settle();
      },
      onCursors: (all) => {
        this.#cursors = all;
        this.#people();
      },
    });
  }

  /** The page as stored. */
  stored: (ctx: CallContext) => Promise<WikiSaved> = () => Promise.reject(new Error('not open'));

  #saved(page: WikiSaved): void {
    if (this.#last && page.rev > this.#last.rev && differs(page, this.#last)) this.#session?.saved(this.#content({ title: page.data.title, body: page.data.body ?? '' }));
    if (page.rev >= (this.#last?.rev ?? 0)) this.#last = page;
    this.#tell('page', { page: { id: page.id, rev: page.rev, parent_id: page.parent_id, data: { title: page.data.title, body: page.data.body ?? '' } } });
  }

  #content({ title, body }: Text): LiveContent {
    return { ...this.#rest, data: { ...this.#rest.data, title, body } };
  }

  /** The session's connection, to know when the server has everything. */
  #watched(socket: LiveSocket): LiveSocket {
    this.#unheard = 0;
    this.#ready = false;
    const through: LiveSocket = {
      get binaryType() { return socket.binaryType; },
      set binaryType(type) { socket.binaryType = type; },
      onmessage: null,
      onclose: null,
      send: (data) => {
        if (typeof data !== 'string') this.#unheard++;
        socket.send(data);
      },
      close: () => socket.close(),
    };
    socket.onmessage = (m) => {
      if (typeof m.data === 'string' && (JSON.parse(m.data) as { type: string }).type === 'got') {
        this.#unheard = Math.max(0, this.#unheard - 1);
        this.#settle();
      }
      through.onmessage?.(m);
    };
    socket.onclose = (why) => {
      this.#ready = false;
      through.onclose?.(why);
    };
    return through;
  }

  #settle(): void {
    clearTimeout(this.#kept);
    this.#kept = setTimeout(() => {
      if (this.#ready && !this.#unheard && !this.#closed) this.#tell('kept', this.#says);
    }, KEPT);
  }

  #people(): void {
    const cursors = cursorsIn(this.#cursors, 'body', this.#says.body);
    const colors = colorsOf(this.#state.people);
    this.#tell('state', {
      status: this.#state.status, reason: this.#state.reason ?? '', no: this.#no,
      people: this.#state.people.map((p) => ({ name: p.name ?? '', color: cursors.find((c) => c.id === String(p.connection))?.color ?? colors.get(p.connection) })),
      cursors,
    });
  }

  /** Whether an edit stands on everything the others wrote; it is what the text says then. */
  edit({ no, seen, title, body, at }: Edit): boolean {
    if (seen < this.#n) return false;
    if (no > this.#no) {
      this.#no = no;
      this.#says = { title, body };
      this.#session?.edit(this.#content(this.#says));
      this.point({ no, seen, at });
      if (this.#session) this.#people();
      this.#settle();
    }
    return true;
  }

  point({ no, seen, at }: { no: number; seen: number; at: Place }): void {
    if (seen === this.#n && no === this.#no) this.#session?.point(at && { field: 'body', ...at });
  }

  async look(ctx: CallContext): Promise<void> {
    const page = await this.stored(ctx);
    if (this.#closed) return;
    this.#saved(page);
    await this.#sealed?.take(page);
  }

  #request(ctx: CallContext): LiveRequest {
    return this.#sealed?.request(ctx) ?? ((url, init) => ctx.request(url, init));
  }

  /** `again`: others changed the text meanwhile; `alone`: there is no shared text, the app saves by itself. */
  async save(edit: Edit, ctx: CallContext): Promise<{ again?: boolean; alone?: boolean; page?: WikiSaved }> {
    if (!this.#session?.joined) return { alone: true };
    if (!this.edit(edit)) return { again: true };
    try {
      return { page: await this.#session.save<WikiSaved>(this.#content(this.#says), { request: this.#request(ctx) }) };
    } catch (e) {
      if (e instanceof LiveError && e.code === 'not_connected') return { alone: true };
      throw e;
    }
  }

  /** Takes back what was typed on this phone, or `all` that anybody typed since the last version. `left`: unsaved text of others is still there. */
  async discard(edit: Edit & { all: boolean }, ctx: CallContext): Promise<{ again?: boolean; left?: boolean }> {
    if (!this.#session?.joined) return {};
    if (!this.edit(edit)) return { again: true };
    if (edit.all) {
      await this.#session.discard(this.#request(ctx));
      return {};
    }
    this.#session.withdraw();
    const { title, body } = this.#last!.data;
    return { left: this.#says.title !== title || this.#says.body !== (body ?? '') };
  }

  isOf(what: Opening): boolean {
    return this.#page === what.page && this.#space === what.space;
  }

  close(): void {
    this.#closed = true;
    clearTimeout(this.#kept);
    this.#session?.close();
  }
}

const differs = (a: WikiSaved, b: WikiSaved) => a.data.title !== b.data.title || (a.data.body ?? '') !== (b.data.body ?? '');

/** One page is written at a time. */
let now: Together | null = null;
/** The one closed last: the app closes it whenever it is left, and goes on with it after. */
let before: Together | null = null;

export function open(what: Opening, ctx: CallContext): void {
  close();
  now = new Together(what, ctx, before?.isOf(what) ? before : null);
  before = null;
}

export function close(name?: string): void {
  if (name && now?.name !== name) return;
  if (!now) return;
  now.close();
  [before, now] = [now, null];
}

/** The vault locks: nothing of an encrypted page stays. */
export function locked(): void {
  if (now?.isSealed) close();
  if (before?.isSealed) before = null;
}

export const edit = (what: Edit): void => void now?.edit(what);
export const point = (what: { no: number; seen: number; at: Place }): void => now?.point(what);
export const look = async (ctx: CallContext): Promise<void> => now?.look(ctx);
export const save = async (what: Edit, ctx: CallContext) => (now ? now.save(what, ctx) : { alone: true });
export const discard = async (what: Edit & { all: boolean }, ctx: CallContext) => (now ? now.discard(what, ctx) : {});
