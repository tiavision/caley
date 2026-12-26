// The `wikiNote` action: a wiki page made from a mail or an event (<wiki-note>, on the mail, calendar and search pages).
// Apart from the wiki page's own actions (wiki.ts), which bring the editor's and the Markdown parser's code.
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiSaved } from '../lib/wiki.ts';

/** Creates a page with its text in `space` ('' the user's own wiki). */
export async function create(note: { title: string; body: string; parent: string }, space: string, ctx: CallContext): Promise<WikiSaved> {
  const url = `/wiki-api/admin/api/collections/pages/entries${space ? `?space=${encodeURIComponent(space)}` : ''}`;
  const body = { parent_id: note.parent || null, data: { title: note.title.trim(), body: note.body } };
  // (hazel-cms wants the header on each write, as in wiki.ts)
  return (await ctx.request(url, { method: 'POST', headers: { 'X-CMS-Request': '1' }, body })) as WikiSaved;
}
