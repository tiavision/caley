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
import { lockWikiKey, openWikiKey, type EncryptedWiki } from './pgp/wiki-key.ts';
import { importWikiKey, newSlug, newWikiKey, seal, sealHead, searchWords, snippet, unseal, unsealHead } from './sealed.ts';
import { sealedFileIds, sealedSpace, wikiConflict, wikiSpaceId, wikiStage, wikiTrashed, type WikiCard, type WikiHit, type WikiLock, type WikiNode, type WikiRecent, type WikiRevision, type WikiRevisionShown, type WikiSaved, type WikiShown, type WikiSpace, type WikiTrashed, type WikiTrashItem } from './wiki.ts';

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
interface Text { rev: number; title: string; body: string }
type Node = WikiNode & { server: string; stage: string | null };

const keys = new Map<string, CryptoKey>();
const texts = new Map<string, Map<string, Text>>();
onLock(() => {
  keys.clear();
  texts.clear();
});

export const id = (space: string) => wikiSpaceId(space) ?? '';
const url = (path: string, space: string, params: Record<string, string> = {}) =>
  `${PAGES}/${path}?${new URLSearchParams({ ...params, space: id(space) }).toString()}`;
const entryUrl = (server: string, space: string, more = '') => url(`entries/${encodeURIComponent(server)}${more}`, space);

export function headers(rev?: number): Record<string, string> {
  return rev === undefined ? { 'X-CMS-Request': '1' } : { 'X-CMS-Request': '1', 'If-Match': `"${rev}"` };
}

async function wikis(ctx: Pick<CallContext, 'request'>): Promise<EncryptedWiki[]> {
  return (await ctx.request(WIKIS)) as EncryptedWiki[];
}

/** The wiki's key; throws while the vault is locked or its keys do not open it. */
export async function keyOf(space: string, ctx: Pick<CallContext, 'request'>): Promise<CryptoKey> {
  const known = keys.get(space);
  if (known) return known;
  const message = (await wikis(ctx)).find((w) => w.space === id(space))?.key;
  if (!isUnlocked() || !message) throw new Error(m.sealed_locked());
  const key = await importWikiKey(await openWikiKey(id(space), message, getKeys()));
  // (the vault may have been locked meanwhile)
  if (isUnlocked()) keys.set(space, key);
  return key;
}

/** Whether the wiki can be read here, or why not. */
export async function lockOf(space: string, ctx: CallContext): Promise<WikiLock> {
  if (!isUnlocked()) {
    const vault = await readVault();
    if (!vault) return 'vault';
    return localActiveDevice(vault) ? 'locked' : 'device';
  }
  if (keys.has(space)) return 'open';
  const wiki = (await wikis(ctx)).find((w) => w.space === id(space));
  if (wiki && !wiki.key) return 'unfinished';
  try {
    await keyOf(space, ctx);
    return 'open';
  } catch (e) {
    if ((e as { stale?: boolean }).stale) throw e;
    console.error('[wiki] an encrypted wiki does not open', e);
    return 'broken';
  }
}

/** Makes an encrypted wiki, unlocking the vault first; an ordinary error when it has no key to encrypt the wiki's to. */
export async function create(name: string, ctx: CallContext): Promise<WikiSpace> {
  if (!isUnlocked()) await unlockVault();
  const raw = newWikiKey();
  // (before anything is made: no wiki is to be there without a key)
  await lockWikiKey('', raw, getKeys());
  const made = (await ctx.request(WIKIS, { method: 'POST', body: { name } })) as EncryptedWiki;
  try {
    const key = await lockWikiKey(made.space, raw, getKeys());
    await ctx.request(`${WIKIS}/keys`, { method: 'PUT', body: { keys: [{ space: made.space, key }] } });
  } catch (e) {
    await ctx.request(`${API}/spaces/${encodeURIComponent(made.space)}?force=true`, { method: 'DELETE', headers: headers() }).catch(() => null);
    throw e;
  }
  const space = sealedSpace(made.space);
  keys.set(space, await importWikiKey(raw));
  return { id: space, name: made.name, personal: false, role: 'owner', sealed: true };
}

const lost = () => ({ title: m.sealed_unreadable(), stage: null });

/** The pages, parents before their children. One whose title does not open says so; the others show. */
async function nodes(space: string, ctx: CallContext): Promise<Node[]> {
  const key = await keyOf(space, ctx);
  const { items } = (await ctx.request(url('tree', space))) as { items: WikiNode[] };
  const slugs = new Map(items.map((n) => [n.id, n.slug]));
  return Promise.all(items.map(async (n) => {
    const head = await unsealHead(key, id(space), n.slug, n.title ?? '').catch(lost);
    return {
      id: n.slug, slug: n.slug, path: n.slug, parent_id: n.parent_id ? slugs.get(n.parent_id) ?? null : null,
      title: head.title, stage: head.stage, depth: n.depth, children: n.children, server: n.id,
    };
  }));
}

export async function tree(space: string, ctx: CallContext): Promise<WikiNode[]> {
  return nodes(space, ctx);
}

/** What hazel-cms calls the page `slug`, or that itself, which it answers with a 404. */
async function serverId(slug: string, space: string, ctx: CallContext): Promise<string> {
  return (await nodes(space, ctx)).find((n) => n.id === slug)?.server ?? slug;
}

async function opened(entry: Entry, space: string, ctx: CallContext): Promise<{ title: string; body: string; stage: string | null }> {
  const key = await keyOf(space, ctx), { slug } = entry.data;
  const [head, body] = await Promise.all([
    unsealHead(key, id(space), slug, entry.data.head),
    unseal(key, id(space), slug, 'body', entry.data.body),
  ]);
  return { ...head, body };
}

async function saved(entry: Entry, space: string, ctx: CallContext): Promise<WikiSaved> {
  const { slug } = entry.data;
  return { id: slug, rev: entry.rev, path: slug, parent_id: entry.parent_id, data: { slug, ...(await opened(entry, space, ctx)) } };
}

async function entryOf(slug: string, space: string, ctx: CallContext): Promise<Entry> {
  const entry = (await ctx.request(entryUrl(await serverId(slug, space, ctx), space))) as Entry;
  if (entry.data.slug !== slug) throw new Error('another page than the one asked for');
  return entry;
}

/** The page as stored, to edit. */
export async function stored(slug: string, space: string, ctx: CallContext): Promise<WikiSaved> {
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
  const key = await keyOf(space, ctx), slug = newSlug();
  const parent_id = parent ? await serverId(parent, space, ctx) : null;
  const [head, body] = await Promise.all([
    sealHead(key, id(space), slug, { title: data.title, stage: null }),
    seal(key, id(space), slug, 'body', data.body ?? ''),
  ]);
  const entry = await sendWithFiles(data.body ?? '', (files) =>
    ctx.request(url('entries', space), { method: 'POST', headers: headers(), body: { parent_id, data: { head, slug, body, ...files } } }));
  return saved(entry, space, ctx);
}

/** Saves what changed of a page over its revision `rev`. A page changed meanwhile is the same 409 as a readable one's. */
export async function change(slug: string, rev: number, data: { title?: string; body?: string; stage?: string | null }, space: string, ctx: CallContext): Promise<WikiSaved> {
  const key = await keyOf(space, ctx), entry = await entryOf(slug, space, ctx);
  const sealed: Partial<Data> = {};
  if (data.title !== undefined || data.stage !== undefined) {
    // (title and status are one ciphertext: what is not given stays; if the page is not at `rev` any more, the save is refused)
    const now = await unsealHead(key, id(space), slug, entry.data.head);
    sealed.head = await sealHead(key, id(space), slug, { title: data.title ?? now.title, stage: data.stage === undefined ? now.stage : data.stage });
  }
  if (data.body !== undefined) sealed.body = await seal(key, id(space), slug, 'body', data.body);
  try {
    const after = await sendWithFiles(data.body, (files) =>
      ctx.request(entryUrl(entry.id, space), { method: 'PATCH', headers: headers(rev), body: { data: { ...sealed, ...files } } }));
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
  const key = await keyOf(space, ctx), items: WikiTrashItem[] = [];
  for (let before: string | null = ''; before !== null; ) {
    const page = (await ctx.request(url('trash', space, before ? { limit: LIST, before } : { limit: LIST }))) as { items: WikiTrashItem[]; next: string | null };
    items.push(...await Promise.all(page.items.map(async (t) => {
      const head = await unsealHead(key, id(space), t.slug ?? '', t.title ?? '').catch(lost);
      return { ...t, title: head.title };
    })));
    before = page.next;
  }
  return wikiTrashed(items);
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

export async function version(slug: string, rev: number, space: string, ctx: CallContext): Promise<WikiRevisionShown> {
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
  const key = await keyOf(space, ctx);
  const { items } = (await ctx.request(url('entries', space, { sort: '-updated_at', limit: '12', fields: 'head,slug' }))) as Listed;
  return Promise.all(items.map(async (p) => {
    const slug = p.data.slug ?? '', { title } = await unsealHead(key, id(space), slug, p.data.head ?? '').catch(lost);
    return { id: slug, path: slug, updated_at: p.updated_at, data: { title } };
  }));
}

/** The pages with a status, the last changed first. */
export async function board(space: string, ctx: CallContext): Promise<WikiCard[]> {
  const key = await keyOf(space, ctx);
  const cards = await Promise.all((await listed('head,slug', space, ctx)).map(async (p) => {
    const slug = p.data.slug ?? '', head = await unsealHead(key, id(space), slug, p.data.head ?? '').catch(lost), stage = wikiStage(head.stage);
    return stage && { id: slug, path: slug, title: head.title, stage, changed: p.updated_at };
  }));
  return cards.filter((c) => c !== null).sort((a, b) => b.changed.localeCompare(a.changed));
}

/** The texts of all pages, by id. Those read before are asked for again only once they have changed. */
async function allTexts(space: string, ctx: CallContext): Promise<Map<string, Text>> {
  const key = await keyOf(space, ctx), known = texts.get(space) ?? new Map<string, Text>();
  const now = await listed('slug', space, ctx);
  const changed = now.filter((p) => known.get(p.data.slug ?? '')?.rev !== p.rev);
  const fresh = changed.length > SINGLY
    ? await listed('head,slug,body', space, ctx)
    : await Promise.all(changed.map(async (p) => (await ctx.request(entryUrl(p.id, space))) as Entry));
  const all = new Map<string, Text>();
  for (const { data, rev } of now) {
    const text = known.get(data.slug ?? '');
    if (text?.rev === rev) all.set(data.slug ?? '', text);
  }
  await Promise.all(fresh.map(async ({ rev, data }) => {
    const slug = data.slug ?? '';
    if (all.get(slug)?.rev === rev) return;
    try {
      const { title } = await unsealHead(key, id(space), slug, data.head ?? '');
      all.set(slug, { rev, title, body: await unseal(key, id(space), slug, 'body', data.body ?? '') });
    } catch {
      // (a page that does not open is not found by what it says)
    }
  }));
  if (isUnlocked()) texts.set(space, all);
  return all;
}

/** The pages that hold every word of `q`, those with all of them in the title first. */
export async function search(q: string, space: string, ctx: CallContext): Promise<WikiHit[]> {
  const words = searchWords(q);
  if (!words.length) return [];
  const holds = (text: string) => {
    const low = text.toLocaleLowerCase();
    return words.every((w) => low.includes(w));
  };
  const found: { hit: WikiHit; first: boolean }[] = [];
  for (const [slug, { title, body }] of await allTexts(space, ctx)) {
    // (the Markdown first: reading it is what takes time)
    if (!holds(`${title}\n${body}`)) continue;
    const text = plainText(parse(body));
    if (!holds(`${title}\n${text}`)) continue;
    found.push({ first: holds(title), hit: { id: slug, title, path: slug, snippet: { parts: snippet(text, words) } } });
  }
  found.sort((a, b) => Number(b.first) - Number(a.first) || a.hit.title.localeCompare(b.hit.title));
  return found.slice(0, HITS).map((f) => f.hit);
}

/** The pages that link to `slug`. */
export async function linkedFrom(slug: string, space: string, ctx: CallContext): Promise<{ id: string; title: string; path: string }[]> {
  const from = [...await allTexts(space, ctx)].filter(([of, { body }]) => of !== slug && body.includes(`entry:${slug}`));
  return from.map(([of, { title }]) => ({ id: of, title, path: of })).sort((a, b) => a.title.localeCompare(b.title));
}
