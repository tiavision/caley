// `wiki` actions: the wiki's writes. hazel-cms wants a header on each (`X-CMS-Request`, which another site's form
// cannot send) and the revision a change started from (`If-Match`; a page changed meanwhile is a 409), which an
// action attribute cannot give.
import { insertMarkdown } from '@tiavision/sinter-richtext';
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiDraft, WikiMove, WikiMoved, WikiSaved } from '../lib/wiki.ts';
import type { WikiFile } from '../sinter.types.ts';

const API = '/wiki-api/admin/api';
const PAGES = `${API}/collections/pages/entries`;

function headers(rev?: number): Record<string, string> {
  return rev === undefined ? { 'X-CMS-Request': '1' } : { 'X-CMS-Request': '1', 'If-Match': `"${rev}"` };
}

const page = (id: string) => `${PAGES}/${encodeURIComponent(id)}`;

/** Creates the page of the form, or saves its title and address; the page as it is now. */
export async function saveDraft(draft: WikiDraft, ctx: CallContext): Promise<WikiSaved> {
  const title = draft.title.trim();
  if (!draft.id) {
    const body = { parent_id: draft.parent || null, data: { title } };
    return (await ctx.request(PAGES, { method: 'POST', headers: headers(), body })) as WikiSaved;
  }
  const slug = draft.slug.trim();
  const body = { data: slug ? { title, slug } : { title } };
  return (await ctx.request(page(draft.id), { method: 'PATCH', headers: headers(draft.rev), body })) as WikiSaved;
}

/** The page as stored, to edit: read by its path it has the addresses of the pages it links to in place of `entry:<id>`. */
export async function stored(id: string, ctx: CallContext): Promise<WikiSaved> {
  return (await ctx.request(page(id))) as WikiSaved;
}

/** Saves a page's title and text over revision `rev`. */
export async function save(id: string, rev: number, title: string, body: string, ctx: CallContext): Promise<WikiSaved> {
  const data = { title: title.trim(), body };
  return (await ctx.request(page(id), { method: 'PATCH', headers: headers(rev), body: { data } })) as WikiSaved;
}

/** Moves a page, with the pages below it; its path before (`from`) and after. */
export async function move(plan: WikiMove, from: string, ctx: CallContext): Promise<WikiMoved> {
  const body = { parent_id: plan.parent || null, after: plan.after || null };
  const moved = (await ctx.request(`${page(plan.id)}/move`, { method: 'POST', headers: headers(), body })) as WikiSaved;
  return { from, to: moved.path ?? from };
}

/** Deletes pages, given parents first: the deepest go first, since a page with pages below it is not deleted. */
export async function remove(ids: readonly string[], ctx: CallContext): Promise<null> {
  for (const id of [...ids].reverse()) {
    await ctx.request(`${page(id)}?force=true`, { method: 'DELETE', headers: headers() });
  }
  return null;
}

/** Makes revision `old` the page again, as a new revision over `rev`. */
export async function restore(id: string, old: number, rev: number, ctx: CallContext): Promise<WikiSaved> {
  return (await ctx.request(`${page(id)}/revisions/${old}/restore`, { method: 'POST', headers: headers(rev) })) as WikiSaved;
}

/** Uploads a file (the server keeps it to the user, whatever the form says). */
export async function upload(file: File, ctx: CallContext): Promise<WikiFile> {
  const form = new FormData();
  form.append('file', file);
  return (await ctx.request(`${API}/media`, { method: 'POST', headers: headers(), body: form })) as WikiFile;
}

/** Puts Markdown in at the cursor of the editor in `#wiki-editor`, whose text is the editor's own, not the page's
 *  state. False when there is none. */
export async function insert(markdown: string, block: boolean, _ctx: CallContext): Promise<boolean> {
  return await insertMarkdown(document.getElementById('wiki-editor'), markdown, { block });
}
