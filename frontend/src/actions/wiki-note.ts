// The `wikiNote` action: a mail, an event or a contact put into the wiki, as a page of its own or at the end of one
// that is there (<wiki-note>, on the mail, calendar, search and contacts pages).
// Apart from the wiki page's own actions (wiki.ts), which bring the editor's and the Markdown parser's code.
import type { CallContext } from '@tiaforge-ui/sinter';
import { apiFetch } from '../lib/api.ts';
import { decryptedFiles } from '../lib/decrypted-files.ts';
import { wikiConflict, wikiTitle, type WikiSaved } from '../lib/wiki.ts';
import { noteBody, noteFileLink, withNote, type WikiNote, type WikiNoted, type WikiNoteFile } from '../lib/wiki-links.ts';
import type { WikiFile } from '../sinter.types.ts';

const API = '/wiki-api/admin/api';
const PAGES = `${API}/collections/pages/entries`;
// (hazel-cms wants the header on each write, as in wiki.ts)
const WRITE = { 'X-CMS-Request': '1' };

const entry = (id: string, query: string) => `${PAGES}/${encodeURIComponent(id)}${query}`;

async function fileOf(f: WikiNoteFile): Promise<File> {
  let data: BlobPart;
  if (f.url) {
    const res = await apiFetch(f.url);
    if (!res.ok) throw new Error(`${res.status}`);
    data = await res.blob();
  } else {
    // (dropped meanwhile when the page was hidden or the vault locked)
    const bytes = decryptedFiles.get(f.name);
    if (!bytes) throw new Error('no longer decrypted');
    data = bytes as BlobPart;
  }
  return new File([data], f.name, { type: f.type });
}

/** Uploads the attachments into the wiki: the Markdown that shows them, and the names of those that did not get there. */
async function upload(files: readonly WikiNoteFile[], query: string, ctx: CallContext): Promise<{ links: string[]; failed: string[] }> {
  const links: string[] = [], failed: string[] = [];
  for (const f of files) {
    try {
      const form = new FormData();
      form.append('file', await fileOf(f));
      links.push(noteFileLink(f.name, (await ctx.request(`${API}/media${query}`, { method: 'POST', headers: WRITE, body: form })) as WikiFile));
    } catch {
      failed.push(f.name);
    }
  }
  return { links, failed };
}

/** What the form says: the text and the attachments (`files`, by their index) that go along; the page it is added to
 *  (`page`), or '' for a new one with this title, below `parent`, with the text of the `template` ('' none). */
export interface WikiNoteForm {
  page: string;
  title: string;
  withText: boolean;
  files: readonly number[];
  parent: string;
  template: string;
}

/** Puts `note` into the wiki `space` ('' the user's own). */
export async function save(note: WikiNote, form: WikiNoteForm, space: string, ctx: CallContext): Promise<WikiNoted> {
  const query = space ? `?space=${encodeURIComponent(space)}` : '';
  const stored = async (id: string) => (await ctx.request(entry(id, query))) as WikiSaved;
  const from = !form.page && form.template ? (await stored(form.template)).data.body : null;
  // (the page's own answer first: one that is gone takes no uploads)
  let page = form.page ? await stored(form.page) : null;
  const { links, failed } = await upload((note.files ?? []).filter((_, i) => form.files.includes(i)), query, ctx);
  const done = (saved: WikiSaved): WikiNoted => ({ id: saved.id, path: saved.path ?? '', title: wikiTitle(saved.data), failed });
  if (!page) {
    const body = { parent_id: form.parent || null, data: { title: form.title.trim(), body: noteBody(note, form.withText, from ?? '', links) } };
    return done((await ctx.request(`${PAGES}${query}`, { method: 'POST', headers: WRITE, body })) as WikiSaved);
  }
  // A save like any other over the page as it is now; whoever edits it live gets the addition into their text.
  for (let i = 0; ; i++) {
    const body = { data: { body: withNote(page.data.body ?? '', note, form.withText, links) } };
    try {
      return done((await ctx.request(entry(page.id, query), { method: 'PATCH', headers: { ...WRITE, 'If-Match': `"${page.rev}"` }, body })) as WikiSaved);
    } catch (e) {
      if (!wikiConflict(e as { status: number | null; body: unknown }) || i === 4) throw e;
      page = await stored(page.id);
    }
  }
}
