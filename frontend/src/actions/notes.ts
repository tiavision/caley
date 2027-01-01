// The `notes` actions: "Link to…" in a task's notes and an event's description (<note-link>).
import type { CallContext } from '@tiaforge-ui/sinter';
import { insertMarkdown } from '@tiavision/sinter-richtext';
import type { Message, MessageRef } from '../lib/MailTypes.ts';
import { mailMid } from '../lib/mail-tasks.ts';
import type { NotePage } from '../lib/note-links.ts';
import { openedMails } from '../lib/opened-mails.ts';
import type { WikiRecent, WikiSpace } from '../lib/wiki.ts';

const API = '/wiki-api/admin/api';
const SHOWN = 5;

/** The mails opened last in this browser, as they are now; those deleted since, or of another user of it, are not among them. */
export async function openedLast(ctx: CallContext): Promise<Message[]> {
  const read = (ref: MessageRef) => ctx.request(`/api/email/message?${new URLSearchParams({ account_id: ref.account_id, mailbox: ref.mailbox, uid: String(ref.uid) })}`) as Promise<Message>;
  const all = await Promise.all(openedMails().slice(0, SHOWN).map(async (at) => {
    try {
      const msg = await read(at).catch(() => null);
      if (msg && mailMid(msg) === at.mid) return msg;
      // (moved meanwhile)
      return await read((await ctx.request(`/api/email/locate?mid=${encodeURIComponent(at.mid)}`)) as MessageRef);
    } catch { return null; }
  }));
  return all.filter((msg) => msg !== null);
}

/** The pages changed last, of all the user's wikis but the encrypted ones, which the list of wikis does not name. */
export async function pagesLast(ctx: CallContext): Promise<NotePage[]> {
  const { items: spaces } = (await ctx.request(`${API}/spaces`)) as { items: WikiSpace[] };
  const lists = await Promise.allSettled(spaces.map(async (s) => {
    const space = s.personal ? '' : s.id;
    const query = new URLSearchParams({ sort: '-updated_at', limit: String(SHOWN), fields: 'title', ...(space ? { space } : {}) });
    const { items } = (await ctx.request(`${API}/collections/pages/entries?${query}`)) as { items: WikiRecent[] };
    return items.map((p) => ({ id: p.id, title: p.data.title ?? '', space, name: s.personal ? '' : s.name, at: p.updated_at }));
  }));
  return lists.flatMap((l) => (l.status === 'fulfilled' ? l.value : [])).sort((a, b) => b.at.localeCompare(a.at)).slice(0, SHOWN).map(({ at: _, ...page }) => page);
}

/** The editor of the open form that takes links. */
const editor = () => document.querySelector('dialog[open] .note-editor[data-links]');

const focused = () => {
  const field = editor();
  // (the closed dialog left the focus on the button that opened it, where typing on would press that)
  field?.querySelector<HTMLElement>('[contenteditable="true"]')?.focus();
  return field;
};

/** Puts Markdown in at the cursor of the note being written. False when there is no editor. */
export async function insert(markdown: string, _ctx: CallContext): Promise<boolean> {
  return await insertMarkdown(focused(), markdown);
}

/** The editor's own fields for a link to an address, as its key for a link opens them. */
export function webLink(_ctx: CallContext): void {
  focused()?.querySelector<HTMLElement>('[data-rt-command="link"]')?.click();
}
