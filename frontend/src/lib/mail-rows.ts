// The rows of the mail list (mail/index.html): a mail, or a conversation of several, which unfolds into its mails.
// The server groups them (GET /email/messages?conversations=true); a list of single mails (the search, the user's
// setting off) has none. Marks, drags and keys go by rows; what is marked is always mails.
import { m } from '@tiaforge-ui/sinter/messages';
import { isRef, isSentMailbox, messageKey, toggled, type Drag, type MailView, type MessageRef, type Selection } from './mail.ts';
import type { Message } from './MailTypes.ts';
import { senderName } from './mailUtils.ts';

export interface MailRow {
  key: string;
  /** `mail`: one by itself; `talk`: a conversation; `part`: a mail of the unfolded conversation above */
  kind: 'mail' | 'talk' | 'part';
  /** what a click opens: the mail; of a conversation the first unread one, else the newest */
  msg: Message;
  /** what marking, moving or dragging the row means: of a conversation, its mails in the mailbox shown only */
  mails: Message[];
  /** all mails of a conversation, the oldest first */
  all: Message[];
  /** a conversation that is unfolded */
  open: boolean;
  /** the sender, or everyone who wrote in the conversation, the latest first */
  who: string;
  /** whom the avatar stands for */
  face: string;
  subject: string;
  sent_at: number | null;
  flags: string[];
  unread: boolean;
  flagged: boolean;
  attachments: boolean;
}

const nameOf = (msg: Message) => senderName(msg.from) || m.mail_unknownSender();

function rowOf(msg: Message, kind: 'mail' | 'part', subject = msg.subject ?? ''): MailRow {
  const who = nameOf(msg);
  return {
    key: messageKey(msg), kind, msg, mails: [msg], all: [msg], open: false, who, face: who, subject, sent_at: msg.sent_at, flags: msg.flags,
    unread: !msg.is_read, flagged: msg.is_flagged, attachments: msg.has_attachments && !msg.is_encrypted,
  };
}

/** A subject without the prefixes of answers and forwards: what a conversation is about. */
function bare(subject: string | null): string {
  return (subject ?? '').replace(/^(\s*(re|aw|antw|sv|fwd?|wg)\s*(\[\d+\])?:\s*)+/i, '').trim();
}

/** The list as rows; `unfolded`: keys of mails whose conversations show their mails. */
export function mailRows(list: Message[], unfolded: string[]): MailRow[] {
  const talks = new Map<unknown, Message[]>();
  for (const msg of list) {
    const id = msg.conversation ?? messageKey(msg);
    talks.get(id)?.push(msg) ?? talks.set(id, [msg]);
  }
  return [...talks].flatMap(([id, found]) => {
    // (all moved away or deleted: the others alone are no row of this mailbox)
    const mails = found.filter((msg) => !msg.elsewhere);
    if (!mails.length) return [];
    if (found.length === 1) return [rowOf(found[0]!, 'mail')];
    const all = found.toSorted((a, b) => (a.sent_at ?? Infinity) - (b.sent_at ?? Infinity) || a.rowid - b.rowid);
    const names = new Map<string, Message>();
    for (const msg of all.toReversed()) {
      const name = isSentMailbox(msg.mailbox) ? m.mail_me() : nameOf(msg);
      if (!names.has(name)) names.set(name, msg);
    }
    const newest = mails[0]!, subject = bare(all[0]!.subject) || all[0]!.subject || '';
    const open = all.some((msg) => unfolded.includes(messageKey(msg)));
    const talk: MailRow = {
      key: `talk ${id}`, kind: 'talk', msg: all.find((msg) => !msg.is_read && !msg.elsewhere) ?? newest, mails, all, open,
      who: [...names.keys()].join(', '),
      face: nameOf(all.findLast((msg) => !isSentMailbox(msg.mailbox)) ?? newest),
      subject, sent_at: newest.sent_at, flags: newest.flags,
      unread: mails.some((msg) => !msg.is_read), flagged: mails.some((msg) => msg.is_flagged),
      attachments: all.some((msg) => msg.has_attachments && !msg.is_encrypted),
    };
    // (a mail's own subject only where it is another one)
    return [talk, ...(open ? all.map((msg) => rowOf(msg, 'part', bare(msg.subject) === subject ? '' : msg.subject ?? '')) : [])];
  });
}

/** The conversation that has `msg` unfolded (a mail by itself: nothing changes). */
export function unfolding(rows: MailRow[], sel: Selection, msg: MessageRef): Selection {
  const talk = rows.find((row) => row.kind === 'talk' && !row.open && row.all.some((x) => isRef(msg, x)));
  return talk ? { ...sel, unfolded: [...sel.unfolded, ...talk.all.map(messageKey)] } : sel;
}

export function folding(sel: Selection, talk: MailRow): Selection {
  const keys = talk.all.map(messageKey);
  return { ...sel, unfolded: sel.unfolded.filter((key) => !keys.includes(key)) };
}

/** Whether the row shows `open`, the message in the reader: itself, or in a folded conversation. */
export function rowShows(row: MailRow, open: MessageRef | null): boolean {
  return !!open && !row.open && row.all.some((msg) => isRef(open, msg));
}

/** Whether all the row stands for is marked. */
export function rowMarked(row: MailRow, marked: string[]): boolean {
  return marked.length > 0 && row.mails.every((msg) => marked.includes(messageKey(msg)));
}

/** The row Tab leads to: the cursor's, else the one that has its mail (folded meanwhile), else the first. */
export function tabRow(rows: MailRow[], cursor: string | null): string | null {
  const row = cursor ? rows.find((r) => r.key === cursor) ?? rows.find((r) => r.all.some((msg) => messageKey(msg) === cursor)) : null;
  return (row ?? rows[0])?.key ?? null;
}

/** The message `step` mails from `key` (a mail's or a row's; the first or last without), or null at the end of the page. */
export function neighbor(rows: MailRow[], key: string | null, step: number): Message | null {
  const stops = rows.filter((row) => !row.open);
  // (on an unfolded conversation itself: its first mail comes next, the row above it before)
  const talk = key ? rows.findIndex((row) => row.open && row.key === key) : -1;
  if (talk >= 0) return (step > 0 ? rows[talk + 1] : rows.slice(0, talk).findLast((row) => !row.open))?.msg ?? null;
  const at = key ? stops.findIndex((row) => row.key === key || row.all.some((msg) => messageKey(msg) === key)) : -1;
  if (at < 0) return (step > 0 ? stops[0] : stops.at(-1))?.msg ?? null;
  return stops[at + step]?.msg ?? null;
}

// ── Marking and dragging ──────────────────────────────────────────────────────

const keysOf = (rows: MailRow[]) => rows.flatMap((row) => row.mails.map(messageKey));

/** The rows from the anchor to `key`; a mail from elsewhere is marked by itself only, never with others. */
function markRange(rows: MailRow[], marked: string[], anchor: string | null, key: string): string[] {
  const from = anchor ? rows.findIndex((row) => row.key === anchor) : -1;
  const to = rows.findIndex((row) => row.key === key);
  const range = from < 0 || to < 0 ? rows.filter((row) => row.key === key)
    : rows.slice(Math.min(from, to), Math.max(from, to) + 1).filter((row) => row.key === key || !row.msg.elsewhere);
  return [...new Set([...marked, ...keysOf(range)])];
}

/** The row's mails marked, or none of them when all were. */
function toggledRow(marked: string[], row: MailRow | undefined): string[] {
  if (!row) return marked;
  if (row.mails.length === 1) return toggled(marked, messageKey(row.mails[0]!));
  const keys = row.mails.map(messageKey), rest = marked.filter((key) => !keys.includes(key));
  return rowMarked(row, marked) ? rest : [...rest, ...keys];
}

type Modifiers = Pick<MouseEvent, 'ctrlKey' | 'metaKey' | 'shiftKey'>;

/**
 * The selection after a click on the row `key` (or Ctrl/Cmd+Space, Shift+Space on it): Ctrl (Cmd) marks or
 * unmarks it, Shift marks the rows from the anchor; a plain click unmarks all and puts the cursor there (the page
 * opens the message, see opensRow(); an unfolded conversation is folded). With no rows marked, the row of the message `open` in the reader (when it is in
 * the list) counts as the first one marked: Ctrl adds the row to it, Shift marks the rows from it.
 */
export function rowClick(e: Modifiers, sel: Selection, key: string, rows: MailRow[], open: MessageRef | null = null): Selection {
  const row = rows.find((r) => r.key === key);
  if (sel.selecting) return { ...sel, keys: toggledRow(sel.keys, row), anchor: key, cursor: key, error: '', move: false };
  if (!e.ctrlKey && !e.metaKey && !e.shiftKey) return { ...(row?.open ? folding(sel, row) : sel), keys: [], anchor: null, error: '', cursor: key };
  const first = sel.keys.length ? undefined : rows.find((r) => rowShows(r, open));
  const keys = first ? keysOf([first]) : sel.keys;
  const anchor = first?.key ?? sel.anchor;
  if (e.shiftKey && !e.ctrlKey && !e.metaKey) return { ...sel, keys: markRange(rows, keys, anchor, key), anchor, error: '', move: false };
  return { ...sel, keys: first?.key === key ? keys : toggledRow(keys, row), anchor: key, error: '', move: false };
}

/** Every row of the list (this page) marked. */
export function allMarked(sel: Selection, rows: MailRow[]): Selection {
  return { ...sel, keys: markRange(rows, [], rows[0]?.key ?? null, rows.findLast((row) => !row.msg.elsewhere)?.key ?? ''), error: '', move: false };
}

/** What a drag picks up from the row `key`: the marked messages when the row is among them, else the row's. */
export function dragOf(rows: MailRow[], marked: Message[], key: string): Drag {
  const row = rows.find((r) => r.key === key);
  if (!row) return { msgs: [] };
  return { msgs: rowMarked(row, marked.map(messageKey)) ? marked : row.mails };
}

// ── Pages ─────────────────────────────────────────────────────────────────────

/** The mails (or conversations) of `total` that page `page` has: the list counts them, a page's rows may be more. */
export function pageSpan(page: number | null | undefined, total: number | null | undefined, size = 50): { start: number; end: number; total: number } {
  const all = total ?? 0, end = Math.min((page ?? 1) * size, all);
  return { start: all ? Math.min(((page ?? 1) - 1) * size + 1, end) : 0, end, total: all };
}

/** Whether what came into a mailbox can change the list shown: it is the view's, or one's own answers, which its conversations (`grouped`) show. */
export function changesList(at: { account_id: string; mailbox: string }, view: MailView, grouped: boolean): boolean {
  return !view.folder_id && at.account_id === view.account_id
    && (at.mailbox === view.mailbox || (grouped && isSentMailbox(at.mailbox)));
}
