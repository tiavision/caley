// The `mailTemplates` actions: the texts for mails kept in the user's wikis (src/lib/mail-text.ts), for <email-compose>.
import { insertMarkdown } from '@tiavision/sinter-richtext';
import type { CallContext } from '@tiaforge-ui/sinter';
import { m } from '@tiaforge-ui/sinter/messages';
import { withoutPictures } from '../lib/mail-pictures.ts';
import { pageForMail, type MailTemplateGroup } from '../lib/mail-text.ts';
import { wikiMailTemplates, wikiSpaceName, wikiTitle, type WikiNode, type WikiSaved, type WikiSpace } from '../lib/wiki.ts';

const API = '/wiki-api/admin/api';
const PAGES = `${API}/collections/pages`;

const at = (url: string, space: string) => (space ? `${url}?space=${encodeURIComponent(space)}` : url);

const tree = async (space: string, ctx: CallContext) => ((await ctx.request(at(`${PAGES}/tree`, space))) as { items: WikiNode[] }).items;

/** The templates of each of the user's wikis, their own first; a shared wiki without any is left out. */
export async function list(ctx: CallContext): Promise<MailTemplateGroup[]> {
  const spaces = ((await ctx.request(`${API}/spaces`)) as { items: WikiSpace[] }).items;
  const groups = await Promise.all(spaces.map(async (s) => {
    const space = s.personal ? '' : s.id;
    const { above, templates } = wikiMailTemplates(await tree(space, ctx));
    return { space, name: wikiSpaceName(s), path: above?.path ?? null, templates: templates.map((t) => ({ id: t.id, title: wikiTitle(t) })) };
  }));
  return groups.filter((g) => !g.space || g.templates.length);
}

/** Puts a template into the mail being written, at the cursor. */
export async function insert(id: string, space: string, ctx: CallContext): Promise<boolean> {
  const { data } = (await ctx.request(at(`${PAGES}/entries/${encodeURIComponent(id)}`, space))) as WikiSaved;
  return await insertMarkdown(document.getElementById('email-text'), pageForMail(data.body ?? ''), { block: true });
}

/** Saves a text as a template in the user's own wiki, whose page "Mail templates" is made first when there is none. */
export async function save(title: string, body: string, ctx: CallContext): Promise<null> {
  const create = async (parent: string | null, data: { title: string; body: string }) =>
    (await ctx.request(`${PAGES}/entries`, { method: 'POST', headers: { 'X-CMS-Request': '1' }, body: { parent_id: parent, data } })) as WikiSaved;
  const above = wikiMailTemplates(await tree('', ctx)).above ?? (await create(null, { title: m.mail_templates(), body: m.mail_templatesText() }));
  await create(above.id, { title: title.trim(), body: withoutPictures(body).trim() });
  return null;
}
