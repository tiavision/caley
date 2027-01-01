// `wiki` actions: the wiki's writes. hazel-cms wants a header on each (`X-CMS-Request`, which another site's form
// cannot send) and the revision a change started from (`If-Match`; a page changed meanwhile is a 409), which an
// action attribute cannot give. `space` is the wiki the page is in, '' the user's own (src/lib/wiki.ts). An encrypted wiki's
// pages go through src/lib/sealed-wiki.ts, which encrypts and decrypts them here.
import { wikiFileMax } from '../lib/wiki-files.ts';
import { Stopped, stopUploads, uploadFile } from '../lib/wiki-upload.ts';
import { insertMarkdown, mergeText, placeFile, type RtFiles } from '@tiavision/sinter-richtext';
import { parse } from '@tiaforge-ui/sinter-markdown';
import { m } from '@tiaforge-ui/sinter/messages';
import type { CallContext } from '@tiaforge-ui/sinter';
import * as sealed from '../lib/sealed-wiki.ts';
import { unlockVault } from '../lib/pgp/unlock.ts';
import { wikiConflict, wikiDids, wikiFileInsert, wikiFormulas, wikiLockText, wikiSealed, wikiSpaceId, wikiPublicUrl, wikiStage, wikiTickedText, wikiTrashed, wikiUnticked, type KeyAsk, type WikiCard, type WikiChange, type WikiChanged, type WikiDids, type WikiLogged, type WikiDraft, type WikiHit, type WikiImport, type WikiLock, type WikiMove, type WikiMoved, type WikiNode, type WikiOutcome, type WikiRecent, type WikiRevision, type WikiRevisionShown, type WikiRole, type WikiSaved, type WikiShown, type WikiSpace, type WikiStage, type WikiTick, type WikiTrashItem, type WikiTrashed } from '../lib/wiki.ts';
import { agentWikiLevel, withWikiLevel, type AgentConnection, type AgentWikiLevel } from '../lib/agents.ts';
import { backOutside } from '../lib/history-back.ts';
import { liveEditor } from '../lib/wiki-live.ts';
import type { WikiFile } from '../sinter.types.ts';

const API = '/wiki-api/admin/api';
const PAGES = `${API}/collections/pages/entries`;
const TRASH = `${API}/collections/pages/trash`;
const SPACES = `${API}/spaces`;

const spaceUrl = (id: string) => `${SPACES}/${encodeURIComponent(wikiSpaceId(id) ?? '')}`;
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
  if (wikiSealed(space)) return sealed.add(parent, data, space, ctx);
  return (await ctx.request(at(PAGES, space), { method: 'POST', headers: headers(), body: { parent_id: parent || null, data } })) as WikiSaved;
}

/** Saves what changed of a page (`data`) over its revision `rev`; a 409 with the page as it is now when that is another. */
async function change(id: string, rev: number, data: { title?: string; slug?: string; body?: string; stage?: WikiStage | null }, space: string, ctx: CallContext): Promise<WikiSaved> {
  if (wikiSealed(space)) return sealed.change(id, rev, data, space, ctx);
  return (await ctx.request(at(page(id), space), { method: 'PATCH', headers: headers(rev), body: { data } })) as WikiSaved;
}

/** Creates the page of the form, or saves its title and address; the page as it is now. */
export async function saveDraft(draft: WikiDraft, space: string, ctx: CallContext): Promise<WikiSaved> {
  const title = draft.title.trim();
  if (!draft.id) {
    const text = draft.template ? (await stored(draft.template, space, ctx)).data.body : '';
    return create(draft.parent, text ? { title, body: text } : { title }, space, ctx);
  }
  const slug = draft.slug.trim();
  return change(draft.id, draft.rev, slug && !wikiSealed(space) ? { title, slug } : { title }, space, ctx);
}

/** The page as stored, to edit: read by its path it has the addresses of the pages it links to in place of `entry:<id>`. */
export async function stored(id: string, space: string, ctx: CallContext): Promise<WikiSaved> {
  if (wikiSealed(space)) return sealed.stored(id, space, ctx);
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
  if (live?.joined) return { saved: await live.save(title.trim(), body, ctx), merged: null };
  for (let i = 0; ; i++) {
    try {
      return { saved: await change(base.id, base.rev, { title: title.trim(), body }, space, ctx), merged: null };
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
      return await change(id, now.rev, { body }, space, ctx);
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
      return await change(id, now.rev, { stage }, space, ctx);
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
  if (wikiSealed(space)) return sealed.board(space, ctx);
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

/** Drops what was typed in this editor since the last save, or `all` that anybody typed. Whether unsaved text is left in the page. */
export async function discard(all: boolean, ctx: CallContext): Promise<boolean> {
  const live = liveEditor();
  return live?.joined ? live.discard(ctx, all) : false;
}

/** Moves a page, with the pages below it; its path before (`from`) and after. */
export async function move(plan: WikiMove, from: string, space: string, ctx: CallContext): Promise<WikiMoved> {
  if (wikiSealed(space)) {
    await sealed.move(plan.id, plan.parent, plan.after, space, ctx);
    return { from, to: from };
  }
  const body = { parent_id: plan.parent || null, after: plan.after || null };
  const moved = (await ctx.request(at(`${page(plan.id)}/move`, space), { method: 'POST', headers: headers(), body })) as WikiSaved;
  return { from, to: moved.path ?? from };
}

/** Puts pages in the trash, given parents first: the deepest go first, since a page with pages below it is not deleted. */
export async function remove(ids: readonly string[], space: string, ctx: CallContext): Promise<null> {
  if (wikiSealed(space)) {
    await sealed.remove(ids, space, ctx);
    return null;
  }
  for (const id of [...ids].reverse()) {
    await ctx.request(at(page(id), space, { force: 'true' }), { method: 'DELETE', headers: headers() });
  }
  return null;
}

/** What is in the trash, last deleted first. */
export async function trash(space: string, ctx: CallContext): Promise<WikiTrashed[]> {
  if (wikiSealed(space)) return sealed.trash(space, ctx);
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
      const page = wikiSealed(space) ? await sealed.untrash(id, space, ctx)
        : (await ctx.request(at(`${TRASH}/${encodeURIComponent(id)}/restore`, space), { method: 'POST', headers: headers() })) as WikiSaved;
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
      if (wikiSealed(space)) await sealed.erase(id, space, ctx);
      else await ctx.request(at(`${TRASH}/${encodeURIComponent(id)}`, space), { method: 'DELETE', headers: headers() });
    } catch (e) {
      if (!isGone(e)) throw e;
    }
  }
  return null;
}

/** What was done in a wiki lately (the log goes back 30 days), a hundred entries of the log more with each of `pages`. */
export async function changes(space: string, pages: number, ctx: CallContext): Promise<WikiDids> {
  const log: WikiLogged[] = [];
  let before: number | null = null;
  for (let i = 0; i < pages; i++) {
    const params: Record<string, string> = { collections: wikiSealed(space) ? 'sealed' : 'pages', limit: '100', ...(before ? { before: String(before) } : {}) };
    const part = (await ctx.request(`${API}/changes?${new URLSearchParams(space ? { ...params, space: wikiSpaceId(space) ?? '' } : params)}`)) as { items: WikiLogged[]; next?: number | null };
    log.push(...part.items);
    before = part.next ?? null;
    if (!before) break;
  }
  if (!wikiSealed(space)) return { items: wikiDids(log), more: before !== null };
  // (there a page's address is its id alone)
  return { items: wikiDids(await sealed.openedLog(log, space, ctx)).map((c) => ({ ...c, path: c.id })), more: before !== null };
}

/** What changed from the version `from` of a page to `to`. */
export async function compared(id: string, from: number, to: number, space: string, ctx: CallContext): Promise<WikiChanged> {
  const one = async (rev: number) => {
    const { data } = wikiSealed(space) ? await sealed.version(id, rev, space, ctx)
      : ((await ctx.request(at(`${page(id)}/revisions/${rev}`, space))) as WikiRevisionShown);
    return { title: data.title, body: wikiFormulas(parse(data.body ?? ''))!, stage: data.stage ?? null };
  };
  const [before, after, { changedBetween }] = await Promise.all([one(from), one(to), import('../lib/wiki-diff.ts')]);
  return { from, to, ...changedBetween(before, after, { ticked: m.wiki_diffTicked(), unticked: m.wiki_diffUnticked() }) };
}

/** Makes revision `old` the page again, as a new revision over `rev`. */
export async function restore(id: string, old: number, rev: number, space: string, ctx: CallContext): Promise<WikiSaved> {
  if (wikiSealed(space)) return sealed.restore(id, old, rev, space, ctx);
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

/** Uploads a file into the wiki shown; null: the user stopped it. */
export async function upload(file: File, space: string, maxMb: number | undefined, ctx: CallContext): Promise<WikiFile | null> {
  try {
    if (wikiSealed(space)) return await (await import('../lib/sealed-files.ts')).upload(file, space, ctx, undefined, wikiFileMax(maxMb));
    return await uploadFile(file, at('', space), ctx, wikiFileMax(maxMb));
  } catch (e) {
    if (e instanceof Stopped) return null;
    throw e;
  }
}

/** Stops the uploads under way. */
export async function stopUploading(_ctx: CallContext): Promise<void> {
  stopUploads();
}

/** Reads a zip archive of Markdown files into the wiki shown; `plan`: only says what that would do. */
export async function importPages(file: File, plan: boolean, space: string, ctx: CallContext): Promise<WikiImport> {
  const form = new FormData();
  form.append('file', file);
  const url = at(`${API}/collections/pages/import`, space, plan ? { dry_run: 'true' } : {});
  return (await ctx.request(url, { method: 'POST', headers: headers(), body: form })) as WikiImport;
}

/** Makes a space (`id` empty; `encrypted`: an encrypted wiki), or gives one another name. */
export async function saveSpace(id: string, name: string, encrypted: boolean, ctx: CallContext): Promise<WikiSpace> {
  if (!id && encrypted) return sealed.create(name.trim(), ctx);
  const body = { name: name.trim() };
  const saved = (await ctx.request(id ? spaceUrl(id) : SPACES, { method: id ? 'PATCH' : 'POST', headers: headers(), body })) as WikiSpace;
  return id ? { ...saved, id } : saved;
}

/** Deletes a space with its pages and files. */
export async function removeSpace(id: string, ctx: CallContext): Promise<null> {
  await ctx.request(`${spaceUrl(id)}?force=true`, { method: 'DELETE', headers: headers() });
  return null;
}

/** Adds the person whose sign-in has this address to a space, takes a person out, or gives an encrypted one a new key.
 *  Answers whose OpenPGP keys the user has to confirm before that is done (`confirmed`: the fingerprints of those they
 *  have), none when it is; only an encrypted wiki asks. */
export async function changePeople(space: string, change: WikiChange, confirmed: string[], ctx: CallContext): Promise<KeyAsk[]> {
  if (wikiSealed(space)) return sealed.changePeople(space, change, confirmed, ctx);
  if (change.do === 'add') {
    await ctx.request(`${spaceUrl(space)}/members`, { method: 'POST', headers: headers(), body: { email: change.email.trim(), role: change.role } });
  } else if (change.do === 'remove') {
    await ctx.request(memberUrl(space, change.person), { method: 'DELETE', headers: headers() });
  }
  return [];
}

export async function setRole(space: string, person: string, role: WikiRole, ctx: CallContext): Promise<null> {
  await ctx.request(memberUrl(space, person), { method: 'PATCH', headers: headers(), body: { role } });
  return null;
}

/** Leaves a space; `me`: the user's own id. */
export async function leaveSpace(space: string, me: string, ctx: CallContext): Promise<null> {
  if (wikiSealed(space)) await sealed.leave(space, ctx);
  else await ctx.request(memberUrl(space, me), { method: 'DELETE', headers: headers() });
  return null;
}

/** Puts Markdown in at the cursor of the editor in `#wiki-editor`, whose text is the editor's own, not the page's
 *  state. False when there is none. */
export async function insert(markdown: string, block: boolean, _ctx: CallContext): Promise<boolean> {
  const editor = document.getElementById('wiki-editor');
  // (the closed dialog left the focus on the button that opened it, where typing on would press that; before the text
  // goes in, so that the cursor goes behind it)
  editor?.querySelector<HTMLElement>('textarea, [contenteditable="true"]')?.focus();
  return await insertMarkdown(editor, markdown, { block });
}

/** Uploads the files pasted or dropped into the editor in `#wiki-editor`, and puts each where it was dropped. One that fails
 *  leaves nothing in the text; the others go in, and then the first error is thrown. */
export async function place({ files }: RtFiles, space: string, maxMb: number | undefined, ctx: CallContext): Promise<void> {
  const editor = document.getElementById('wiki-editor');
  const errors: unknown[] = [];
  for (const { id, file } of files) {
    try {
      const made = await upload(file, space, maxMb, ctx);
      if (!made) { await placeFile(editor, id, null); continue; }
      const { text, block } = wikiFileInsert(made);
      await placeFile(editor, id, text, { block });
    } catch (e) {
      errors.push(e);
      await placeFile(editor, id, null);
    }
  }
  if (errors.length) throw errors[0];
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

// ── Reading an encrypted wiki ─────────────────────────────────────────────────────────────────────────────
// What the page asks hazel-cms for by URL in a readable one (wiki/index.html).

/** Whether the encrypted wiki can be read here, or why not. */
export async function lockOf(space: string, ctx: CallContext): Promise<{ lock: WikiLock; asked?: KeyAsk }> {
  return sealed.lockOf(space, ctx);
}

/** Takes the key an owner gave the user: they accept that the owner's OpenPGP key is the one of this fingerprint. */
export async function acceptKey(space: string, fingerprint: string, ctx: CallContext): Promise<null> {
  const { lock } = await sealed.lockOf(space, ctx, fingerprint);
  if (lock !== 'open') throw new Error(wikiLockText(lock));
  return null;
}

/** Unlocks the vault with this browser's passkey. */
export async function unlock(): Promise<boolean> {
  return await unlockVault();
}

export async function sealedTree(space: string, ctx: CallContext): Promise<WikiNode[]> {
  return sealed.tree(space, ctx);
}

export async function sealedPage(path: string, space: string, ctx: CallContext): Promise<WikiShown> {
  return sealed.read(path, space, ctx);
}

export async function sealedRecent(space: string, ctx: CallContext): Promise<WikiRecent[]> {
  return sealed.recent(space, ctx);
}

export async function sealedSearch(q: string, space: string, ctx: CallContext): Promise<WikiHit[]> {
  return sealed.search(q, space, ctx);
}

export async function sealedLinks(id: string, space: string, ctx: CallContext): Promise<{ id: string; title: string; path: string }[]> {
  return sealed.linkedFrom(id, space, ctx);
}

export async function sealedVersions(id: string, space: string, ctx: CallContext): Promise<WikiRevision[]> {
  return sealed.versions(id, space, ctx);
}

export async function sealedVersion(id: string, rev: number, space: string, ctx: CallContext): Promise<WikiRevisionShown> {
  return sealed.version(id, rev, space, ctx);
}
