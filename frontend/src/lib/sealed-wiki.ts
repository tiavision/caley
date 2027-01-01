// Encrypted wikis in the browser: the pages of a space whose titles and texts hazel-cms has only as ciphertext
// (src/lib/sealed.ts, backend/src/wiki/sealed.rs), read and written here in the shapes it gives readable ones, so the wiki page
// and its components show both alike. What the server cannot do without reading is done here: the search, "Linked from",
// the board, the links' addresses. The wiki actions (src/actions/wiki.ts) come here for a `space` that `wikiSealed` says is one.
//
// A page's id and its path are the same here, its random `slug`; what hazel-cms calls the page by (`node.server`) stays
// inside. The keys and the texts read are kept while the vault is open.
import type { CallContext } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';
import { parse, text as plainText, type Root } from '@tiaforge-ui/sinter-markdown';
import { getKeys, isUnlocked, onLock } from './pgp/session.ts';
import { unlockVault } from './pgp/unlock.ts';
import { localActiveDevice, readVault } from './pgp/vault.ts';
import { isLockedTheOldWay, lockWikiKey, openWikiKey, type EncryptedWiki } from './pgp/wiki-key.ts';
import * as people from './sealed-people.ts';
import { byRank, rank, searchable, snippet, stemsOf, wanted, type Rank, type Searchable, type Stem } from './sealed-search.ts';
import { importWikiKey, newSlug, newWikiKey, seal, sealHead, unseal, unsealHead, type SealedHead, type WikiKeys } from './sealed.ts';
import { sealedFileIds, sealedSpace, wikiConflict, wikiLockText, wikiSpaceId, wikiStage, wikiTrashed, type KeyAsk, type WikiCard, type WikiChange, type WikiHit, type WikiLock, type WikiLogged, type WikiNode, type WikiRecent, type WikiRevision, type WikiRevisionShown, type WikiSaved, type WikiShown, type WikiSpace, type WikiTrashed, type WikiTrashItem } from './wiki.ts';

const API = '/wiki-api/admin/api';
const PAGES = `${API}/collections/sealed`;
const WIKIS = '/api/wiki/encrypted';
/** How many pages a list has at most at a time. */
const LIST = '100';
/** Up to this many changed texts are asked for one by one, more with the whole list. */
const SINGLY = 10;
const HITS = 30;

interface Data { head: string; slug: string; body: string; files?: string[] }
interface Entry { id: string; rev: number; parent_id: string | null; updated_at: string; published_at: string | null; data: Data }
interface Listed { items: { id: string; rev: number; updated_at: string; data: Partial<Data> }[]; next: string | null }
interface Text { rev: number; title: string; body: string; ready?: Searchable }
/** A wiki's texts, by the pages' ids; `seq`: the last change of the wiki they are as new as (null: none is known). */
interface Texts { seq: number | null; all: Map<string, Text> }
type Node = WikiNode & { server: string; stage: string | null };

/** A wiki's keys, the newest first, and the number of that one. */
export interface Ring { keys: WikiKeys; generation: number }
/** What a list shows for a head that does not open. */
type Lost = () => SealedHead;

const rings = new Map<string, Ring>();
const texts = new Map<string, Texts>();
/** undefined: not asked for yet */
let stems: Stem | null | undefined;
onLock(() => {
  rings.clear();
  texts.clear();
  // (they remember the words they were asked for)
  stems = undefined;
});

export const id = (space: string) => wikiSpaceId(space) ?? '';
const url = (path: string, space: string, params: Record<string, string> = {}) =>
  `${PAGES}/${path}?${new URLSearchParams({ ...params, space: id(space) }).toString()}`;
const entryUrl = (server: string, space: string, more = '') => url(`entries/${encodeURIComponent(server)}${more}`, space);

/** The headers of a write; `ring`: of one that brings something encrypted with its newest key. */
export function headers(rev?: number, ring?: Ring): Record<string, string> {
  return { 'X-CMS-Request': '1', ...(rev === undefined ? {} : { 'If-Match': `"${rev}"` }), ...(ring ? { 'X-Wiki-Key': String(ring.generation) } : {}) };
}

/** What reads and writes: an action's or a resource's context. */
export type Request = Pick<CallContext, 'request'>;

async function wikiOf(space: string, ctx: Request): Promise<EncryptedWiki | undefined> {
  return ((await ctx.request(WIKIS)) as EncryptedWiki[]).find((w) => w.space === id(space));
}

/** Stores the user's own copy of the wiki's keys. */
async function keep(space: string, raws: Uint8Array[], generation: number, ctx: Request): Promise<void> {
  await ctx.request(`${WIKIS}/keys`, { method: 'PUT', body: { keys: [{ space, key: await lockWikiKey(space, raws, getKeys()), generation }] } });
}

/** The wiki's keys as the open vault finds them, or why it does not; `confirmed`: the fingerprint of an owner's key the user
 *  has just accepted. What an owner left is kept as a copy of the user's own once it counts. */
async function look(wiki: EncryptedWiki, ctx: Request, confirmed = ''): Promise<{ lock: WikiLock; asked?: KeyAsk; raws?: Uint8Array[] }> {
  const own = wiki.key ? await openWikiKey(wiki.space, wiki.key, getKeys()).catch((e) => e as Error) : null;
  if ((own as { stale?: boolean } | null)?.stale) throw own as Error;
  if (own && !(own instanceof Error) && wiki.key_generation === wiki.generation) {
    // (a key of the user's was made safe against quantum computers since: what fails is tried again the next time)
    if (await isLockedTheOldWay(wiki.key!, getKeys())) await keep(wiki.space, own, wiki.generation, ctx).catch((e) => console.warn('[wiki] a key stays locked as it was', e));
    return { lock: 'open', raws: own };
  }
  if (wiki.offer) {
    try {
      const { raws, asked } = await people.openOffer(wiki, ctx, confirmed);
      if (asked) return { lock: 'offer', asked };
      await keep(wiki.space, raws, wiki.generation, ctx);
      return { lock: 'open', raws };
    } catch (e) {
      if ((e as { stale?: boolean }).stale || typeof (e as { status?: number }).status === 'number') throw e;
      console.error('[wiki] the key an owner gave does not open', e);
      return { lock: 'waiting' };
    }
  }
  if (own instanceof Error) {
    console.error('[wiki] an encrypted wiki does not open', own);
    return { lock: 'broken' };
  }
  return { lock: own || wiki.role !== 'owner' || wiki.generation > 1 ? 'waiting' : 'unfinished' };
}

async function remember(space: string, raws: Uint8Array[], generation: number): Promise<Ring> {
  const ring = { keys: await importWikiKey(...raws), generation };
  // (the vault may have been locked meanwhile)
  if (isUnlocked()) rings.set(space, ring);
  return ring;
}

/** The wiki's keys; throws while the vault is locked or its keys do not open it. */
async function ringOf(space: string, ctx: Request): Promise<Ring> {
  const known = rings.get(space);
  if (known) return known;
  const wiki = await wikiOf(space, ctx);
  if (!isUnlocked() || !wiki) throw new Error(m.sealed_locked());
  const { lock, raws } = await look(wiki, ctx);
  if (!raws) throw new Error(wikiLockText(lock));
  return remember(space, raws, wiki.generation);
}

/** Whether the wiki has got a new key since `ring`, which is forgotten then. */
async function outdated(space: string, ring: Ring, ctx: Request): Promise<boolean> {
  if ((await wikiOf(space, ctx))?.generation === ring.generation) return false;
  rings.delete(space);
  return true;
}

/** The wiki's keys as they are now, asked for anew when there is a new one. */
export async function keysNow(space: string, ctx: Request): Promise<Ring> {
  const known = rings.get(space);
  if (known) await outdated(space, known, ctx);
  return ringOf(space, ctx);
}

/** `work` with the wiki's keys; again with the new ones when something did not open (it threw, or took `lost`) or was
 *  refused because somebody was taken out meanwhile. */
export async function withKeys<T>(space: string, ctx: Request, work: (ring: Ring, lost: Lost) => Promise<T>): Promise<T> {
  for (let again = false; ; again = true) {
    const ring = await ringOf(space, ctx);
    let missed = false;
    try {
      const done = await work(ring, () => {
        missed = true;
        return { title: m.sealed_unreadable(), stage: null };
      });
      if (!missed || again || !(await outdated(space, ring, ctx))) return done;
    } catch (e) {
      const { status, body } = e as { status?: number | null; body?: { code?: string } | null };
      if (again || (status && body?.code !== 'wiki_key_changed') || !(await outdated(space, ring, ctx))) throw e;
    }
  }
}

/** Whether the wiki can be read here, or why not. `confirmed`: see `look`. */
export async function lockOf(space: string, ctx: CallContext, confirmed = ''): Promise<{ lock: WikiLock; asked?: KeyAsk }> {
  if (!isUnlocked()) {
    const vault = await readVault();
    if (!vault) return { lock: 'vault' };
    return { lock: localActiveDevice(vault) ? 'locked' : 'device' };
  }
  const wiki = await wikiOf(space, ctx);
  if (wiki && rings.get(space)?.generation === wiki.generation) return { lock: 'open' };
  rings.delete(space);
  if (!wiki) return { lock: 'locked' };
  const { raws, ...found } = await look(wiki, ctx, confirmed);
  if (raws) await remember(space, raws, wiki.generation);
  return found;
}

/** Adds someone, takes someone out or makes a new key (src/lib/sealed-people.ts): whose keys the user has to confirm. */
export async function changePeople(space: string, what: WikiChange, confirmed: readonly string[], ctx: CallContext): Promise<KeyAsk[]> {
  if (!isUnlocked()) await unlockVault();
  const wiki = await wikiOf(space, ctx);
  const { lock, raws } = wiki ? await look(wiki, ctx) : { lock: 'locked' as const, raws: undefined };
  if (!wiki || !raws) throw new Error(wikiLockText(lock));
  const asks = await people.change(wiki, raws, what, confirmed, ctx);
  if (!asks.length && what.do !== 'add') rings.delete(space);
  return asks;
}

export async function leave(space: string, ctx: CallContext): Promise<void> {
  await ctx.request(`${WIKIS}/member?${new URLSearchParams({ space: id(space) }).toString()}`, { method: 'DELETE' });
  rings.delete(space);
  texts.delete(space);
}

/** Makes an encrypted wiki, unlocking the vault first; an ordinary error when it has no key to encrypt the wiki's to. */
export async function create(name: string, ctx: CallContext): Promise<WikiSpace> {
  if (!isUnlocked()) await unlockVault();
  const raw = newWikiKey();
  // (before anything is made: no wiki is to be there without a key)
  await lockWikiKey('', [raw], getKeys());
  const made = (await ctx.request(WIKIS, { method: 'POST', body: { name } })) as EncryptedWiki;
  try {
    await keep(made.space, [raw], made.generation, ctx);
  } catch (e) {
    await ctx.request(`${API}/spaces/${encodeURIComponent(made.space)}?force=true`, { method: 'DELETE', headers: headers() }).catch(() => null);
    throw e;
  }
  const space = sealedSpace(made.space);
  await remember(space, [raw], made.generation);
  return { id: space, name: made.name, personal: false, role: 'owner', sealed: true };
}

/** The pages, parents before their children. One whose title does not open says so; the others show. */
async function nodes(space: string, ctx: Request): Promise<Node[]> {
  const { items } = (await ctx.request(url('tree', space))) as { items: WikiNode[] };
  const slugs = new Map(items.map((n) => [n.id, n.slug]));
  return withKeys(space, ctx, ({ keys }, lost) => Promise.all(items.map(async (n) => {
    const head = await unsealHead(keys, id(space), n.slug, n.title ?? '').catch(lost);
    return {
      id: n.slug, slug: n.slug, path: n.slug, parent_id: n.parent_id ? slugs.get(n.parent_id) ?? null : null,
      title: head.title, stage: head.stage, depth: n.depth, children: n.children, server: n.id,
    };
  })));
}

export async function tree(space: string, ctx: CallContext): Promise<WikiNode[]> {
  return nodes(space, ctx);
}

/** What hazel-cms calls the page `slug`, or that itself, which it answers with a 404. */
export async function serverId(slug: string, space: string, ctx: Request): Promise<string> {
  return (await nodes(space, ctx)).find((n) => n.id === slug)?.server ?? slug;
}

async function opened(entry: Entry, space: string, ctx: Request): Promise<{ title: string; body: string; stage: string | null }> {
  const { slug } = entry.data;
  return withKeys(space, ctx, async ({ keys }) => {
    const [head, body] = await Promise.all([
      unsealHead(keys, id(space), slug, entry.data.head),
      unseal(keys, id(space), slug, 'body', entry.data.body),
    ]);
    return { ...head, body };
  });
}

async function saved(entry: Entry, space: string, ctx: Request): Promise<WikiSaved> {
  const { slug } = entry.data;
  return { id: slug, rev: entry.rev, path: slug, parent_id: entry.parent_id, data: { slug, ...(await opened(entry, space, ctx)) } };
}

async function entryOf(slug: string, space: string, ctx: Request): Promise<Entry> {
  const entry = (await ctx.request(entryUrl(await serverId(slug, space, ctx), space))) as Entry;
  if (entry.data.slug !== slug) throw new Error('another page than the one asked for');
  return entry;
}

/** The page as stored, to edit. */
export async function stored(slug: string, space: string, ctx: Request): Promise<WikiSaved> {
  return saved(await entryOf(slug, space, ctx), space, ctx);
}

const ENTRY = /^entry:([^~]+)/;

/** The parsed text with the addresses of the pages it links to. */
function linked(node: Root, space: string, there: ReadonlySet<string>): Root {
  const at = (n: { type: string; url?: string; children?: readonly unknown[] }): unknown => {
    const slug = n.url && ENTRY.exec(n.url)?.[1];
    const to = slug ? { url: there.has(slug) ? `/wiki/?space=${space}&path=${slug}` : '#missing' } : null;
    return n.children || to ? { ...n, ...to, ...(n.children ? { children: n.children.map((c) => at(c as typeof n)) } : {}) } : n;
  };
  return at(node as Parameters<typeof at>[0]) as Root;
}

/** The page to read. */
export async function read(slug: string, space: string, ctx: CallContext): Promise<WikiShown> {
  const pages = await nodes(space, ctx);
  const entry = (await ctx.request(entryUrl(pages.find((n) => n.id === slug)?.server ?? slug, space))) as Entry;
  if (entry.data.slug !== slug) throw new Error('another page than the one asked for');
  const { title, body, stage } = await opened(entry, space, ctx);
  const above: Node[] = [];
  for (let n = pages.find((p) => p.id === slug); n?.parent_id; ) {
    n = pages.find((p) => p.id === n!.parent_id);
    if (n) above.unshift(n);
  }
  return {
    id: slug, slug, path: slug, rev: entry.rev, parent_id: above.at(-1)?.id ?? null, published_at: entry.published_at ?? entry.updated_at, public: false,
    breadcrumbs: above.map((n) => ({ id: n.id, title: n.title ?? null, path: n.path })),
    data: { title, body, stage: wikiStage(stage) ?? undefined },
    md: { body: linked(parse(body), space, new Set(pages.map((p) => p.id))) },
  };
}

/** Sends a page with the files its text names, in a field the server can read: it deletes files that no page uses. A file
 *  that is not there (a link copied from another wiki, a file deleted before the page was saved) is left out of the field. */
async function sendWithFiles(body: string | undefined, send: (files: { files?: string[] }) => Promise<unknown>): Promise<Entry> {
  if (body === undefined) return (await send({})) as Entry;
  const files = sealedFileIds(body);
  for (;;) {
    try {
      return (await send({ files })) as Entry;
    } catch (e) {
      const { status, body: answer } = e as { status: number | null; body: { errors?: { path: string }[] } | null };
      const gone = status === 422 ? (answer?.errors ?? []).map((f) => /^\/data\/files\/(\d+)$/.exec(f.path)?.[1]) : [];
      if (!gone.length || gone.includes(undefined)) throw e;
      for (const i of gone.map(Number).sort((a, b) => b - a)) files.splice(i, 1);
    }
  }
}

/** Makes a page below `parent` ('' for the top level). */
export async function add(parent: string, data: { title: string; body?: string }, space: string, ctx: CallContext): Promise<WikiSaved> {
  const slug = newSlug(), parent_id = parent ? await serverId(parent, space, ctx) : null;
  const entry = await withKeys(space, ctx, async (ring) => {
    const [head, body] = await Promise.all([
      sealHead(ring.keys, id(space), slug, { title: data.title, stage: null }),
      seal(ring.keys, id(space), slug, 'body', data.body ?? ''),
    ]);
    return sendWithFiles(data.body ?? '', (files) =>
      ctx.request(url('entries', space), { method: 'POST', headers: headers(undefined, ring), body: { parent_id, data: { head, slug, body, ...files } } }));
  });
  return saved(entry, space, ctx);
}

/** Saves what changed of a page over its revision `rev`. A page changed meanwhile is the same 409 as a readable one's. */
export async function change(slug: string, rev: number, data: { title?: string; body?: string; stage?: string | null }, space: string, ctx: Request): Promise<WikiSaved> {
  const entry = await entryOf(slug, space, ctx);
  try {
    const after = await withKeys(space, ctx, async (ring) => {
      const sealed: Partial<Data> = {};
      if (data.title !== undefined || data.stage !== undefined) {
        // (title and status are one ciphertext: what is not given stays; if the page is not at `rev` any more, the save is refused)
        const now = await unsealHead(ring.keys, id(space), slug, entry.data.head);
        sealed.head = await sealHead(ring.keys, id(space), slug, { title: data.title ?? now.title, stage: data.stage === undefined ? now.stage : data.stage });
      }
      if (data.body !== undefined) sealed.body = await seal(ring.keys, id(space), slug, 'body', data.body);
      return sendWithFiles(data.body, (files) =>
        ctx.request(entryUrl(entry.id, space), { method: 'PATCH', headers: headers(rev, ring), body: { data: { ...sealed, ...files } } }));
    });
    return await saved(after, space, ctx);
  } catch (e) {
    const now = wikiConflict(e as { status: number | null; body: unknown });
    if (!now) throw e;
    throw Object.assign(new Error('conflict'), { status: 409, body: { current: await saved(now as unknown as Entry, space, ctx) } });
  }
}

export async function move(slug: string, parent: string, after: string, space: string, ctx: CallContext): Promise<void> {
  const pages = await nodes(space, ctx);
  const server = (of: string) => (of ? pages.find((n) => n.id === of)?.server ?? of : null);
  await ctx.request(entryUrl(server(slug)!, space, '/move'), { method: 'POST', headers: headers(), body: { parent_id: server(parent), after: server(after) } });
}

/** Puts pages in the trash, the last of them first. */
export async function remove(slugs: readonly string[], space: string, ctx: CallContext): Promise<void> {
  const pages = await nodes(space, ctx);
  for (const slug of [...slugs].reverse()) {
    const server = pages.find((n) => n.id === slug)?.server ?? slug;
    await ctx.request(`${entryUrl(server, space)}&force=true`, { method: 'DELETE', headers: headers() });
  }
}

export async function trash(space: string, ctx: CallContext): Promise<WikiTrashed[]> {
  const items: WikiTrashItem[] = [];
  for (let before: string | null = ''; before !== null; ) {
    const page = (await ctx.request(url('trash', space, before ? { limit: LIST, before } : { limit: LIST }))) as { items: WikiTrashItem[]; next: string | null };
    items.push(...page.items);
    before = page.next;
  }
  return withKeys(space, ctx, async ({ keys }, lost) => wikiTrashed(await Promise.all(items.map(async (t) => {
    const head = await unsealHead(keys, id(space), t.slug ?? '', t.title ?? '').catch(lost);
    return { ...t, title: head.title };
  }))));
}

/** Brings a page back from the trash (`item`: its id there). */
export async function untrash(item: string, space: string, ctx: CallContext): Promise<WikiSaved> {
  const entry = await ctx.request(url(`trash/${encodeURIComponent(item)}/restore`, space), { method: 'POST', headers: headers() });
  return saved(entry as Entry, space, ctx);
}

export async function erase(item: string, space: string, ctx: CallContext): Promise<void> {
  await ctx.request(url(`trash/${encodeURIComponent(item)}`, space), { method: 'DELETE', headers: headers() });
}

/** The last 100 versions of a page, newest first. */
export async function versions(slug: string, space: string, ctx: CallContext): Promise<WikiRevision[]> {
  const list = await ctx.request(url(`entries/${encodeURIComponent(await serverId(slug, space, ctx))}/revisions`, space, { limit: LIST }));
  return (list as { items: WikiRevision[] }).items;
}

export async function version(slug: string, rev: number, space: string, ctx: Request): Promise<WikiRevisionShown> {
  const at = `/revisions/${rev}`;
  const found = (await ctx.request(entryUrl(await serverId(slug, space, ctx), space, at))) as WikiRevision & { data: Data };
  const { title, body, stage } = await opened({ ...found, data: { ...found.data, slug } } as unknown as Entry, space, ctx);
  return { ...found, data: { title, body, stage: wikiStage(stage) ?? undefined } };
}

export async function restore(slug: string, old: number, rev: number, space: string, ctx: CallContext): Promise<WikiSaved> {
  const at = `/revisions/${old}/restore`;
  const entry = await ctx.request(entryUrl(await serverId(slug, space, ctx), space, at), { method: 'POST', headers: headers(rev) });
  return saved(entry as Entry, space, ctx);
}

/** Every page as the list gives it, with `fields`. */
async function listed(fields: string, space: string, ctx: CallContext): Promise<Listed['items']> {
  const items: Listed['items'] = [];
  for (let cursor: string | null = ''; cursor !== null; ) {
    const page = (await ctx.request(url('entries', space, { limit: LIST, fields, ...(cursor ? { cursor } : {}) }))) as Listed;
    items.push(...page.items);
    cursor = page.next;
  }
  return items;
}

/** The pages changed last. */
export async function recent(space: string, ctx: CallContext): Promise<WikiRecent[]> {
  const { items } = (await ctx.request(url('entries', space, { sort: '-updated_at', limit: '12', fields: 'head,slug' }))) as Listed;
  return withKeys(space, ctx, ({ keys }, lost) => Promise.all(items.map(async (p) => {
    const slug = p.data.slug ?? '', { title } = await unsealHead(keys, id(space), slug, p.data.head ?? '').catch(lost);
    return { id: slug, path: slug, updated_at: p.updated_at, data: { title } };
  })));
}

/** The log of changes with the pages' titles opened and named as the pages are here: by their slugs, the last part of the path. */
export async function openedLog(log: readonly WikiLogged[], space: string, ctx: CallContext): Promise<WikiLogged[]> {
  return withKeys(space, ctx, ({ keys }, lost) => Promise.all(log.map(async (c) => {
    const slug = c.path?.split('/').at(-1) ?? '';
    return { ...c, id: slug, title: c.title && slug ? (await unsealHead(keys, id(space), slug, c.title).catch(lost)).title : null };
  })));
}

/** The pages with a status, the last changed first. */
export async function board(space: string, ctx: CallContext): Promise<WikiCard[]> {
  const pages = await listed('head,slug', space, ctx);
  const cards = await withKeys(space, ctx, ({ keys }, lost) => Promise.all(pages.map(async (p) => {
    const slug = p.data.slug ?? '', head = await unsealHead(keys, id(space), slug, p.data.head ?? '').catch(lost), stage = wikiStage(head.stage);
    return stage && { id: slug, path: slug, title: head.title, stage, changed: p.updated_at };
  })));
  return cards.filter((c) => c !== null).sort((a, b) => b.changed.localeCompare(a.changed));
}

/** The number of the wiki's last change: while it stays the same, so do the pages. */
async function lastChange(space: string, ctx: CallContext): Promise<number | null> {
  const at = new URLSearchParams({ collections: 'sealed', limit: '1', space: id(space) }).toString();
  return ((await ctx.request(`${API}/changes?${at}`)) as { items: { seq: number }[] }).items[0]?.seq ?? null;
}

/** The texts of all pages, by id. Those read before are asked for again only once they have changed. */
async function allTexts(space: string, ctx: CallContext): Promise<Map<string, Text>> {
  // (asked for before the pages: a change made meanwhile is read the next time)
  const seq = await lastChange(space, ctx), had = texts.get(space);
  if (had && had.seq === seq) return had.all;
  const known = had?.all ?? new Map<string, Text>();
  const now = await listed(known.size ? 'slug' : 'head,slug,body', space, ctx);
  const changed = now.filter((p) => known.get(p.data.slug ?? '')?.rev !== p.rev);
  const fresh = !known.size ? now : changed.length > SINGLY
    ? await listed('head,slug,body', space, ctx)
    : await Promise.all(changed.map(async (p) => (await ctx.request(entryUrl(p.id, space))) as Entry));
  const all = new Map<string, Text>();
  for (const { data, rev } of now) {
    const text = known.get(data.slug ?? '');
    if (text?.rev === rev) all.set(data.slug ?? '', text);
  }
  let unread = false;
  await withKeys(space, ctx, ({ keys }, lost) => {
    unread = false;
    return Promise.all(fresh.map(async ({ rev, data }) => {
      const slug = data.slug ?? '';
      if (all.get(slug)?.rev === rev) return;
      try {
        const { title } = await unsealHead(keys, id(space), slug, data.head ?? '');
        all.set(slug, { rev, title, body: await unseal(keys, id(space), slug, 'body', data.body ?? '') });
      } catch {
        // (a page that does not open is not found by what it says, and is tried again the next time)
        unread = true;
        lost();
      }
    }));
  });
  if (isUnlocked()) texts.set(space, { seq: unread ? -1 : seq, all });
  return all;
}

/** The stems of the language the server's search is set to, if any; without them words are found as they are written. */
async function language(ctx: CallContext): Promise<Stem | null> {
  if (stems !== undefined) return stems;
  try {
    const { search_language } = (await ctx.request('/api/user')) as { search_language?: string | null };
    const found = await stemsOf(search_language ?? null);
    if (isUnlocked()) stems = found;
    return found;
  } catch (e) {
    ctx.signal?.throwIfAborted();
    console.warn('[wiki] the forms of words could not be loaded', e);
    return null;
  }
}

/** How long the texts are worked on before the page gets its turn, in ms. */
const TURN = 30;

/** The pages that hold every word of `q`, or another form of it, the best first (`byRank`). */
export async function search(q: string, space: string, ctx: CallContext): Promise<WikiHit[]> {
  if (!wanted(q, null).length) return [];
  const [all, stem] = await Promise.all([allTexts(space, ctx), language(ctx)]);
  const words = wanted(q, stem);
  const found: { slug: string; page: Searchable; rank: Rank }[] = [];
  let since = performance.now();
  for (const [slug, text] of all) {
    if (performance.now() - since > TURN) {
      await new Promise((go) => setTimeout(go));
      ctx.signal?.throwIfAborted();
      since = performance.now();
    }
    // (once for a text: reading its Markdown and finding the stems is what takes time)
    if (!text.ready || (stem && !text.ready.stems)) text.ready = searchable(text.title, plainText(parse(text.body)), stem);
    const r = rank(text.ready, words);
    if (r) found.push({ slug, page: text.ready, rank: r });
  }
  found.sort((a, b) => byRank(a.rank, b.rank) || a.page.title.localeCompare(b.page.title));
  return found.slice(0, HITS).map(({ slug, page }) => ({ id: slug, title: page.title, path: slug, snippet: { parts: snippet(page.text, words, stem) } }));
}

/** The pages that link to `slug`. */
export async function linkedFrom(slug: string, space: string, ctx: CallContext): Promise<{ id: string; title: string; path: string }[]> {
  const from = [...await allTexts(space, ctx)].filter(([of, { body }]) => of !== slug && body.includes(`entry:${slug}`));
  return from.map(([of, { title }]) => ({ id: of, title, path: of })).sort((a, b) => a.title.localeCompare(b.title));
}
