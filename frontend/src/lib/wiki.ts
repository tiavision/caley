// The wiki page (wiki/index.html and its components, src/components/wiki-*.html): the page tree, moves, links.
// Pure functions (sinter helpers); the requests that need a header are in src/actions/wiki.ts.
//
// Whose wiki a page shows is decided in one place, `wikiHref` and the page's requests: `/wiki/?path=…` is always the
// user's own. A wiki shared with others would be one more parameter of that URL.
import { m } from '@tiaforge-ui/sinter/messages';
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
}

/** A page as stored (a write's answer, or read by its id): its links to pages as `entry:<id>`. */
export interface WikiSaved {
  id: string;
  rev: number;
  path?: string | null;
  data: { title: string; body?: string | null };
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
}

/** A page's path changed (moved, or its address renamed): from, to. */
export interface WikiMoved {
  from: string;
  to: string;
}

/** `/wiki/?path=…` in this page's language; without a path the wiki's start. `q`: the search beside it. */
export function wikiHref(path: string | null | undefined, q?: string | null): string {
  const params = new URLSearchParams();
  if (path) params.set('path', path);
  if (q?.trim()) params.set('q', q);
  // a path reads as one: `travel/lisbon`, not `travel%2Flisbon`
  const query = params.toString().replaceAll('%2F', '/');
  return pagePath(`/wiki/${query ? `?${query}` : ''}`);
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

/** `closed` (the folded pages' ids) with page `id` folded, or unfolded. */
export function wikiFlipped(closed: readonly string[], id: string): string[] {
  return closed.includes(id) ? closed.filter((x) => x !== id) : [...closed, id];
}

/** Whether page `n`'s children show: not folded, or the page shown is one of them. */
export function wikiOpen(n: WikiNode, closed: readonly string[], path: string | null | undefined): boolean {
  return !closed.includes(n.id) || !!path?.startsWith(`${n.path}/`);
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
  return from.origin + from.pathname !== to.origin + to.pathname || from.searchParams.get('path') !== to.searchParams.get('path');
}

export function newWikiDraft(parent: string): WikiDraft {
  return { id: '', rev: 0, title: '', slug: '', parent };
}

export function renameWikiDraft(page: { id: string; rev: number; slug: string | null; parent_id: string | null; data: { title: string } }): WikiDraft {
  return { id: page.id, rev: page.rev, title: page.data.title, slug: page.slug ?? '', parent: page.parent_id ?? '' };
}

/** A link's address in a page's text: a page of the wiki in this page's language, any other as it is. An `entry:` link
 *  (the editor's preview, before a save) leads nowhere yet. */
export function wikiLinkHref(url: string): string | null {
  if (url.startsWith('entry:')) return null;
  return url.startsWith('/wiki/?') ? pagePath(url) : url;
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

/** What goes in at the cursor for a file: an image, shown in a paragraph of its own; any other file as a link. */
export function wikiFileInsert(file: { url: string; filename: string; alt: string; mime_type: string }): { text: string; block: boolean } {
  return file.mime_type.startsWith('image/')
    ? { text: `![${linkText(file.alt || file.filename.replace(/\.[^.]*$/, ''))}](${file.url})`, block: true }
    : { text: `[${linkText(file.filename)}](${file.url})`, block: false };
}

/** Why a file was not taken, by the answer's status. */
export function wikiUploadError(status: number | null): string {
  if (status === 413) return m.wiki_fileTooLarge();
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

/** The 409 of a save over a page changed meanwhile: the revision it has now; else null. */
export function wikiConflict(error: { status: number | null; body: unknown } | null): number | null {
  if (error?.status !== 409) return null;
  const body = error.body as { current?: { rev?: unknown } } | null;
  return typeof body?.current?.rev === 'number' ? body.current.rev : null;
}
