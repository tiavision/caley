// The wiki page (wiki/index.html and its components, src/components/wiki-*.html): the page tree, moves, links.
// Pure functions (sinter helpers); the requests that need a header are in src/actions/wiki.ts.
//
// Which wiki a page shows is its URL's `space`: `/wiki/?path=…` is always the user's own, `/wiki/?space=<id>&path=…` one
// shared with others. `space` is '' for the user's own everywhere here, and left out of its requests.
import { m } from '@tiaforge-ui/sinter/messages';
import { text as plainText, type Root } from '@tiaforge-ui/sinter-markdown';
import type { RtLanguage, RtSize, RtText } from '@tiavision/sinter-richtext';
import { pagePath } from './locale-path.ts';

/** A page in the tree (GET …/pages/tree: parents before their children, siblings in their order). */
export interface WikiNode {
  id: string;
  parent_id?: string | null;
  title?: string | null;
  slug: string;
  path: string;
  depth: number;
  children: number;
  public?: boolean | null;
}

/** A wiki the user is in: their own (`personal`), or one shared with others and what they may do there. */
export interface WikiSpace {
  id: string;
  name: string;
  personal: boolean;
  role?: WikiRole | null;
  /** an encrypted wiki */
  sealed?: boolean;
  /** an encrypted wiki somebody has left since its key was made (src/lib/sealed-people.ts) */
  renew?: boolean;
}

// ── Encrypted wikis (src/lib/sealed-wiki.ts) ──────────────────────────────────────────────────────────────
// Their `space` is marked as such, everywhere in the app and in its URLs: hazel-cms knows no space of that name, so a request
// that forgets the difference finds nothing and stores nothing.

const SEALED = 'e.';

/** Whether `space` is an encrypted wiki. */
export function wikiSealed(space: string | null | undefined): boolean {
  return !!space?.startsWith(SEALED);
}

/** What hazel-cms calls the space; null for the user's own wiki. */
export function wikiSpaceId(space: string | null | undefined): string | null {
  return (wikiSealed(space) ? space!.slice(SEALED.length) : space) || null;
}

export const sealedSpace = (id: string): string => SEALED + id;

const SEALED_FILE = /\/wiki-api\/media\/([0-9A-Z]{26})\/([0-9a-f]{32})\.sealed/;

/** What the address of an encrypted wiki's file (src/lib/sealed-files.ts) names: hazel-cms's id and the random name; null for any other address. */
export function sealedFileUrl(url: string): { id: string; name: string } | null {
  const [whole, id, name] = SEALED_FILE.exec(url) ?? [];
  return whole && whole === url ? { id: id!, name: name! } : null;
}

/** The ids of the encrypted files a text names, each once. */
export function sealedFileIds(text: string): string[] {
  return [...new Set([...text.matchAll(new RegExp(SEALED_FILE, 'g'))].map((found) => found[1]!))];
}

/** All the wikis the user is in, the encrypted ones last. */
export function wikiSpaces(spaces: readonly WikiSpace[], sealed: readonly { space: string; name: string; role: string; renew?: boolean }[]): WikiSpace[] {
  return [...spaces, ...sealed.map((s) => ({ id: sealedSpace(s.space), name: s.name, role: s.role as WikiRole, personal: false, sealed: true, renew: s.renew }))];
}

/** An encrypted wiki as the page finds it: open, or why it is not. `locked`: this browser's passkey opens it; `device`:
 *  this browser has none yet; `vault`: there is no vault (any more); `unfinished`: its making was broken off;
 *  `offer`: an owner gave the user its key, signed with one the user does not trust yet; `waiting`: an owner has to give
 *  the user the key (again); `broken`: the vault's keys do not open it. */
export type WikiLock = 'open' | 'locked' | 'device' | 'vault' | 'unfinished' | 'offer' | 'waiting' | 'broken';

/** A change to the people of a wiki under way: whose keys the user is asked to confirm for it, if any. */
export interface WikiPeopleWork { change: WikiChange; asks: KeyAsk[]; busy: boolean }
export const wikiPeopleWork = (change: WikiChange = { do: 'renew' }, busy = false): WikiPeopleWork => ({ change, asks: [], busy });

/** The wiki after `change`: taking someone out gives it a new key too. */
export function wikiAfterPeople(of: WikiSpace | null, change: WikiChange): WikiSpace | null {
  return of && { ...of, renew: change.do === 'add' && of.renew };
}

/** Someone's OpenPGP key that the user has to confirm before an encrypted wiki is shared with it or taken from it;
 *  `change`: the user trusts another key for the address. */
export interface KeyAsk { id: string; name: string; email: string; fingerprint: string; userIds: string[]; change: boolean }

/** What an owner does with the people of a wiki; `renew`: only a new key, in an encrypted one. */
export type WikiChange = { do: 'add'; email: string; role: WikiRole } | { do: 'remove'; person: string } | { do: 'renew' };

/** Why an encrypted wiki is not shown, in words. */
export function wikiLockText(lock: WikiLock | null | undefined): string {
  if (lock === 'device') return m.sealed_device();
  if (lock === 'vault') return m.sealed_vault();
  if (lock === 'unfinished') return m.sealed_unfinished();
  if (lock === 'offer') return m.sealed_offer();
  if (lock === 'waiting') return m.sealed_waiting();
  return lock === 'broken' ? m.sealed_broken() : m.sealed_locked();
}

/** A page of an encrypted wiki, in the shape hazel-cms gives a readable one's (…/pages/by-path?md=tree). */
export interface WikiShown {
  id: string;
  rev: number;
  slug: string;
  path: string;
  parent_id: string | null;
  published_at: string;
  breadcrumbs: { id: string; title: string | null; path: string }[];
  data: { title: string; body: string; stage?: WikiStage };
  md: { body: Root };
  public: boolean;
  moved_from?: string;
}

/** A page changed last. */
export interface WikiRecent {
  id: string;
  path: string;
  updated_at: string;
  data: { title: string };
}

/** What a search found in an encrypted wiki. */
export interface WikiHit {
  id: string;
  title: string;
  path: string;
  snippet: { parts: { text: string; hit: boolean }[] };
}

/** An earlier version of a page. */
export interface WikiRevision {
  rev: number;
  created_at: string;
  by_name: string | null;
  current: boolean;
}
export interface WikiRevisionShown extends WikiRevision {
  data: { title: string; body: string; stage?: WikiStage };
}

// ── Recent changes ─────────────────────────────────────────────────────────────────────────────────────────

/** A change as hazel-cms's log has it (GET …/admin/api/changes), an encrypted wiki's with its title opened. */
export interface WikiLogged {
  seq: number;
  at: string;
  op: string;
  id: string;
  title?: string | null;
  path?: string | null;
  old_path?: string | null;
  rev?: number | null;
  by: string;
  by_name?: string | null;
  exists: boolean;
}

/** What somebody did with a page; saves of one person one after another on a day are one (`times`, from version `from`). */
export interface WikiDid {
  key: number;
  at: string;
  did: 'created' | 'changed' | 'moved' | 'renamed' | 'deleted' | 'restored';
  id: string;
  title: string;
  path: string;
  name: string;
  times: number;
  from: number;
  rev: number;
  exists: boolean;
}
export interface WikiDids { items: WikiDid[]; more: boolean }

const parentPath = (path: string): string => path.slice(0, Math.max(0, path.lastIndexOf('/')));

/** The log in words, newest first. Every save is published at once, and who only reads a wiki gets only that from the log:
 *  so publishing and deleting say it all, the same for everyone. */
export function wikiDids(log: readonly WikiLogged[]): WikiDid[] {
  const out: WikiDid[] = [];
  const last = new Map<string, WikiDid>();
  for (const c of [...log].sort((a, b) => a.seq - b.seq)) {
    if (c.op !== 'publish' && c.op !== 'delete') continue;
    const before = last.get(c.id), rev = c.rev ?? 0;
    // (published again as it is: its place among its siblings, or who may read it)
    if (c.op === 'publish' && before && before.did !== 'deleted' && before.rev === rev) continue;
    const path = c.path ?? '', old = c.old_path ?? path;
    const did = c.op === 'delete' ? 'deleted' : before?.did === 'deleted' ? 'restored' : rev === 1 ? 'created'
      : old === path ? 'changed' : parentPath(old) === parentPath(path) ? 'renamed' : 'moved';
    const now: WikiDid = { key: c.seq, at: c.at, did, id: c.id, title: c.title ?? '', path, name: c.by_name ?? c.by, times: 1, from: rev, rev, exists: c.exists };
    if (did === 'changed' && before?.did === 'changed' && before.name === now.name && new Date(before.at).toDateString() === new Date(now.at).toDateString()) {
      Object.assign(before, { key: now.key, at: now.at, rev, times: before.times + 1 });
      continue;
    }
    out.push(now);
    last.set(c.id, now);
  }
  return out.sort((a, b) => b.key - a.key);
}

/** The changes by day, the latest first. */
export function wikiDidDays(items: readonly WikiDid[]): { day: string; at: string; items: WikiDid[] }[] {
  const days: { day: string; at: string; items: WikiDid[] }[] = [];
  for (const c of items) {
    const day = new Date(c.at).toDateString();
    if (days.at(-1)?.day !== day) days.push({ day, at: c.at, items: [] });
    days.at(-1)!.items.push(c);
  }
  return days;
}

/** Whether names are worth showing: in the user's own wiki only when an agent changed something, too. */
export const wikiDidNames = (items: readonly WikiDid[], shared: boolean): boolean => shared || new Set(items.map((c) => c.name)).size > 1;

export function wikiDidWhat(c: WikiDid): string {
  switch (c.did) {
    case 'created': return m.wiki_didCreate();
    case 'changed': return c.times > 1 ? m.wiki_didChangeTimes({ count: c.times }) : m.wiki_didChange();
    case 'moved': return m.wiki_didMove();
    case 'renamed': return m.wiki_didRename();
    case 'deleted': return m.wiki_didDelete();
    case 'restored': return m.wiki_didRestore();
  }
}

/** The address of a wiki's recent changes. */
export function wikiDidsHref(space: string): string {
  return pagePath(`/wiki/?${space ? `space=${encodeURIComponent(space)}&` : ''}view=changes`);
}

// ── What changed between two versions (src/lib/wiki-diff.ts) ───────────────────────────────────────────────

export type WikiKind = 'added' | 'removed';
/** A piece of a changed line of code. */
export interface WikiPiece { text: string; hit: boolean }
export interface WikiCodeLine { changed: WikiKind | null; parts: WikiPiece[] }
/** A node of a comparison as <md-doc>'s slots get it: `as` a text or a note of Caley's own where it is no code, `lines` a
 *  code block that was edited. */
export interface WikiMarked { type: string; value: string; changed?: WikiKind; as?: 'text' | 'note'; lines?: WikiCodeLine[] }
/** A stretch of the page: `folded` is all unchanged, and away from what changed. */
export interface WikiPart { key: number; folded: boolean; doc: Root }
export interface WikiChanged {
  from: number;
  to: number;
  title: { text: string; changed: WikiKind | null }[];
  stage: { from: string | null; to: string | null } | null;
  parts: WikiPart[];
  /** title, status and text are the same (the page was moved, say) */
  nothing: boolean;
}

/** What a comparison says of a node, for the slots. */
export const wikiMark = (node: object): Partial<WikiMarked> => node;

/** The two versions to compare, the older first: `shown` with `against`, or with the one before it (0). None when
 *  there is nothing older. */
export function wikiCompared(versions: readonly { rev: number }[] | null | undefined, shown: number, against: number): { from: number; to: number } | null {
  if (!shown) return null;
  const other = against && against !== shown && versions?.some((v) => v.rev === against) ? against : Math.max(0, ...(versions ?? []).map((v) => v.rev).filter((r) => r < shown));
  return other ? { from: Math.min(other, shown), to: Math.max(other, shown) } : null;
}

export type WikiRole = 'owner' | 'editor' | 'viewer';

/** A page as stored (a write's answer, or read by its id): its links to pages as `entry:<id>`. */
export interface WikiSaved {
  id: string;
  rev: number;
  path?: string | null;
  parent_id?: string | null;
  data: { title: string; slug?: string | null; body?: string | null; stage?: string | null };
}

// ── A page's status ────────────────────────────────────────────────────────────────────────────────────────
// One of a few, for the pages that have one (an application, a request); `stage` in the page's data. The board shows
// those pages, a column per status (<wiki-board>). No page needs one, and there are none of the user's own.

export type WikiStage = 'open' | 'talking' | 'waiting' | 'done' | 'rejected';

/** The statuses, in the board's order (the same as in backend/src/wiki/pages.yaml). */
export function wikiStages(): { id: WikiStage; name: string }[] {
  return [
    { id: 'open', name: m.wiki_stageOpen() },
    { id: 'talking', name: m.wiki_stageTalking() },
    { id: 'waiting', name: m.wiki_stageWaiting() },
    { id: 'done', name: m.wiki_stageDone() },
    { id: 'rejected', name: m.wiki_stageRejected() },
  ];
}

/** `value` as a status; null for none. */
export function wikiStage(value: string | null | undefined): WikiStage | null {
  return wikiStages().find((s) => s.id === value)?.id ?? null;
}

/** A status in words; '' for none. */
export function wikiStageName(value: string | null | undefined): string {
  return wikiStages().find((s) => s.id === value)?.name ?? '';
}

/** A page on the board. */
export interface WikiCard {
  id: string;
  title: string;
  path: string;
  stage: WikiStage;
  changed: string;
}

/** A wiki's board. */
export function wikiBoardHref(space: string): string {
  return pagePath(`/wiki/?${space ? `space=${encodeURIComponent(space)}&` : ''}view=board`);
}

/** The title of the page above a card's; '' at the top level. */
export function wikiAbove(items: readonly WikiNode[], id: string): string {
  const parent = wikiNode(items, id)?.parent_id;
  return parent ? wikiTitle(wikiNode(items, parent)) : '';
}

/** What a save came to: the page as saved, or, where somebody else changed the same words meanwhile, both edits in one
 *  text (`merged`) over the page as it is now. */
export interface WikiOutcome {
  saved: WikiSaved | null;
  merged: { base: WikiSaved; title: string; body: string } | null;
}

/** The dialog that makes a page public. */
export interface WikiSharing {
  id: string;
  title: string;
  public: boolean;
}

/** What an import did, or would do (POST …/pages/import). */
export interface WikiImport {
  created: number;
  updated: number;
  unchanged: number;
  media: number;
  entries: { file: string; title: string; path?: string | null; change: 'created' | 'updated' | 'unchanged' }[];
  /** files left out, and why (hazel-cms's words, in English) */
  skipped: { file: string; message: string }[];
  notes: { file: string; message: string }[];
}

/** An option of a select. */
export interface WikiChoice {
  value: string;
  label: string;
}

/** A page's new place: under `parent` ('' for the top level), after the sibling `after` ('' for first). */
export interface WikiMove {
  id: string;
  title: string;
  parent: string;
  after: string;
}

/** The form of a new page (`id` empty), or of a page's title and address. */
export interface WikiDraft {
  id: string;
  rev: number;
  title: string;
  slug: string;
  parent: string;
  /** a new page: the template it begins as a copy of, '' for none */
  template: string;
}

/** A page's path changed (moved, or its address renamed): from, to. */
export interface WikiMoved {
  from: string;
  to: string;
}

/** `/wiki/?space=…&path=…` in this page's language; without a path the wiki's start. `q`: the search beside it. */
export function wikiHref(path: string | null | undefined, space: string, q?: string | null): string {
  const params = new URLSearchParams();
  if (space) params.set('space', space);
  if (path) params.set('path', path);
  if (q?.trim()) params.set('q', q);
  // a path reads as one: `travel/lisbon`, not `travel%2Flisbon`
  const query = params.toString().replaceAll('%2F', '/');
  return pagePath(`/wiki/${query ? `?${query}` : ''}`);
}

/** The wiki of the URL's `space` ('' the user's own); null when there is none, or the user is not in it. */
export function wikiSpace(spaces: readonly WikiSpace[], space: string): WikiSpace | null {
  return spaces.find((s) => (space ? s.id === space : s.personal)) ?? null;
}

/** The one shown of all the user's wikis (`wikiSpaces`). */
export function wikiSpaceIn(spaces: readonly WikiSpace[], sealed: readonly { space: string; name: string; role: string; renew?: boolean }[], space: string): WikiSpace | null {
  return wikiSpace(wikiSpaces(spaces, sealed), space);
}

/** Whether the wiki shown is an encrypted one that is not open here (yet). */
export function wikiShut(space: string | null | undefined, lock: { lock: WikiLock } | null | undefined): boolean {
  return wikiSealed(space) && lock?.lock !== 'open';
}

/** Whether the user may change the pages shown (`here`, null while the wikis are loading: the own one is theirs). */
export function wikiMayWrite(here: WikiSpace | null, space: string, shut: boolean): boolean {
  return !shut && (!space || here?.role === 'owner' || here?.role === 'editor');
}

/** The path of the page shown: where it is now, when it was found at the one it had before. */
export function wikiAt(page: { path: string; moved_from?: string | null } | null | undefined, path: string | null | undefined): string {
  return page?.moved_from && page.moved_from === path ? page.path : path ?? '';
}

/** Whether the user may change the pages of `space`. */
export function wikiWritable(spaces: readonly WikiSpace[], space: string): boolean {
  const role = wikiSpace(spaces, space)?.role;
  return !space || role === 'owner' || role === 'editor';
}

/** A wiki's name: the user's own is "My wiki". */
export function wikiSpaceName(s: WikiSpace | null): string {
  return s && !s.personal ? s.name : m.wiki_mine();
}

/** What someone in a space may be. */
export function wikiRoles(): { value: WikiRole; label: string }[] {
  return [
    { value: 'viewer', label: m.wiki_roleViewer() },
    { value: 'editor', label: m.wiki_roleEditor() },
    { value: 'owner', label: m.wiki_roleOwner() },
  ];
}

/** Why someone could not be added, changed or removed, by the server's code. */
export function wikiPeopleError(error: { status: number | null; body: unknown; detail?: string | null }): string {
  // (hazel-cms calls it `code`, Caley's own routes `error`)
  const body = error.body as { code?: string; error?: string } | null, code = body?.code ?? body?.error;
  if (code === 'wiki_key_changed') return m.sealed_peopleChanged();
  if (code === 'person_not_found') return m.wiki_personNotFound();
  if (code === 'already_member') return m.wiki_alreadyMember();
  if (code === 'last_owner') return m.wiki_lastOwner();
  // (nothing the server refused: the browser says why itself, for example that somebody has no key)
  return (!error.status && error.detail) || m.wiki_peopleError();
}

/** The names of those who write in the page too. */
export function wikiNames(people: readonly { name: string | null }[], locale: string): string {
  return new Intl.ListFormat(locale).format(people.map((p) => p.name || m.wiki_somebody()));
}

/** The import dialog's work on one archive (`null`: none chosen yet), which it looks at first. */
export function wikiImportOf(archive: File | null | undefined): {
  archive: File | null; plan: WikiImport | null; reading: boolean; importing: boolean; done: boolean; error: string;
} {
  return { archive: archive ?? null, plan: null, reading: !!archive, importing: false, done: false, error: '' };
}

/** The wiki as a zip archive of Markdown files. */
export function wikiExportUrl(space: string): string {
  return `/wiki-api/admin/api/collections/pages/export${space ? `?space=${encodeURIComponent(space)}` : ''}`;
}

/** What an import comes to, in numbers; the new pages always, the rest where there is any. */
export function wikiImportCounts(plan: WikiImport): { label: string; value: number }[] {
  const rows = [
    { label: m.wiki_importNew(), value: plan.created },
    { label: m.wiki_importUpdated(), value: plan.updated },
    { label: m.wiki_importUnchanged(), value: plan.unchanged },
    { label: m.wiki_importMedia(), value: plan.media },
  ];
  return rows.filter((r, i) => i === 0 || r.value > 0);
}

/** Why an archive could not be imported, or (`plan`) looked at. */
export function wikiImportError(error: { status: number | null; body: unknown }, plan: boolean): string {
  const code = (error.body as { code?: string } | null)?.code;
  if (code === 'not_an_archive') return m.wiki_importNoArchive();
  if (code === 'no_markdown') return m.wiki_importNoPages();
  if (error.status === 413) return m.wiki_importTooLarge();
  return plan ? m.wiki_importPlanError() : m.wiki_importError();
}

/** Where everyone reads a page made public. */
export function wikiPublicUrl(id: string): string {
  return `${location.origin}/s/${id}`;
}

export function wikiTitle(n: { title?: string | null; slug?: string | null } | null | undefined): string {
  return n?.title || n?.slug || m.wiki_untitled();
}

/** The pages directly under `parent` ('' for the top level). */
export function wikiChildren(items: readonly WikiNode[], parent: string): WikiNode[] {
  return items.filter((n) => (n.parent_id ?? '') === parent);
}

export function wikiNode(items: readonly WikiNode[], id: string): WikiNode | null {
  return items.find((n) => n.id === id) ?? null;
}

/** A page and every page below it, parents first. */
export function wikiSubtree(items: readonly WikiNode[], id: string): string[] {
  const ids = new Set([id]);
  for (const n of items) if (n.parent_id && ids.has(n.parent_id)) ids.add(n.id);
  return [...ids];
}

/** A deleted page as the server lists it (GET …/pages/trash), and as the trash shows it: with the pages below it that
 *  were deleted with it (`ids`, theirs in the trash, parents first, the page's own the first). */
export interface WikiTrashItem {
  id: string;
  title?: string | null;
  slug?: string | null;
  path?: string | null;
  parent_missing: boolean;
  deleted_by: string;
  deleted_by_name?: string | null;
  deleted_at: string;
  purge_at?: string | null;
}
export interface WikiTrashed extends WikiTrashItem {
  ids: string[];
}

/** How far apart the pages of one deletion may be: each is a request of its own (`wiki.remove`). */
const ONE_DELETION_MS = 60_000;

/** The trash, last deleted first, a page and what was deleted with it as one. A page is deleted after those below it, so
 *  it comes before them here; a page below it that was deleted at another time or by someone else stays by itself. */
export function wikiTrashed(items: readonly WikiTrashItem[]): WikiTrashed[] {
  const groups: { of: WikiTrashed; last: number }[] = [];
  for (const item of items) {
    const at = Date.parse(item.deleted_at);
    const group = groups.find(({ of, last }) =>
      !!of.path && !!item.path?.startsWith(`${of.path}/`) && of.deleted_by === item.deleted_by && last - at <= ONE_DELETION_MS);
    if (group) {
      group.of.ids.push(item.id);
      group.last = at;
    } else {
      groups.push({ of: { ...item, ids: [item.id] }, last: at });
    }
  }
  return groups.map((g) => g.of);
}

/** When a page was deleted, in a shared wiki also by whom. */
export function wikiTrashedWhen(t: WikiTrashed, when: string, shared: boolean): string {
  return shared && t.deleted_by_name ? m.wiki_trashedBy({ when, name: t.deleted_by_name }) : m.wiki_trashedAt({ when });
}

export function wikiTrashedBelow(t: WikiTrashed): string {
  return t.ids.length === 2 ? m.wiki_trashBelowOne() : m.wiki_trashBelow({ count: t.ids.length - 1 });
}

/** `closed` (the folded pages' ids) with page `id` folded, or unfolded. */
export function wikiFlipped(closed: readonly string[], id: string): string[] {
  return closed.includes(id) ? closed.filter((x) => x !== id) : [...closed, id];
}

/** Whether page `n`'s children show: not folded, or the page shown is below it. */
export function wikiOpen(items: readonly WikiNode[], n: WikiNode, closed: readonly string[], path: string | null | undefined): boolean {
  if (!closed.includes(n.id)) return true;
  // (by the pages themselves: an encrypted wiki's paths do not say what a page is below)
  let above = items.find((x) => x.path === path)?.parent_id;
  while (above && above !== n.id) above = wikiNode(items, above)?.parent_id;
  return above === n.id;
}

const indent = (n: WikiNode, top: number) => '\u2003'.repeat(Math.max(0, n.depth - top));

/** Where a page may go: the top level, or any page that is not itself or below it (`id` empty: a new page). */
export function wikiParents(items: readonly WikiNode[], id: string): WikiChoice[] {
  const own = new Set(id ? wikiSubtree(items, id) : []);
  const top = Math.min(...items.map((n) => n.depth));
  return [
    { value: '', label: m.wiki_topLevel() },
    ...items.filter((n) => !own.has(n.id)).map((n) => ({ value: n.id, label: indent(n, top) + wikiTitle(n) })),
  ];
}

/** The places among `parent`'s children: first, or after one of them. */
export function wikiPlaces(items: readonly WikiNode[], id: string, parent: string): WikiChoice[] {
  return [
    { value: '', label: m.wiki_placeFirst() },
    ...wikiChildren(items, parent).filter((n) => n.id !== id).map((n) => ({ value: n.id, label: m.wiki_placeAfter({ title: wikiTitle(n) }) })),
  ];
}

/** Where the page is now, as the move dialog starts. */
export function wikiMovePlan(items: readonly WikiNode[], id: string): WikiMove | null {
  const n = wikiNode(items, id);
  if (!n) return null;
  const parent = n.parent_id ?? '';
  const siblings = wikiChildren(items, parent);
  return { id, title: wikiTitle(n), parent, after: siblings[siblings.findIndex((s) => s.id === id) - 1]?.id ?? '' };
}

/** The last place under `parent`: where a page dropped onto another goes, and the move dialog's new parent starts. */
export function wikiLastIn(items: readonly WikiNode[], id: string, parent: string): WikiMove {
  const after = wikiChildren(items, parent).filter((n) => n.id !== id).at(-1)?.id ?? '';
  return { id, title: wikiTitle(wikiNode(items, id)), parent, after };
}

/** A sortable's move among the pages under `parent`. */
export function wikiReorder(items: readonly WikiNode[], parent: string, move: { key: string; after: string | null }): WikiMove {
  return { id: move.key, title: wikiTitle(wikiNode(items, move.key)), parent, after: move.after ?? '' };
}

/** Whether page `id`, being dragged, cannot be dropped onto `target` ('': the top level): itself, a page below it, or
 *  the parent it has. */
export function wikiDropRefused(items: readonly WikiNode[], id: string, target: string): boolean {
  const n = wikiNode(items, id);
  if (!n) return false;
  return (n.parent_id ?? '') === target || (target !== '' && wikiSubtree(items, id).includes(target));
}

/** The path shown after a move: `path` itself, or its new one when it, or a page above it, was moved. */
export function wikiPathAfter(path: string, moved: WikiMoved): string {
  if (path === moved.from) return moved.to;
  return path.startsWith(`${moved.from}/`) ? moved.to + path.slice(moved.from.length) : path;
}

/** Whether a navigation (sinter's `sn-navigate`) leaves the wiki page shown: not a dialog's entry, nor a search beside it. */
export function wikiLeaves(e: { from?: string | URL; to?: string | URL }): boolean {
  if (!e.from || !e.to) return true;
  const from = new URL(e.from), to = new URL(e.to);
  return from.origin + from.pathname !== to.origin + to.pathname || ['path', 'space'].some((p) => from.searchParams.get(p) !== to.searchParams.get(p));
}

export function newWikiDraft(parent: string): WikiDraft {
  return { id: '', rev: 0, title: '', slug: '', parent, template: '' };
}

export function renameWikiDraft(page: { id: string; rev: number; slug: string | null; parent_id: string | null; data: { title: string } }): WikiDraft {
  return { id: page.id, rev: page.rev, title: page.data.title, slug: page.slug ?? '', parent: page.parent_id ?? '', template: '' };
}

// ── Templates ──────────────────────────────────────────────────────────────────────────────────────────────
// The pages directly below a wiki's top-level page "Templates" (or "Vorlagen") are offered as the start of a new one.
// They are pages like any other. The page is known by its address, which a new title does not change.

const TEMPLATE_SLUGS = ['templates', 'vorlagen'];

const holdsTemplates = (n: WikiNode) => !n.parent_id && TEMPLATE_SLUGS.includes(n.slug);

/** The page a new template goes under; '' while the wiki has none. */
export function wikiTemplatesPage(items: readonly WikiNode[]): string {
  return items.find(holdsTemplates)?.id ?? '';
}

/** The texts for mails (src/lib/mail-text.ts) are below a page of their own, "Mail templates". */
const MAIL_TEMPLATE_SLUGS = ['mail-templates', 'email-templates', 'e-mail-vorlagen', 'mail-vorlagen'];

/** The page the texts for mails are below, null while the wiki has none, and they themselves. */
export function wikiMailTemplates(items: readonly WikiNode[]): { above: WikiNode | null; templates: WikiNode[] } {
  const above = items.filter((n) => !n.parent_id && MAIL_TEMPLATE_SLUGS.includes(n.slug));
  return { above: above[0] ?? null, templates: items.filter((n) => above.some((a) => a.id === n.parent_id)) };
}

/** A wiki's templates, in the order of the tree. */
export function wikiTemplates(items: readonly WikiNode[]): WikiNode[] {
  const above = new Set(items.filter(holdsTemplates).map((n) => n.id));
  return items.filter((n) => n.parent_id && above.has(n.parent_id));
}

/** Whether page `id` holds the templates or is one (or below one). */
export function wikiAmongTemplates(items: readonly WikiNode[], id: string): boolean {
  return items.some((n) => holdsTemplates(n) && wikiSubtree(items, n.id).includes(id));
}

/** A text as a template: the same with no item of a checklist ticked. */
export function wikiUnticked(source: string, parse: (source: string) => Root): string {
  let text = source;
  for (const task of wikiTasks(parse(source))) {
    if (task.checked) text = wikiTickedText(text, { ...task, checked: false }, parse) ?? text;
  }
  return text;
}

/** A link to a mail, an event, a contact or a task (src/lib/wiki-links.ts). */
const APP_LINK = /^\/(?:mail|calendar|contacts|tasks)\/\?/;

/** A link's address in a page's text: a page of the wiki, or another of Caley's, in this page's language, any other as it is. An `entry:` link
 *  (the editor's preview, before a save) leads nowhere yet. */
export function wikiLinkHref(url: string): string | null {
  if (url.startsWith('entry:')) return null;
  // (the server names the user's own wiki `home`)
  if (url.startsWith('/wiki/?')) return pagePath(url.replace('?space=home&', '?'));
  return APP_LINK.test(url) ? pagePath(url) : url;
}

/** A link in a public page: one to a page that is not public is no link, nor one to a mail, an event, a contact or a task,
 *  which only its owner can open. */
export function wikiPublicLink(url: string): string | null {
  return url === '#missing' || APP_LINK.test(url) ? null : url;
}

/** Whether a link leaves the app (opens in a tab of its own). */
export function wikiLinkOut(url: string): boolean {
  return /^https?:/i.test(url);
}

/** Markdown's own characters in a link's text. */
const linkText = (text: string) => text.replace(/([\\[\]])/g, '\\$1');

/** The Markdown link to a page, kept by its id: it goes on working when the page moves. */
export function wikiPageLink(n: WikiNode): string {
  return `[${linkText(wikiTitle(n))}](entry:${n.id})`;
}

/** What goes in at the cursor for a file: an image, shown in a paragraph of its own; any other file as a link. The
 *  name stands for an image's description, but not the `image.png` a browser calls a pasted screenshot. */
export function wikiFileInsert(file: { url: string; filename: string; alt: string; mime_type: string }): { text: string; block: boolean } {
  return file.mime_type.startsWith('image/')
    ? { text: `![${linkText(file.alt || file.filename.replace(/\.[^.]*$/, '').replace(/^image$/i, ''))}](${file.url})`, block: true }
    : { text: `[${linkText(file.filename)}](${file.url})`, block: false };
}

/** An image's description and how wide it is shown: a number of pixels after it, as Obsidian writes it
 *  (`![Beach|300](…)`; sinter-richtext's `pictureOf`, which a page that is only read does without; the app's `Markdown.picture`). */
export function wikiImageSize(alt: string): { alt: string; width: number | null } {
  const found = /^([^]*)\|([1-9]\d{0,3})(?:x\d{1,4})?$/.exec(alt);
  return found ? { alt: found[1]!, width: Number(found[2]) } : { alt, width: null };
}

/** The sizes offered at an image in the editor; the page's text is about 830 pixels wide. */
export function wikiImageSizes(): RtSize[] {
  return [
    { label: m.wiki_imageSmall(), width: 200 }, { label: m.wiki_imageMedium(), width: 400 },
    { label: m.wiki_imageLarge(), width: 600 }, { label: m.wiki_imageFull() },
  ];
}

/** An uploaded image `width` pixels wide, or as wide as it is if that is less (hazel-cms's /img, which takes the widths of
 *  its own steps); null for one it cannot resize: from elsewhere, or encrypted. */
export function wikiImage(url: string, width: 384 | 960 | 1440 | 1920): string | null {
  return url.startsWith('/wiki-api/media/') && !sealedFileUrl(url) ? `/wiki-api/img?url=${encodeURIComponent(url)}&w=${width}` : null;
}

/** Whether a page's image is loaded at all: a file of the wiki's, or one written into the text. Any other address of
 *  Caley's is no picture, and asking for it does what it does as the reader (whoever wrote the page chose it: another
 *  person, or an AI agent that a mail has tricked); the browser loads none from other sites anyway (the CSP). */
export function wikiImageShown(url: string): boolean {
  return /^\/wiki-api\/media\/[^?#\\]+$/.test(url) && !/(^|\/)(\.|%2e){1,2}(\/|$)/i.test(url) || /^data:image\//i.test(url);
}

/** Whether the image at `url` stands in a link of the text: it leads where the link does, not to its original. */
export function wikiImageLinked(doc: Root | null | undefined, url: string): boolean {
  const within = (n: { type: string; url?: string; children?: readonly unknown[] }, linked: boolean): boolean =>
    n.type === 'image' ? linked && n.url === url : (n.children ?? []).some((c) => within(c as typeof n, linked || n.type === 'link'));
  return !!doc && within(doc, false);
}

/** Why a file was not taken, by the answer's status. */
export function wikiUploadError(status: number | null): string {
  // (Caley's own limits are looked at before: src/lib/wiki-files.ts; this may be a proxy's)
  if (status === 413) return m.wiki_fileRefused();
  return status === 415 ? m.wiki_fileType() : m.wiki_uploadError();
}

/** The pages whose title or path holds every word of `q`; without one, all. */
export function wikiMatches(items: readonly WikiNode[], q: string): WikiNode[] {
  const words = q.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  return items.filter((n) => {
    const text = `${wikiTitle(n)} ${n.path}`.toLocaleLowerCase();
    return words.every((w) => text.includes(w));
  });
}

/** The 409 of a save over a page changed meanwhile: the page as it is now; else null. */
export function wikiConflict(error: { status: number | null; body: unknown } | null): WikiSaved | null {
  if (error?.status !== 409) return null;
  const body = error.body as { current?: WikiSaved } | null;
  return typeof body?.current?.rev === 'number' ? body.current : null;
}

// (the words src/lib/code-colors.ts knows: refractor's, a test compares them)
const CODE: ReadonlyArray<[value: string, label: string, ...also: string[]]> = [
  ['bash', 'Bash', 'sh', 'shell'], ['c', 'C'], ['csharp', 'C#', 'cs', 'dotnet'], ['cpp', 'C++'], ['css', 'CSS'], ['diff', 'Diff'], ['dockerfile', 'Dockerfile', 'docker'],
  ['go', 'Go'], ['html', 'HTML, XML', 'xml', 'svg', 'markup'], ['ini', 'INI'], ['java', 'Java'], ['javascript', 'JavaScript', 'js'], ['json', 'JSON'], ['kotlin', 'Kotlin', 'kt'],
  ['markdown', 'Markdown', 'md'], ['nginx', 'nginx'], ['nix', 'Nix'], ['php', 'PHP'], ['powershell', 'PowerShell'], ['python', 'Python', 'py'], ['ruby', 'Ruby', 'rb'],
  ['rust', 'Rust'], ['scss', 'SCSS'], ['sql', 'SQL'], ['swift', 'Swift'], ['toml', 'TOML'], ['typescript', 'TypeScript', 'ts'], ['yaml', 'YAML', 'yml'],
];

/** What a code block of a page can be: a drawing (an encrypted wiki has no D2), a formula, or code in a language that is coloured. */
export const wikiCodeLanguages = (space: string): RtLanguage[] => [
  { value: 'mermaid', label: m.wiki_codeDiagram({ kind: 'Mermaid' }) },
  ...(wikiSealed(space) ? [] : [{ value: 'd2', label: m.wiki_codeDiagram({ kind: 'D2' }) }]),
  { value: 'math', label: m.wiki_codeFormula() },
  ...CODE.map(([value, label, ...also]) => ({ value, label, also })),
];

/** The tooltip of a button of the editors: its name and its key, "Bold (Ctrl+B)". */
export const rtKey = (name: string, key: string, shift = false): string => `${name} (${m.wiki_rtCtrl()}+${shift ? m.wiki_rtShift() + '+' : ''}${key})`;

/** sinter-richtext's words in the page's language, where the toolbar is not the app's own (its English ones stay without). */
export function wikiEditorText(): Partial<RtText> {
  return {
    formatting: m.wiki_rtFormatting(),
    formattingOf: (label) => m.wiki_rtFormattingOf({ label }),
    write: m.wiki_rtWrite(),
    preview: m.wiki_rtPreview(),
    previewOf: (label) => m.wiki_rtPreviewOf({ label }),
    empty: m.wiki_rtEmpty(),
    heading: m.wiki_rtHeading(),
    bold: m.wiki_bold(),
    italic: m.wiki_italic(),
    strikethrough: m.wiki_strike(),
    quote: m.wiki_quote(),
    code: m.wiki_code(),
    link: m.wiki_rtLink(),
    bulletList: m.wiki_bullets(),
    orderedList: m.wiki_numbers(),
    taskList: m.wiki_checklist(),
    divider: m.wiki_divider(),
    ctrl: m.wiki_rtCtrl(),
    shift: m.wiki_rtShift(),
    insert: m.wiki_rtInsert(),
    kind: m.wiki_style(),
    paragraph: m.wiki_styleText(),
    headingOf: (level) => m.wiki_styleHeading({ level }),
    codeBlock: m.wiki_styleCode(),
    language: m.wiki_rtLanguage(),
    noLanguage: m.wiki_rtNoLanguage(),
    markdown: m.wiki_rtMarkdown(),
    visual: m.wiki_rtVisual(),
    address: m.wiki_address(),
    addressExample: m.wiki_rtAddressExample(),
    noAddress: m.wiki_rtNoAddress(),
    setLink: m.wiki_rtSetLink(),
    changeLink: m.wiki_rtChangeLink(),
    removeLink: m.wiki_rtRemoveLink(),
    cancel: m.tasks_cancel(),
    done: m.wiki_rtDone(),
    table: m.wiki_rtTable(),
    tableSize: (columns, rows) => m.wiki_rtTableSize({ columns, rows }),
    tableSizeOf: (columns, rows) => m.wiki_rtTableSizeOf({ columns, rows }),
    column: m.wiki_rtColumn(),
    row: m.wiki_rtRow(),
    columnBefore: m.wiki_rtColumnBefore(),
    columnAfter: m.wiki_rtColumnAfter(),
    columnLeft: m.wiki_rtColumnLeft(),
    columnRight: m.wiki_rtColumnRight(),
    alignLeft: m.wiki_rtAlignLeft(),
    alignCenter: m.wiki_rtAlignCenter(),
    alignRight: m.wiki_rtAlignRight(),
    rowBefore: m.wiki_rtRowBefore(),
    rowAfter: m.wiki_rtRowAfter(),
    rowUp: m.wiki_rtRowUp(),
    rowDown: m.wiki_rtRowDown(),
    deleteColumn: m.wiki_rtDeleteColumn(),
    deleteRow: m.wiki_rtDeleteRow(),
    deleteTable: m.wiki_rtDeleteTable(),
    addColumn: m.wiki_rtAddColumn(),
    addRow: m.wiki_rtAddRow(),
    previousCell: m.wiki_rtPreviousCell(),
    nextCell: m.wiki_rtNextCell(),
    undo: m.wiki_rtUndo(),
    redo: m.wiki_rtRedo(),
    indent: m.wiki_rtIndent(),
    outdent: m.wiki_rtOutdent(),
    moveUp: m.wiki_rtMoveUp(),
    moveDown: m.wiki_rtMoveDown(),
    linkText: m.wiki_rtLinkText(),
    open: m.wiki_rtOpen(),
    edit: m.wiki_rtEdit(),
    remove: m.wiki_rtRemove(),
    picture: m.wiki_rtPicture(),
    noDescription: m.wiki_rtNoDescription(),
    describe: m.wiki_rtDescribe(),
    replace: m.wiki_rtReplace(),
    description: m.wiki_rtDescription(),
    size: m.wiki_rtSize(),
    descriptionHint: m.wiki_rtDescriptionHint(),
    saveDescription: m.wiki_rtSaveDescription(),
    file: m.wiki_rtFile(),
    uploading: (name) => m.wiki_rtUploading({ name }),
    noFile: (name) => m.wiki_rtNoFile({ name }),
    writingInColumn: (name) => m.wiki_rtWritingInColumn({ name }),
    writingInRow: (name) => m.wiki_rtWritingInRow({ name }),
    writingInTable: (name) => m.wiki_rtWritingInTable({ name }),
    mergedCell: m.wiki_rtMergedCell(),
  };
}

// ── Checklists ─────────────────────────────────────────────────────────────────────────────────────────────

/** An item of a page's checklists: its text without the lists below it, by which it is found again. */
export interface WikiTask {
  text: string;
  checked: boolean;
}

/** An item ticked (or unticked) in the page as it is read, the `index`th of the page. */
export interface WikiTick extends WikiTask {
  index: number;
}

/** A tick as the page keeps it: shown until the page `id` is loaded at revision `rev`, the one that has it saved
 *  (null: still being saved). */
export interface WikiTicked extends WikiTick {
  id: string;
  rev: number | null;
}

interface TreeNode { type: string; checked?: boolean | null; children?: readonly TreeNode[] }

function taskNodes(node: TreeNode, found: TreeNode[] = []): TreeNode[] {
  if (node.type === 'listItem' && typeof node.checked === 'boolean') found.push(node);
  for (const child of node.children ?? []) taskNodes(child, found);
  return found;
}

const taskText = (item: TreeNode) => plainText((item.children ?? []).filter((c) => c.type !== 'list') as unknown as Parameters<typeof plainText>[0]);

/** The checklist items of a parsed page, in the order they stand. */
export function wikiTasks(doc: Root | null | undefined): WikiTask[] {
  return doc ? taskNodes(doc as TreeNode).map((n) => ({ text: taskText(n), checked: !!n.checked })) : [];
}

/** Which of `tasks` is the item ticked: the one in its place, or, when the page changed meanwhile, the only one with
 *  its text; -1 for none. */
function taskAt(tasks: readonly WikiTask[], tick: WikiTick): number {
  if (tasks[tick.index]?.text === tick.text) return tick.index;
  const same = tasks.flatMap((t, i) => (t.text === tick.text ? [i] : []));
  return same.length === 1 ? same[0]! : -1;
}

/** The checklist items of the page as read, with the ticks its revision does not have yet. */
export function wikiTicked(tasks: readonly WikiTask[], id: string, rev: number, ticks: readonly WikiTicked[]): WikiTask[] {
  const now = [...tasks];
  for (const tick of ticks) {
    if (tick.id !== id || (tick.rev !== null && rev >= tick.rev)) continue;
    const at = taskAt(tasks, tick);
    if (at >= 0) now[at] = { ...tasks[at]!, checked: tick.checked };
  }
  return now;
}

let steady: { doc: Root; text: string } | null = null;

/** The parsed page to draw: the same tree again while only its ticks changed, so that a tick does not draw the text
 *  anew under the finger that is on the next box (<wiki-checklist> sets the ticks). */
export function wikiSteady(doc: Root | null | undefined): Root | null {
  if (!doc) return null;
  if (doc === steady?.doc) return doc;
  const text = JSON.stringify(doc, (key, value) => (key === 'checked' && typeof value === 'boolean' ? '' : value));
  if (text !== steady?.text) steady = { doc, text };
  return steady!.doc;
}

/** Whether a code block is a diagram (Mermaid or D2), drawn (<wiki-diagram>) and not shown as code. The server draws D2,
 *  so in an encrypted wiki it is code. */
export const wikiIsDiagram = (node: { lang?: string | null }, space = ''): boolean =>
  (wikiSealed(space) ? ['mermaid'] : ['mermaid', 'd2']).includes(node.lang?.toLowerCase() ?? '');

/** Whether a code block is a formula (```math), drawn (<wiki-formula>) and not shown as code. */
export const wikiIsFormula = (node: { lang?: string | null }): boolean => node.lang?.toLowerCase() === 'math';

/** Whether code in a line is a formula, as `wikiFormulas` marked it. */
export const wikiIsInlineFormula = (node: object): boolean => 'formula' in node;

const withFormulas = new WeakMap<Root, Root>();

/** The parsed text with the formulas in its lines: `code` between two dollar signs ($`a^2`$, GitLab's notation) is marked
 *  as one, without the dollar signs. In code, unlike between dollar signs alone, Markdown leaves a formula's `_`, `*`
 *  and `\` as they are, and a price is no formula. The same tree for the same text, itself when it has none. */
export function wikiFormulas(doc: Root | null | undefined): Root | null {
  if (!doc) return null;
  let made = withFormulas.get(doc);
  if (!made) withFormulas.set(doc, made = markFormulas(doc as FormulaNode) as Root);
  return made;
}

interface FormulaNode { type: string; value?: string; formula?: true; children?: readonly FormulaNode[] }

function markFormulas(node: FormulaNode): FormulaNode {
  if (!node.children) return node;
  const children = node.children.map(markFormulas);
  let changed = children.some((c, i) => c !== node.children![i]);
  for (let i = 1; i < children.length - 1; i++) {
    const [before, code, after] = [children[i - 1]!, children[i]!, children[i + 1]!];
    if (code.type !== 'inlineCode' || before.type !== 'text' || after.type !== 'text' || !before.value?.endsWith('$') || !after.value?.startsWith('$')) continue;
    children[i - 1] = { ...before, value: before.value.slice(0, -1) };
    children[i] = { ...code, formula: true };
    children[i + 1] = { ...after, value: after.value.slice(1) };
    changed = true;
  }
  return changed ? { ...node, children: children.filter((c) => c.type !== 'text' || c.value) } : node;
}

/** Whether a text has a code block in a named language, wherever it stands: only then are the colours loaded. */
export function wikiHasCode(doc: Root | null | undefined): boolean {
  const within = (n: { type: string; lang?: string | null; children?: readonly unknown[] }): boolean =>
    n.type === 'code' ? !!n.lang && !wikiIsDiagram(n) && !wikiIsFormula(n) : (n.children ?? []).some((c) => within(c as typeof n));
  return !!doc && within(doc);
}

/** The ticks with one more, being saved; an earlier one of the same item goes. */
export function wikiTickAdded(ticks: readonly WikiTicked[], id: string, tick: WikiTick): WikiTicked[] {
  return [...ticks.filter((t) => t.id === id && t.index !== tick.index), { ...tick, id, rev: null }];
}

/** The ticks once `tick` is saved in revision `rev`, or without it, when it could not be (null). A later tick of the
 *  same item, still being saved, stays. */
export function wikiTickDone(ticks: readonly WikiTicked[], tick: WikiTick, rev: number | null): WikiTicked[] {
  const it = (t: WikiTicked) => t.rev === null && t.index === tick.index && t.checked === tick.checked;
  return rev === null ? ticks.filter((t) => !it(t)) : ticks.map((t) => (it(t) ? { ...t, rev } : t));
}

/** A page's Markdown with one checklist item ticked, the rest of it untouched; null when the item is not in it (any
 *  more). `parse` says which brackets are a checklist's: those in code or in the middle of a line are not. */
export function wikiTickedText(source: string, tick: WikiTick, parse: (source: string) => Root): string | null {
  const tasks = wikiTasks(parse(source));
  const at = taskAt(tasks, tick);
  if (at < 0) return null;
  if (tasks[at]!.checked === tick.checked) return source;
  const states = (list: readonly WikiTask[]) => list.map((t) => (t.checked ? 'x' : '-')).join('');
  const wanted = states(tasks.map((t, i) => (i === at ? { ...t, checked: tick.checked } : t)));
  // (each item has a pair of brackets of its own, so the item's are not among the first `at`)
  for (const box of [...source.matchAll(/\[[ \txX]\](?=\s|$)/g)].slice(at)) {
    const text = `${source.slice(0, box.index + 1)}${tick.checked ? 'x' : ' '}${source.slice(box.index + 2)}`;
    if (states(wikiTasks(parse(text))) === wanted) return text;
  }
  return null;
}
