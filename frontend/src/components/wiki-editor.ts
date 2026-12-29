// The script of <wiki-editor>: live editing. While the editor is open, its title and text are one shared text with
// everyone else who edits the page (@tiavision/hazel-cms-live, a WebSocket to hazel-cms), whose changes and cursors come
// in as they type; in an encrypted wiki src/lib/sealed-live.ts is between the two. Without one (`unavailable`: a proxy that passes no WebSockets, say) the editor saves by itself.
import type { LiveContent, LiveCursors, LiveRequest, LiveSession } from '@tiavision/hazel-cms-live';
import type { SealedLive } from '../lib/sealed-live.ts';
import { request } from '../lib/api.ts';
import { setLiveEditor } from '../lib/wiki-live.ts';
import { wikiSealed, type WikiSaved } from '../lib/wiki.ts';
import { WikiEditorComponent } from './wiki-editor.html';

const API = '/wiki-api/admin/api';

export class WikiEditor extends WikiEditorComponent {
  #session: LiveSession | null = null;
  /** In an encrypted wiki: what encrypts, and saves. */
  #sealed: SealedLive | null = null;
  #says: LiveContent = { data: {}, parent: '', type: '' };
  #cursors: LiveCursors = {};
  #package: typeof import('@tiavision/hazel-cms-live') | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #closed = false;
  #met = false;

  connected() {
    this.#says = this.#content(this.props.page);
    // (on the root, after the fields' own handlers wrote the state)
    for (const type of ['input', 'change']) this.root.addEventListener(type, this.#typed);
    this.root.addEventListener('cursor', this.#pointed);
    void this.#open();
  }

  // The page was saved by someone else: what counts as unsaved is what differs from that.
  propsChanged() {
    if (this.#session?.joined && this.props.rev > this.state.base.rev) void this.#rebase();
  }

  disconnected() {
    this.#closed = true;
    clearTimeout(this.#timer);
    this.#session?.close();
    if (this.#session) setLiveEditor(null);
  }

  /** What the shared text has of the page: of an encrypted one its title and text, no more. */
  #content(page: WikiSaved): LiveContent {
    if (wikiSealed(this.props.space)) return { data: { title: page.data.title, body: page.data.body ?? '' }, parent: '', type: '' };
    return { data: page.data, parent: page.parent_id ?? '', type: '' };
  }

  async #open(): Promise<void> {
    const { page, space } = this.props;
    try {
      this.#package = await import('@tiavision/hazel-cms-live');
      // (it reaches openpgp, which an ordinary wiki does without)
      if (wikiSealed(space)) this.#sealed = await (await import('../lib/sealed-live.ts')).SealedLive.of(page, space, { request });
    } catch (e) {
      console.error('[wiki] no live editing', e);
      this.state.live = { status: 'ended', people: [], reason: 'unavailable' };
      return;   // saved without it
    }
    if (this.#closed) return;
    const { LiveSession, applied, liveUrl } = this.#package;
    const sealed = this.#sealed;
    const session = new LiveSession({
      url: sealed?.url() ?? liveUrl(API, { collection: 'pages', id: page.id, space }),
      ...(sealed ? { socket: sealed.socket } : {}),
      base: this.#content(page),
      content: this.#now(),
      onChange: (change) => {
        this.#says = applied(this.#now(), change);
        this.state.name = String(this.#says.data.title ?? '');
        this.state.draft = String(this.#says.data.body ?? '');
        this.#mark();
      },
      onState: (live) => {
        // what was typed before and never saved is in the text again
        if (live.status === 'live' && !this.#met) {
          this.#met = true;
          this.state.found = !live.people.length && this.state.draft !== (this.state.base.data.body ?? '');
        }
        this.state.live = live;
        this.#own();
      },
      onCursors: (all) => {
        this.#cursors = all;
        this.#mark();
      },
    });
    this.#session = session;
    const by = (ctx: Parameters<SealedLive['request']>[0]): LiveRequest => sealed?.request(ctx) ?? ((url, init) => ctx.request(url, init));
    setLiveEditor({
      get joined() { return session.joined; },
      save: (title, body, ctx) => session.save<WikiSaved>(this.#with(title, body), { request: by(ctx) }),
      discard: async (ctx, all) => {
        if (all) await session.discard(by(ctx));
        else {
          this.#says = this.#now();
          session.edit(this.#says);
          session.withdraw();
        }
        this.#own();
        return !all && this.#differs(this.#says.data, this.state.base.data);
      },
    });
  }

  #with(title: string, body: string): LiveContent {
    return { ...this.#says, data: { ...this.#says.data, title, body } };
  }

  /** What the editor says now. */
  #now(): LiveContent {
    return this.#with(this.state.name, this.state.draft);
  }

  /** Whether Cancel has something of this editor's to take back; without a shared text all of it is. */
  #own(): void {
    this.state.mine = !this.#session?.joined || this.#session.wrote;
  }

  #differs(a: LiveContent['data'], b: LiveContent['data']): boolean {
    return a.title !== b.title || (a.body ?? '') !== (b.body ?? '');
  }

  /** The page as saved by someone else; its text is a version now, unless only something beside it changed. */
  #saved(page: WikiSaved): void {
    if (this.#differs(page.data, this.state.base.data)) this.#session?.saved(this.#content(page));
    this.state.base = page;
    this.state.found = false;
    this.#own();
  }

  #typed = () => {
    this.#timer ??= setTimeout(() => {
      this.#timer = undefined;
      this.#says = this.#now();
      this.#session?.edit(this.#says);
      this.#own();
      this.#mark();
    });
  };

  #pointed = (e: Event) => {
    const at = (e as CustomEvent<{ from: number; to: number } | null>).detail;
    this.#session?.point(at && { field: 'body', from: at.from, to: at.to });
  };

  /** The others' cursors, in the text as it is now. */
  #mark(): void {
    if (this.#package) this.state.cursors = this.#package.cursorsIn(this.#cursors, 'body', this.state.draft);
  }

  async #rebase(): Promise<void> {
    const { page, space } = this.props;
    if (this.#sealed) {
      const now = await this.#sealed.stored().catch(() => null);
      if (!now || this.#closed) return;
      this.#saved(now);
      return this.#sealed.take(now);
    }
    const answer = await fetch(`${API}/collections/pages/entries/${encodeURIComponent(page.id)}${space ? `?space=${encodeURIComponent(space)}` : ''}`).catch(() => null);
    if (!answer?.ok || this.#closed) return;
    this.#saved((await answer.json()) as WikiSaved);
  }
}
