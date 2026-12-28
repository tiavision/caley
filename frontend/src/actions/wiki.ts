// `wiki` actions: the wiki's writes. hazel-cms wants a header on each (`X-CMS-Request`, which another site's form
// cannot send) and the revision a change started from (`If-Match`; a page changed meanwhile is a 409), which an
// action attribute cannot give. `space` is the wiki the page is in, '' the user's own (src/lib/wiki.ts).
import { insertMarkdown, mergeText } from '@tiavision/sinter-richtext';
import { parse } from '@tiaforge-ui/sinter-markdown';
import { m } from '@tiaforge-ui/sinter/messages';
import type { CallContext } from '@tiaforge-ui/sinter';
import { wikiConflict, wikiPublicUrl, wikiStage, wikiTickedText, wikiTrashed, wikiUnticked, type WikiCard, type WikiDraft, type WikiImport, type WikiMove, type WikiMoved, type WikiOutcome, type WikiRole, type WikiSaved, type WikiSpace, type WikiStage, type WikiTick, type WikiTrashItem, type WikiTrashed } from '../lib/wiki.ts';
import { agentWikiLevel, withWikiLevel, type AgentConnection, type AgentWikiLevel } from '../lib/agents.ts';
import { backOutside } from '../lib/history-back.ts';
import { liveEditor } from '../lib/wiki-live.ts';
import type { WikiFile } from '../sinter.types.ts';

const API = '/wiki-api/admin/api';
const PAGES = `${API}/collections/pages/entries`;
const TRASH = `${API}/collections/pages/trash`;
const SPACES = `${API}/spaces`;

const spaceUrl = (id: string) => `${SPACES}/${encodeURIComponent(id)}`;
const memberUrl = (space: string, person: string) => `${spaceUrl(space)}/members/${encodeURIComponent(person)}`;

function headers(rev?: number): Record<string, string> {
  return rev === undefined ? { 'X-CMS-Request': '1' } : { 'X-CMS-Request': '1', 'If-Match': `"${rev}"` };
}

/** `url` with its parameters, and the space unless it is the user's own. */
function at(url: string, space: string, params: Record<string, string> = {}): string {
  const query = new URLSearchParams(space ? { ...params, space } : params).toString();
  return query ? `${url}?${query}` : url;
}

const page = (id: string) => `${PAGES}/${encodeURIComponent(id)}`;

async function create(parent: string, data: { title: string; body?: string }, space: string, ctx: CallContext): Promise<WikiSaved> {
  return (await ctx.request(at(PAGES, space), { method: 'POST', headers: headers(), body: { parent_id: parent || null, data } })) as WikiSaved;
}

/** Creates the page of the form, or saves its title and address; the page as it is now. */
export async function saveDraft(draft: WikiDraft, space: string, ctx: CallContext): Promise<WikiSaved> {
  const title = draft.title.trim();
  if (!draft.id) {
    const text = draft.template ? (await stored(draft.template, space, ctx)).data.body : '';
    return create(draft.parent, text ? { title, body: text } : { title }, space, ctx);
  }
  const slug = draft.slug.trim();
  const body = { data: slug ? { title, slug } : { title } };
  return (await ctx.request(at(page(draft.id), space), { method: 'PATCH', headers: headers(draft.rev), body })) as WikiSaved;
}

/** The page as stored, to edit: read by its path it has the addresses of the pages it links to in place of `entry:<id>`. */
export async function stored(id: string, space: string, ctx: CallContext): Promise<WikiSaved> {
  return (await ctx.request(at(page(id), space))) as WikiSaved;
}

/** Saves a copy of a page as a template, its checklists unticked, under `parent`, the page of the templates, which is
 *  made first when the wiki has none (''); the template. */
export async function saveTemplate(id: string, parent: string, space: string, ctx: CallContext): Promise<WikiSaved> {
  const { data } = await stored(id, space, ctx);
  const above = parent || (await create('', { title: m.wiki_templates(), body: m.wiki_templatesText() }, space, ctx)).id;
  return create(above, { title: data.title, body: wikiUnticked(data.body ?? '', parse) }, space, ctx);
}

/** Saves a page's title and text. Edited live, the shared text is what is saved, with what everyone typed. Otherwise
 *  they go over `base`, the page they started from; what somebody else saved meanwhile is put together with them, and
 *  only an edit of the same words comes back unsaved, for the user to look at. */
export async function save(base: WikiSaved, title: string, body: string, space: string, ctx: CallContext): Promise<WikiOutcome> {
  const live = liveEditor();
  if (live?.joined) return { saved: await live.save(title.trim(), body, (url, init) => ctx.request(url, init)), merged: null };
  for (let i = 0; ; i++) {
    try {
      const data = { title: title.trim(), body };
      const saved = await ctx.request(at(page(base.id), space), { method: 'PATCH', headers: headers(base.rev), body: { data } });
      return { saved: saved as WikiSaved, merged: null };
    } catch (e) {
      const now = wikiConflict(e as { status: number | null; body: unknown });
      if (!now || i === 4) throw e;
      const text = await mergeText(base.data.body ?? '', body, now.data.body ?? '');
      if (title.trim() === base.data.title) title = now.data.title;
      base = now;
      body = text.text;
      if (text.conflict) return { saved: null, merged: { base, title, body } };
    }
  }
}

/** Ticks a checklist item of a page that is read, not edited: a save like any other, of the page as it is stored now
 *  (somebody who edits it live gets the tick into their text). The page, or null when the item is no longer in it. */
export async function tick(id: string, item: WikiTick, space: string, ctx: CallContext): Promise<WikiSaved | null> {
  for (let i = 0; ; i++) {
    const now = await stored(id, space, ctx);
    const text = now.data.body ?? '';
    const body = wikiTickedText(text, item, parse);
    if (body === null) return null;
    if (body === text) return now;
    try {
      return (await ctx.request(at(page(id), space), { method: 'PATCH', headers: headers(now.rev), body: { data: { body } } })) as WikiSaved;
    } catch (e) {
      if (!wikiConflict(e as { status: number | null; body: unknown }) || i === 4) throw e;
    }
  }
}

/** Gives a page a status, or takes it away (null): a save of that alone, of the page as it is stored now. */
export async function setStage(id: string, stage: WikiStage | null, space: string, ctx: CallContext): Promise<WikiSaved> {
  for (let i = 0; ; i++) {
    const now = await stored(id, space, ctx);
    if ((now.data.stage ?? null) === stage) return now;
    try {
      return (await ctx.request(at(page(id), space), { method: 'PATCH', headers: headers(now.rev), body: { data: { stage } } })) as WikiSaved;
    } catch (e) {
      if (!wikiConflict(e as { status: number | null; body: unknown }) || i === 4) throw e;
    }
  }
}

interface Listed {
  items: { id: string; path: string; updated_at: string; data: { title?: string | null; stage?: string | null } }[];
  next: string | null;
}

/** The pages with a status, the last changed first. (Sorted by it, those without one come last.) */
export async function board(space: string, ctx: CallContext): Promise<WikiCard[]> {
  const cards: WikiCard[] = [];
  for (let cursor: string | null = ''; cursor !== null; ) {
    const params: Record<string, string> = { sort: '-stage', limit: '100', fields: 'title,stage', ...(cursor ? { cursor } : {}) };
    const listed = (await ctx.request(at(PAGES, space, params))) as Listed;
    for (const p of listed.items) {
      const stage = wikiStage(p.data.stage);
      if (stage) cards.push({ id: p.id, title: p.data.title ?? '', path: p.path, stage, changed: p.updated_at });
    }
    cursor = listed.items.at(-1)?.data.stage ? listed.next : null;
  }
  return cards.sort((a, b) => b.changed.localeCompare(a.changed));
}

/** Drops what was typed since the last save; edited live, for everyone who writes there. */
export async function discard(ctx: CallContext): Promise<null> {
  const live = liveEditor();
  if (live?.joined) await live.discard((url, init) => ctx.request(url, init));
  return null;
}

/** Moves a page, with the pages below it; its path before (`from`) and after. */
export async function move(plan: WikiMove, from: string, space: string, ctx: CallContext): Promise<WikiMoved> {
  const body = { parent_id: plan.parent || null, after: plan.after || null };
  const moved = (await ctx.request(at(`${page(plan.id)}/move`, space), { method: 'POST', headers: headers(), body })) as WikiSaved;
  return { from, to: moved.path ?? from };
}

/** Puts pages in the trash, given parents first: the deepest go first, since a page with pages below it is not deleted. */
export async function remove(ids: readonly string[], space: string, ctx: CallContext): Promise<null> {
  for (const id of [...ids].reverse()) {
    await ctx.request(at(page(id), space, { force: 'true' }), { method: 'DELETE', headers: headers() });
  }
  return null;
}

/** What is in the trash, last deleted first. */
export async function trash(space: string, ctx: CallContext): Promise<WikiTrashed[]> {
  const items: WikiTrashItem[] = [];
  for (let before: string | null = ''; before !== null; ) {
    const page = (await ctx.request(at(TRASH, space, before ? { limit: '100', before } : { limit: '100' }))) as { items: WikiTrashItem[]; next: string | null };
    items.push(...page.items);
    before = page.next;
  }
  return wikiTrashed(items);
}

/** Someone else has taken it out of the trash meanwhile. */
const isGone = (e: unknown) => (e as { status?: number | null }).status === 404;

/** Brings deleted pages back, given parents first, so that each finds the page it was under; the first of them. */
export async function untrash(ids: readonly string[], space: string, ctx: CallContext): Promise<WikiSaved> {
  let first: WikiSaved | null = null;
  for (const id of ids) {
    try {
      const page = (await ctx.request(at(`${TRASH}/${encodeURIComponent(id)}/restore`, space), { method: 'POST', headers: headers() })) as WikiSaved;
      first ??= page;
    } catch (e) {
      if (!first || !isGone(e)) throw e;
    }
  }
  if (!first) throw new Error('nothing to restore');
  return first;
}

/** Deletes pages in the trash for good, those below others first: what is left after a failure is still one deletion. */
export async function erase(ids: readonly string[], space: string, ctx: CallContext): Promise<null> {
  for (const id of [...ids].reverse()) {
    try {
      await ctx.request(at(`${TRASH}/${encodeURIComponent(id)}`, space), { method: 'DELETE', headers: headers() });
    } catch (e) {
      if (!isGone(e)) throw e;
    }
  }
  return null;
}

/** Makes revision `old` the page again, as a new revision over `rev`. */
export async function restore(id: string, old: number, rev: number, space: string, ctx: CallContext): Promise<WikiSaved> {
  return (await ctx.request(at(`${page(id)}/revisions/${old}/restore`, space), { method: 'POST', headers: headers(rev) })) as WikiSaved;
}

/** Makes a page readable by everyone with its link, or ends that; whether it is public now. */
export async function share(id: string, on: boolean, space: string, ctx: CallContext): Promise<boolean> {
  await ctx.request(at(`${page(id)}/${on ? 'share' : 'unshare'}`, space), { method: 'POST', headers: headers() });
  return on;
}

/** Puts a public page's address on the clipboard. */
export async function copyLink(id: string, _ctx: CallContext): Promise<void> {
  await navigator.clipboard.writeText(wikiPublicUrl(id));
}

/** Uploads a file into the wiki shown. */
export async function upload(file: File, space: string, ctx: CallContext): Promise<WikiFile> {
  const form = new FormData();
  form.append('file', file);
  return (await ctx.request(at(`${API}/media`, space), { method: 'POST', headers: headers(), body: form })) as WikiFile;
}

/** Reads a zip archive of Markdown files into the wiki shown; `plan`: only says what that would do. */
export async function importPages(file: File, plan: boolean, space: string, ctx: CallContext): Promise<WikiImport> {
  const form = new FormData();
  form.append('file', file);
  const url = at(`${API}/collections/pages/import`, space, plan ? { dry_run: 'true' } : {});
  return (await ctx.request(url, { method: 'POST', headers: headers(), body: form })) as WikiImport;
}

/** Makes a space (`id` empty), or gives one another name. */
export async function saveSpace(id: string, name: string, ctx: CallContext): Promise<WikiSpace> {
  const body = { name: name.trim() };
  return (await ctx.request(id ? spaceUrl(id) : SPACES, { method: id ? 'PATCH' : 'POST', headers: headers(), body })) as WikiSpace;
}

/** Deletes a space with its pages and files. */
export async function removeSpace(id: string, ctx: CallContext): Promise<null> {
  await ctx.request(`${spaceUrl(id)}?force=true`, { method: 'DELETE', headers: headers() });
  return null;
}

/** Adds the person whose sign-in has this address to a space. */
export async function addMember(space: string, email: string, role: WikiRole, ctx: CallContext): Promise<null> {
  await ctx.request(`${spaceUrl(space)}/members`, { method: 'POST', headers: headers(), body: { email: email.trim(), role } });
  return null;
}

export async function setRole(space: string, person: string, role: WikiRole, ctx: CallContext): Promise<null> {
  await ctx.request(memberUrl(space, person), { method: 'PATCH', headers: headers(), body: { role } });
  return null;
}

/** Takes a person out of a space; the user's own id: leaves it. */
export async function removeMember(space: string, person: string, ctx: CallContext): Promise<null> {
  await ctx.request(memberUrl(space, person), { method: 'DELETE', headers: headers() });
  return null;
}

/** Puts Markdown in at the cursor of the editor in `#wiki-editor`, whose text is the editor's own, not the page's
 *  state. False when there is none. */
export async function insert(markdown: string, block: boolean, _ctx: CallContext): Promise<boolean> {
  return await insertMarkdown(document.getElementById('wiki-editor'), markdown, { block });
}

/** Saves what the user's AI agents may do in a wiki (`levels` by the agent's id; the others stay as they are). */
export async function setAgentLevels(agents: readonly AgentConnection[], wiki: string, levels: Readonly<Record<string, AgentWikiLevel>>, ctx: CallContext): Promise<void> {
  for (const a of agents) {
    const level = levels[a.id];
    if (!level || level === agentWikiLevel(a.access, wiki)) continue;
    await ctx.request('/api/agent', { method: 'PUT', body: { id: a.id, access: withWikiLevel(a.access, wiki, level) } });
  }
}

/** The arrow over a page on phones: back to the contact, mail, event or task whose link opened it; false when it was not
 *  opened from another page of the app (the arrow then leads to the list of pages). */
export function leave(): boolean {
  return backOutside(['path', 'id']);
}
