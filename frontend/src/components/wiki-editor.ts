// The script of <wiki-editor>: live editing. While the editor is open, its title and text are one shared text with
// everyone else who edits the page (@tiavision/hazel-cms-live, a WebSocket to hazel-cms), whose changes and cursors come
// in as they type. Without one (`unavailable`: a proxy that passes no WebSockets, say) the editor saves by itself.
import type { LiveContent, LiveCursors, LiveSession } from '@tiavision/hazel-cms-live';
import { setLiveEditor } from '../lib/wiki-live.ts';
import { wikiSealed, type WikiSaved } from '../lib/wiki.ts';
import { WikiEditorComponent } from './wiki-editor.html';

const API = '/wiki-api/admin/api';

const content = (page: WikiSaved): LiveContent => ({ data: page.data, parent: page.parent_id ?? '', type: '' });

export class WikiEditor extends WikiEditorComponent {
  #session: LiveSession | null = null;
  #says: LiveContent = { data: {}, parent: '', type: '' };
  #cursors: LiveCursors = {};
  #package: typeof import('@tiavision/hazel-cms-live') | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #closed = false;
  #met = false;

  connected() {
    // (the server would have to read what is typed)
    if (wikiSealed(this.props.space)) return;
    this.#says = content(this.props.page);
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

  async #open(): Promise<void> {
    try {
      this.#package = await import('@tiavision/hazel-cms-live');
    } catch {
      return;   // saved without it
    }
    if (this.#closed) return;
    const { LiveSession, applied, liveUrl } = this.#package;
    const session = new LiveSession({
      url: liveUrl(API, { collection: 'pages', id: this.props.page.id, space: this.props.space }),
      base: content(this.props.page),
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
      },
      onCursors: (all) => {
        this.#cursors = all;
        this.#mark();
      },
    });
    this.#session = session;
    setLiveEditor({
      get joined() { return session.joined; },
      save: (title, body, request) => session.save<WikiSaved>(this.#with(title, body), { request }),
      discard: (request) => session.discard(request),
    });
  }

  #with(title: string, body: string): LiveContent {
    return { ...this.#says, data: { ...this.#says.data, title, body } };
  }

  /** What the editor says now. */
  #now(): LiveContent {
    return this.#with(this.state.name, this.state.draft);
  }

  #typed = () => {
    this.#timer ??= setTimeout(() => {
      this.#timer = undefined;
      this.#says = this.#now();
      this.#session?.edit(this.#says);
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
    const answer = await fetch(`${API}/collections/pages/entries/${encodeURIComponent(page.id)}${space ? `?space=${encodeURIComponent(space)}` : ''}`).catch(() => null);
    if (!answer?.ok || this.#closed) return;
    this.state.base = (await answer.json()) as WikiSaved;
    this.state.found = false;
  }
}
