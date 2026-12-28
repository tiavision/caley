// The `wikiNote` action: a wiki page made from a mail or an event (<wiki-note>, on the mail, calendar and search pages).
// Apart from the wiki page's own actions (wiki.ts), which bring the editor's and the Markdown parser's code.
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiSaved } from '../lib/wiki.ts';
import { noteBody, type WikiNote } from '../lib/wiki-links.ts';

const PAGES = '/wiki-api/admin/api/collections/pages/entries';

/** Creates the page of `note` in `space` ('' the user's own wiki), with the text of the `template` chosen ('' none). */
export async function create(note: WikiNote, form: { title: string; withText: boolean; parent: string; template: string }, space: string, ctx: CallContext): Promise<WikiSaved> {
  const query = space ? `?space=${encodeURIComponent(space)}` : '';
  const from = form.template ? ((await ctx.request(`${PAGES}/${encodeURIComponent(form.template)}${query}`)) as WikiSaved).data.body : null;
  const body = { parent_id: form.parent || null, data: { title: form.title.trim(), body: noteBody(note, form.withText, from ?? '') } };
  // (hazel-cms wants the header on each write, as in wiki.ts)
  return (await ctx.request(`${PAGES}${query}`, { method: 'POST', headers: { 'X-CMS-Request': '1' }, body })) as WikiSaved;
}
