// Mail page helpers (mail/index.html, mail/view/index.html, src/components/mail-*.html): pure functions the templates
// call by name through src/sinter.helpers.ts. Types of the mail API and the page's state live here too.
import type { ComposePicture } from './mail-pictures.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import {
  canPreviewAttachment,
  folderKind,
  folderSortKey,
  linkifySegments,
  isPgpSignatureAttachment,
  isPgpTransportAttachment,
  bareMailbox,
} from './mailUtils.ts';
import type { Account, Attachment, Identity, Mailbox, Message, ThreadNode, VirtualFolder } from './MailTypes.ts';
import { formatAddress, isPlainAddress, lastEntryStart, parseEnvelopeAddresses } from './addresses.ts';
import type { Body, ParseOptions } from '@tiavision/sinter-mail';
import { formatMessageDateTime, mailboxTitle } from './mailUtils.ts';
import type { ReaderPart } from './mail-reader.ts';
import { textAsMarkdown } from './mail-text.ts';
import type { PendingKey } from './pgp-keys.ts';

export type { Account, Attachment, Identity, Mailbox, Message, ThreadNode, VirtualFolder };
export {
  canPreviewAttachment,
  folderKind,
  htmlAddsValue,
  isIcsAttachment,
  formatDate,
  humanSize,
  senderName,
  bareMailbox,
} from './mailUtils.ts';

// ── Types ─────────────────────────────────────────────────────────────────────

/** Where a message lives: what the message, thread and raw endpoints take. */
export interface MessageRef { account_id: string; mailbox: string; uid: number }

/** The list the page shows: one mailbox of an account, or a virtual folder. */
export interface MailView { account_id: string | null; mailbox: string | null; folder_id: string | null }

/** GET /api/email/unread-counts. */
export interface UnreadCounts { mailboxes: Record<string, Record<string, number>>; folders: Record<string, number> }

export interface MailboxesResponse { mailboxes: Mailbox[] }
export interface MessagesResponse { messages: Message[]; total?: number }

/** sync_started / sync_completed / emails_refetch / mailboxes_changed payloads. */
export interface MailboxEvent { account_id: string; mailbox: string }
export interface AccountEvent { account_id: string }
/** email_updated on /api/events/stream. */
export interface EmailUpdatedEvent { account_id: string; mailbox: string; uid: number; flags: string[] }
/** email_removed on /api/events/stream. */
export interface EmailRemovedEvent { account_id: string; mailbox: string; uid: number }

export interface SidebarMailbox { mailbox: Mailbox; key: string; unread: number }
export interface SidebarSection { account: Account; collapsed: boolean; unread: number; mailboxes: SidebarMailbox[] }

// ── Views and the sidebar ─────────────────────────────────────────────────────

/** No view chosen (currentView() shows the first inbox). */
export function noView(): MailView {
  return { account_id: null, mailbox: null, folder_id: null };
}

export function mailboxView(account_id: string, mailbox: string): MailView {
  return { account_id, mailbox, folder_id: null };
}

export function folderView(folder_id: string): MailView {
  return { account_id: null, mailbox: null, folder_id };
}

/** Which lists the server has answered on this page load (`!!$meta.x.loadedAt`; cached data does not count). */
export interface ViewLists { accounts: boolean; folders: boolean }

/**
 * The view to show: the remembered one while it still exists, else the first account's inbox
 * (or its first mailbox; `INBOX` before its mailboxes are known), as MailApp did on load. The remembered view is trusted until the lists
 * that could disprove it have arrived (its account's mailboxes, the folders), so its messages load
 * alongside them instead of after them.
 */
export function currentView(view: MailView, accounts: Account[], mailboxes: Mailbox[], folders: VirtualFolder[],
                            loaded: ViewLists = { accounts: true, folders: true }): MailView {
  if (view.folder_id) {
    if (!loaded.folders || folders.some((f) => f.folder_id === view.folder_id)) return view;
  } else if (view.account_id && view.mailbox) {
    const known = accounts.some((a) => a.account_id === view.account_id);
    if (!known && !loaded.accounts) return view;
    const own = known ? mailboxes.filter((mb) => mb.account_id === view.account_id) : [];
    // an account's mailboxes arrive in one response: none yet means not loaded yet
    if (known && (!own.length || own.some((mb) => mb.name === view.mailbox))) return view;
  }
  const first = accounts[0];
  if (!first) return noView();
  const own = mailboxes.filter((mb) => mb.account_id === first.account_id);
  // every IMAP account has an INBOX: assume it until the account's mailboxes have arrived
  if (!own.length) return mailboxView(first.account_id, 'INBOX');
  const inbox = own.find((mb) => mb.name.toUpperCase() === 'INBOX') ?? own[0]!;
  return mailboxView(first.account_id, inbox.name);
}

export function sameView(a: MailView, b: MailView): boolean {
  return a.account_id === b.account_id && a.mailbox === b.mailbox && a.folder_id === b.folder_id;
}

/** The localized name of a well-known folder, else the mailbox name. */
export function folderName(name: string): string {
  switch (folderKind(name)) {
    case 'inbox': return m.mail_folder_inbox();
    case 'sent': return m.mail_folder_sent();
    case 'drafts': return m.mail_folder_drafts();
    case 'trash': return m.mail_folder_trash();
    case 'junk': return m.mail_folder_junk();
    case 'archive': return m.mail_folder_archive();
    default: return mailboxTitle(name);
  }
}

export function viewTitle(view: MailView, folders: VirtualFolder[]): string {
  if (view.folder_id) return folders.find((f) => f.folder_id === view.folder_id)?.display_name || m.mail_aria_folders();
  if (view.mailbox) return folderName(view.mailbox);
  return m.nav_mail();
}

export function badgeCount(n: number): string {
  return n > 999 ? '999+' : String(n);
}

export function mailboxKey(account_id: string, mailbox: string): string {
  return `${account_id}|${mailbox}`;
}

/** Mailboxes in the sidebar's order: inbox, drafts, sent, junk, archive, trash, the rest (the subscribed ones). */
export function sidebarOrder(mailboxes: Mailbox[]): Mailbox[] {
  return mailboxes
    .filter((mb) => mb.subscribed)
    .toSorted((a, b) => {
      const [ap, an] = folderSortKey(a.name);
      const [bp, bn] = folderSortKey(b.name);
      return ap !== bp ? ap - bp : an.localeCompare(bn);
    });
}

/**
 * Subscribed mailboxes per account, sorted inbox first, with unread counts; collapsed accounts keep only unread ones.
 * The server counts only the mailboxes whose unread messages are shown (`Mailbox.show_unread`): the others have none.
 */
export function sidebarSections(accounts: Account[], mailboxes: Mailbox[], unread: UnreadCounts | null, collapsed: string[]): SidebarSection[] {
  return accounts.map((account) => {
    const items = sidebarOrder(mailboxes.filter((mb) => mb.account_id === account.account_id))
      .map((mailbox) => ({
        mailbox,
        key: mailboxKey(account.account_id, mailbox.name),
        unread: unread?.mailboxes?.[account.account_id]?.[mailbox.name] ?? 0,
      }));
    const isCollapsed = collapsed.includes(account.account_id);
    return {
      account,
      collapsed: isCollapsed,
      unread: items.reduce((sum, item) => sum + item.unread, 0),
      mailboxes: isCollapsed ? items.filter((item) => item.unread > 0) : items,
    };
  });
}

/** The page title with the unread count of every mailbox. */
export function mailTitle(unread: UnreadCounts | null): string {
  let total = 0;
  for (const boxes of Object.values(unread?.mailboxes ?? {})) for (const n of Object.values(boxes)) total += n;
  return total > 0 ? `(${badgeCount(total)}) Caley - Mail` : 'Caley - Mail';
}

export function toggled(list: string[], value: string): string[] {
  return list.includes(value) ? list.filter((v) => v !== value) : [...list, value];
}

// ── Message list ──────────────────────────────────────────────────────────────

export function refOf(msg: MessageRef): MessageRef {
  return { account_id: msg.account_id, mailbox: msg.mailbox, uid: msg.uid };
}

export function isRef(msg: MessageRef | null, ref: MessageRef | null): boolean {
  return !!msg && !!ref && msg.account_id === ref.account_id && msg.mailbox === ref.mailbox && msg.uid === ref.uid;
}

// ── The mail page's URL ────────────────────────────────────────────────────────
// The list shown, the message open, the page and the search live in the URL, so a reload, Back and Forward and a
// shared link show the same: `?account_id=&mailbox=` (a mailbox) or `?folder=` (a virtual folder), `uid` (the
// message open: in `account_id`'s `mailbox`, which in a virtual folder is the message's own), `page`, and the
// search `q`, `sender` (addresses, repeated: a list sinter reads and writes), `after`, `before`, `unread`. Pages read the parameters by name
// (`$url.uid`), never `$url` whole: a page that reads it whole cannot follow its own links in the page.

/** The message `?account_id=&mailbox=&uid=` names (a notification, the popout, the open message), or null. */
export function urlRef(account_id: string | undefined, mailbox: string | undefined, uid: string | undefined): MessageRef | null {
  const n = Number(uid);
  return account_id && mailbox && Number.isInteger(n) && n > 0 ? { account_id, mailbox, uid: n } : null;
}

/** The view the URL names (`folder`, else `account_id` + `mailbox`), or null. */
export function urlView(folder: string | undefined, account_id: string | undefined, mailbox: string | undefined): MailView | null {
  if (folder) return folderView(folder);
  return account_id && mailbox ? mailboxView(account_id, mailbox) : null;
}

/** The view shown: the URL's, else the one remembered from the last visit (`last`). */
export function shownView(url: MailView | null, last: MailView): MailView {
  return url ?? last;
}

/** This page's URL showing `view`: its own parameters only, so no message, page or search. */
export function viewHref(view: MailView): string {
  const p = new URLSearchParams();
  if (view.folder_id) p.set('folder', view.folder_id);
  else if (view.account_id && view.mailbox) {
    p.set('account_id', view.account_id);
    p.set('mailbox', view.mailbox);
  }
  return '?' + p.toString();
}

/** Whether the URL must change to show `view` (a real view the URL does not name: none, or another one). */
export function urlLags(view: MailView, url: MailView | null): boolean {
  return !!(view.folder_id || (view.account_id && view.mailbox)) && !(url && sameView(view, url));
}

/** The sender filter box (what is typed, and what the suggestions are asked for); the rest of the search is in the URL. */
export interface SearchBox { addrInput: string; addrQ: string }

export function noSearchBox(): SearchBox {
  return { addrInput: '', addrQ: '' };
}

/** The search: the URL's query and filters (as sinter reads them), with the sender box. */
export function mailSearch(box: SearchBox, q: string | undefined, sender: readonly string[], after: string | undefined,
                          before: string | undefined, unread: boolean): MailSearch {
  return { input: q ?? '', q: q ?? '', filter: { addrs: [...sender], from: after ?? '', to: before ?? '', unread }, ...box };
}

export interface SearchFilter { addrs: string[]; from: string; to: string; unread: boolean }

export function filterActive(f: SearchFilter): boolean {
  return f.addrs.length > 0 || f.from !== '' || f.to !== '' || f.unread;
}

/** Marks the messages between the anchor and `key` (in list order), or just `key` without an anchor in the list. */
export function markRange(list: Message[], marked: string[], anchor: string | null, key: string): string[] {
  const keys = list.map(messageKey);
  const from = anchor ? keys.indexOf(anchor) : -1;
  const to = keys.indexOf(key);
  if (from < 0 || to < 0) return marked.includes(key) ? marked : [...marked, key];
  const range = keys.slice(Math.min(from, to), Math.max(from, to) + 1);
  return [...marked, ...range.filter((k) => !marked.includes(k))];
}

/** The message `step` rows from `key` (or the first/last one without a key), or null at the end of the page. */
export function neighbor(list: Message[], key: string | null, step: number): Message | null {
  const index = key ? list.findIndex((msg) => messageKey(msg) === key) : -1;
  if (index < 0) return (step > 0 ? list[0] : list.at(-1)) ?? null;
  return list[index + step] ?? null;
}

// ── Page state ────────────────────────────────────────────────────────────────

/** The message in the reader, and whether its overlay is shown (below 1024px). */
export interface Reader { ref: MessageRef | null; shown: boolean }

/** The reader on `msg` (its overlay shown), or empty for null. */
export function readerOn(msg: MessageRef | null): Reader {
  return { ref: msg && refOf(msg), shown: !!msg };
}

export function noReader(): Reader {
  return { ref: null, shown: false };
}

/** Whether `ref` is a message of the view's mailbox. */
export function inMailbox(ref: MessageRef | null, view: Pick<MailView, 'account_id' | 'mailbox'>): boolean {
  return !!ref && ref.account_id === view.account_id && ref.mailbox === view.mailbox;
}

/**
 * The list's selection: `cursor` the key of the row with the focus ring; `keys` the rows marked for a bulk action
 * (`anchor` the last one marked with Ctrl or a plain click); the bulk menu's `error`, `move` (its folder list is
 * open) and `busy` (an action runs).
 */
/**
 * The list's selection. `selecting`: selection mode (narrow screens' Select button), where a tap marks a row instead
 * of opening it and the actions are a bar under the list; `more`: in it, the whole bulk menu is shown (the overlay).
 */
export interface Selection {
  cursor: string | null; keys: string[]; anchor: string | null; error: string; move: boolean; busy: boolean;
  selecting: boolean; more: boolean;
}

export function noSelection(): Selection {
  return { cursor: null, keys: [], anchor: null, error: '', move: false, busy: false, selecting: false, more: false };
}

/** No rows marked any more (the list changed under them), and no selection mode. */
export function unmarked(sel: Selection): Selection {
  return { ...sel, keys: [], selecting: false, more: false };
}

/** The marks, the bulk menu and selection mode cleared (Escape, "Clear selection"); with `cursor`, the focus ring moves too. */
export function cleared(sel: Selection, cursor: string | null = sel.cursor): Selection {
  return { ...sel, cursor, keys: [], anchor: null, error: '', move: false, selecting: false, more: false };
}

/** Selection mode on (the Select button), nothing marked yet. */
export function selecting(sel: Selection): Selection {
  return { ...cleared(sel), selecting: true };
}

/** Every row of the list (this page) marked. */
export function allMarked(sel: Selection, list: Message[]): Selection {
  return { ...sel, keys: list.map(messageKey), error: '', move: false };
}

/** Back from the bulk menu: in selection mode to the list with the marks kept, else the marks cleared. */
export function bulkBack(sel: Selection): Selection {
  return sel.selecting ? { ...sel, more: false, move: false } : cleared(sel);
}

/** The cursor on `key` with no rows marked: the message there is open in the reader. */
export function openedAt(sel: Selection, key: string): Selection {
  return { ...sel, cursor: key, keys: [] };
}

type Modifiers = Pick<MouseEvent, 'ctrlKey' | 'metaKey' | 'shiftKey'>;

/**
 * The selection after a click on the row `key` (or Ctrl/Cmd+Space, Shift+Space on it): Ctrl (Cmd) marks or
 * unmarks it, Shift marks the rows from the anchor; a plain click unmarks all and puts the cursor there (the page
 * opens the message, see opensRow()). With no rows marked, the message `open` in the reader (when it is in the
 * list) counts as the first one marked: Ctrl adds the row to it, Shift marks the rows from it.
 */
export function rowClick(e: Modifiers, sel: Selection, key: string, list: Message[], open: MessageRef | null = null): Selection {
  if (sel.selecting) return { ...sel, keys: toggled(sel.keys, key), anchor: key, cursor: key, error: '', move: false };
  if (!e.ctrlKey && !e.metaKey && !e.shiftKey) return { ...sel, keys: [], anchor: null, error: '', cursor: key };
  const opened = !sel.keys.length && open && list.some((msg) => isRef(msg, open)) ? messageKey(open) : null;
  const keys = opened ? [opened] : sel.keys;
  const anchor = opened ?? sel.anchor;
  if (e.shiftKey && !e.ctrlKey && !e.metaKey) return { ...sel, keys: markRange(list, keys, anchor, key), anchor, error: '', move: false };
  return { ...sel, keys: opened === key ? keys : toggled(keys, key), anchor: key, error: '', move: false };
}

/** Whether a click on a row opens its message (one without Ctrl, Cmd or Shift, outside selection mode). */
export function opensRow(e: MouseEvent, sel: Selection): boolean {
  return !sel.selecting && !e.ctrlKey && !e.metaKey && !e.shiftKey;
}

/** After a bulk action: the messages it failed for stay marked, with the error; none failed, selection mode ends. */
export function afterBulk(sel: Selection, failed: MessageRef[]): Selection {
  const keys = failed.map(messageKey);
  const left = keys.length > 0;
  return { ...sel, busy: false, keys, anchor: keys[0] ?? null, error: left ? m.mail_bulkActionError() : '', move: false,
           selecting: sel.selecting && left, more: sel.more && left };
}

/** The search box and filters: `input` while typing, `q` the search (debounced), `addrInput`/`addrQ` the sender box. */
export interface MailSearch { input: string; q: string; filter: SearchFilter; addrInput: string; addrQ: string }

export function noSearch(): MailSearch {
  return { input: '', q: '', filter: { addrs: [], from: '', to: '', unread: false }, addrInput: '', addrQ: '' };
}

/** Whether the list shows search results (a query or a filter) instead of the view's messages. */
export function searchActive(s: MailSearch): boolean {
  return s.q.trim() !== '' || filterActive(s.filter);
}

/** The sender typed into the filter box when it is a new one to filter by, else ''. */
export function addableSender(s: MailSearch): string {
  const addr = s.addrInput.trim();
  return addr && !s.filter.addrs.includes(addr) ? addr : '';
}

/** The search with the typed sender added to the filter (when new), and the sender box emptied. */
export function senderAdded(s: MailSearch): MailSearch {
  const addr = addableSender(s);
  return { ...s, filter: { ...s.filter, addrs: addr ? [...s.filter.addrs, addr] : s.filter.addrs }, addrInput: '', addrQ: '' };
}

/** The status line of an empty list. */
export function listStatus(searching: boolean, q: string, accounts: number, view: MailView): string {
  if (searching) return q.trim() ? m.mail_noResults({ q }) : m.mail_noResultsFiltered();
  if (!accounts) return m.mail_noAccounts();
  return !view.account_id && !view.folder_id ? m.mail_selectMailbox() : m.mail_noMessages();
}

/** The messages dragged to a mailbox of the sidebar (<alloy-drop>): the row picked up, or every marked row with it. */
export interface Drag { msgs: Message[] }

export function noDrag(): Drag {
  return { msgs: [] };
}

/** What a drag picks up from the row `key`: the marked messages when the row is one of them, else that one. */
export function dragOf(list: Message[], marked: Message[], key: string): Drag {
  if (marked.some((msg) => messageKey(msg) === key)) return { msgs: marked };
  const msg = list.find((x) => messageKey(x) === key);
  return { msgs: msg ? [msg] : [] };
}

/** Whether the dragged messages can be dropped on `mb`: a mailbox of their account that none of them is in. */
export function canDrop(msgs: Message[], mb: Mailbox): boolean {
  return msgs.length > 0 && msgs.every((msg) => msg.account_id === mb.account_id && msg.mailbox !== mb.name);
}

/** The mailbox name of a sidebar key (`mailboxKey()`: the account's id, `|`, the name). */
export function mailboxOfKey(key: string): string {
  return key.slice(key.indexOf('|') + 1);
}

/** The flags of `msg` once read (for the lists, as the server marks it read when it opens). */
export function markedRead(msg: { flags: string[] }): Partial<Message> {
  return withFlag(msg, '\\Seen', true);
}

/** Whether `msg` can be archived: everywhere but in an archive. The server knows where to, and makes the folder for an
 * account that has none. */
export function canArchive(msg: MessageRef | null): boolean {
  return !!msg && folderKind(msg.mailbox) !== 'archive';
}

/** The junk mailbox a report moves `msg` to: its account's subscribed one; null in it or without one. */
export function junkMailbox(msg: MessageRef | null, mailboxes: Mailbox[]): string | null {
  if (!msg || folderKind(msg.mailbox) === 'junk') return null;
  return mailboxes.find((mb) => mb.account_id === msg.account_id && mb.subscribed && folderKind(mb.name) === 'junk')?.name ?? null;
}

/** Whether `msg` is in a junk mailbox: the reader offers "Not spam" there. */
export function inJunk(msg: MessageRef | null): boolean {
  return !!msg && folderKind(msg.mailbox) === 'junk';
}

/** Whether `msg` is a draft (in a drafts mailbox, or flagged `\Draft`): the reader offers to edit it. */
export function isDraft(msg: Message | null): boolean {
  return !!msg && (folderKind(msg.mailbox) === 'drafts' || msg.flags.includes('\\Draft'));
}

/** The body of POST /email/messages/spam: the messages reported as spam, or as not spam. */
export function spamBody(messages: MessageRef[], spam: boolean) {
  return { messages: messages.map(refOfMessage), spam };
}

/** Subscribed mailboxes of the account other than `exclude`, for "Move to folder". */
export function moveTargets(mailboxes: Mailbox[], account_id: string | null, exclude: string[]): Mailbox[] {
  return account_id ? mailboxes.filter((mb) => mb.account_id === account_id && mb.subscribed && !exclude.includes(mb.name)) : [];
}

/** `canSpam`: every marked message can be reported as spam (its account has a junk mailbox, it is not in it);
 * `canNotSpam`: every one is in a junk mailbox. */
export interface Bulk { messages: Message[]; account_id: string | null; targets: Mailbox[]; canArchive: boolean; inTrash: boolean; canSpam: boolean; canNotSpam: boolean }

/** What the bulk menu offers for the marked messages of the list. */
export function bulkOf(list: Message[], marked: string[], mailboxes: Mailbox[]): Bulk {
  const messages = list.filter((msg) => marked.includes(messageKey(msg)));
  const account_id = messages.length > 0 && messages.every((msg) => msg.account_id === messages[0].account_id)
    ? messages[0].account_id : null;
  return {
    messages,
    account_id,
    targets: moveTargets(mailboxes, account_id, [...new Set(messages.map((msg) => msg.mailbox))]),
    canArchive: messages.length > 0 && messages.every(canArchive),
    inTrash: messages.some((msg) => folderKind(msg.mailbox) === 'trash'),
    canSpam: messages.length > 0 && messages.every((msg) => junkMailbox(msg, mailboxes) !== null),
    canNotSpam: messages.length > 0 && messages.every((msg) => inJunk(msg)),
  };
}

/** How a mail was answered: by a reply, passed on, or both (flags this and other programs set). */
export function answeredAs(msg: { flags: string[] }): { replied: boolean; forwarded: boolean } {
  const has = (flag: string) => msg.flags.some((f) => f.toLowerCase() === flag);
  return { replied: has('\\answered'), forwarded: has('$forwarded') };
}

export function withFlag(msg: { flags: string[] }, flag: string, set: boolean): Partial<Message> {
  const flags = set ? [...new Set([...msg.flags, flag])] : msg.flags.filter((f) => f !== flag);
  return { flags, is_read: flags.includes('\\Seen'), is_flagged: flags.includes('\\Flagged') };
}

export function flagBody(msg: MessageRef, flag: string, set: boolean) {
  return { account_id: msg.account_id, mailbox: msg.mailbox, uid: msg.uid, flags: [flag], set };
}

/** `dest_mailbox` null: to the account's archive. */
export function moveBody(msg: MessageRef, dest_mailbox: string | null) {
  return { account_id: msg.account_id, mailbox: msg.mailbox, uid: msg.uid, dest_mailbox };
}

const refOfMessage = (msg: MessageRef): MessageRef => ({ account_id: msg.account_id, mailbox: msg.mailbox, uid: msg.uid });

/** The body of PATCH /email/messages/flags (the bulk menu). */
export function bulkFlagsBody(messages: MessageRef[], flag: string, set: boolean) {
  return { messages: messages.map(refOfMessage), flags: [flag], set };
}

/** The body of POST /email/messages/move: each message to `dest`, or with `dest` null to its account's archive. */
export function bulkMoveBody(messages: MessageRef[], dest: string | null) {
  return { messages: messages.map((msg) => moveBody(msg, dest)) };
}

/** The body of POST /email/messages/delete. */
export function bulkBody(messages: MessageRef[]) {
  return { messages: messages.map(refOfMessage) };
}

export function inTrash(msg: MessageRef | null): boolean {
  return !!msg && folderKind(msg.mailbox) === 'trash';
}

export function emptyTrashDays(choice: string, custom: number | null): number {
  return choice === 'custom' ? Number(custom) : Number(choice);
}

export function validTrashDays(days: number): boolean {
  return Number.isInteger(days) && days > 0 && days <= 3650;
}

// ── Keyboard ──────────────────────────────────────────────────────────────────
// Shortcuts with a visible control are `data-shortcut` on it (src/islands/common.ts): r, a, f, e, #, Shift+I/U in
// the reader, Escape on the bulk menu's "Clear selection". The keys below have no control of their own.

/**
 * The target of a keydown that is for the page (no field, no open dialog, no modifier but Shift), else null.
 * Handlers ask again after their own preventDefault(), so a key they took still counts.
 */
function pageKeyTarget(e: KeyboardEvent): Element | null {
  const target = e.target instanceof Element ? e.target : null;
  if (!target || e.altKey || e.ctrlKey || e.metaKey) return null;
  if (target.closest('input, textarea, select, [contenteditable=""], [contenteditable="true"], dialog[open]')) return null;
  return target.ownerDocument.querySelector('dialog[open]') ? null : target;
}

/**
 * Whether a page-wide key filter may take this press: not from a dialog, not while one is open (the dialogs sit
 * inside the page; key filters already leave fields alone).
 */
export function pageKey(e: KeyboardEvent): boolean {
  return !!pageKeyTarget(e);
}

/**
 * The key the reader takes from this press (Escape closes, the others scroll), null when it is not one or belongs to
 * a field or an open dialog: the reader's own dialogs are inside it, and close on Escape and scroll themselves.
 */
export function readerKey(e: KeyboardEvent): string | null {
  return ['Escape', 'PageUp', 'PageDown', 'Home', 'End'].includes(e.key) && pageKey(e) ? e.key : null;
}

/** Whether a key in the compose dialog sends the mail: Ctrl+Enter, or Cmd+Enter. */
export function sendsNow(e: KeyboardEvent): boolean {
  return e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && !e.isComposing;
}

/** How Ctrl+Enter is written on this computer. */
export function sendKeys(): string {
  return /mac/i.test(navigator.platform) ? '⌘⏎' : `${m.wiki_rtCtrl()}+Enter`;
}

/**
 * The mail page's `list-step` event (j/k: the next or previous message), for the layout's key filters to dispatch
 * at `.mail-page`: they are on `<body>`, so they see every key, and its handler is in the page's scope.
 */
export function listStep(by: number): CustomEvent<number> {
  return new CustomEvent('list-step', { detail: by, bubbles: true });
}

/** The reader's part that PageUp/PageDown/Home/End scroll: `.message-detail`, else its `.detail-body`, whichever can. */
export function readerScroller(detail: Element): HTMLElement | null {
  return [detail, detail.querySelector('.detail-body')]
    .find((el): el is HTMLElement => el instanceof HTMLElement && el.scrollHeight > el.clientHeight) ?? null;
}

/** Where PageUp/PageDown/Home/End scroll `el` to (its new scrollTop): a page is 90% of its height. */
export function scrollTopFor(key: string, el: HTMLElement | null): number {
  if (!el) return 0;
  if (key === 'Home') return 0;
  if (key === 'End') return el.scrollHeight;
  return el.scrollTop + el.clientHeight * 0.9 * (key === 'PageDown' ? 1 : -1);
}

/** The list row after (1) or before (-1) `row`, or null at the end of the page. */
export function siblingRow(row: Element, step: number): HTMLElement | null {
  const el = step > 0 ? row.nextElementSibling : row.previousElementSibling;
  return el instanceof HTMLElement && el.matches('.message-row') ? el : null;
}

// ── Reader ────────────────────────────────────────────────────────────────────

/** The decrypted/parsed body (mail.body()) when it is the one of `msg`, else null (still loading another one). */
/**
 * The message the reader shows, as a list of one (or none): the open one once its body is in (the live `message`
 * resource, where flags change); until then the one whose body was read last, so a click does not empty the reader
 * twice (the message, then its body); the open message without a body when there is none (its body not loaded or
 * dropped: a wiped encrypted one).
 */
export function shownMessages(message: Message | null, body: { message: Message } | null, open: MessageRef | null): Message[] {
  if (!open) return [];
  const live = message && isRef(message, open) ? message : null;
  if (body && isRef(body.message, open)) return [live ?? body.message];
  if (body) return [body.message];
  return live ? [live] : [];
}

export function bodyOf<B extends { key: string }>(body: B | null | undefined, msg: Message): B | null {
  return body && body.key === messageKey(msg) ? body : null;
}

/** The names servers and clients give the sent mailbox (lowercase), in the languages Caley's users are likely to meet. */
const SENT_NAMES = new Set([
  'sent', 'sent items', 'sent mail', 'sent messages', 'sent-mail', 'sentmail', 'sent-items',
  'gesendet', 'gesendete elemente', 'gesendete objekte', 'gesendete nachrichten',
  'envoyés', 'envoyes', 'éléments envoyés', 'messages envoyés',
  'enviados', 'elementos enviados', 'mensajes enviados', 'itens enviados',
  'posta inviata', 'inviata', 'inviati', 'verzonden', 'verzonden items', 'verzonden berichten',
  'skickat', 'skickade objekt', 'sendt', 'sendte elementer', 'sendt post', 'lähetetyt', 'wysłane', 'odeslané',
  'отправленные',
]);

/**
 * Is this the sent mailbox (the reader then shows the recipients, not the sender). The mailbox list carries no role,
 * so its name's last segment (split at `/` and `.`: `INBOX/Sent`, `INBOX.Sent`, `[Gmail]/Sent Mail`) is compared
 * whole with the usual names: "Presents" or "Consent" is not a sent mailbox.
 */
export function isSentMailbox(mailbox: string | null): boolean {
  if (!mailbox) return false;
  const leaf = mailbox.split(/[/.]/).pop() ?? '';
  return SENT_NAMES.has(mailboxTitle(leaf).normalize('NFC').trim().toLowerCase());
}

export function messageDateTime(ts: number | null): string {
  return formatMessageDateTime(ts);
}

/** Attachments the server lists that the reader shows (signatures and, when encrypted, PGP transport parts are hidden). */
export function shownAttachments(msg: Message | null, encrypted: boolean): (Attachment & { url?: string })[] {
  return msg?.attachments.filter((att) => !isPgpSignatureAttachment(att) && (!encrypted || !isPgpTransportAttachment(att))) ?? [];
}

export function attachmentUrl(msg: MessageRef, filename: string): string {
  return `/api/email/attachment?account_id=${encodeURIComponent(msg.account_id)}&mailbox=${encodeURIComponent(msg.mailbox)}&uid=${msg.uid}&filename=${encodeURIComponent(filename)}`;
}

/** The message's whole source, attachments included (`/api/email/message/raw`), to save as a file. */
export function rawMessageUrl(msg: MessageRef): string {
  return `/api/email/message/raw?account_id=${encodeURIComponent(msg.account_id)}&mailbox=${encodeURIComponent(msg.mailbox)}&uid=${msg.uid}`;
}

/** The file name a saved message gets: its subject (as the server lists it, an encrypted one's outer subject), without
 * what file systems refuse, at most 100 characters. */
export function emlFilename(subject: string | null): string {
  const name = [...(subject ?? '').replace(/[\p{Cc}\\/:*?"<>|]+/gu, ' ').replace(/\s+/g, ' ').trim()].slice(0, 100).join('').replace(/^[. ]+|[. ]+$/g, '');
  return `${name || 'message'}.eml`;
}

/** The keys that save the open message, as the menu shows them. */
export function saveKeys(): string {
  return /mac/i.test(navigator.platform) ? '⌘S' : m.mail_saveKeys();
}

export function attachmentCount(n: number): string {
  return n === 1 ? m.mail_attachment1() : m.mail_attachmentsN({ n });
}

export function pgpBadgeLabel(badge: string): string {
  switch (badge) {
    case 'encrypted': return m.pgp_badgeEncrypted();
    case 'signed': return m.pgp_badgeSigned();
    case 'verified': return m.pgp_badgeVerified();
    case 'unverified': return m.pgp_badgeUnverified();
    case 'missing_key': return m.pgp_badgeMissingKey();
    case 'unsupported_alg': return m.pgp_badgeUnsupportedAlg();
    case 'verification_failed': return m.pgp_badgeVerificationFailed();
    case 'decrypt_failed': return m.pgp_badgeDecryptFailed();
    case 'signed_part': return m.pgp_badgeSignedPart();
    case 'signature_expired': return m.pgp_badgeSignatureExpired();
    case 'signature_revoked': return m.pgp_badgeSignatureRevoked();
    case 'from_differs': return m.pgp_badgeFromDiffers();
    case 'from_unknown': return m.pgp_badgeFromUnknown();
    default: return badge;
  }
}

export function isIconBadge(badge: string): boolean {
  return badge === 'encrypted' || badge === 'signed' || badge === 'verified';
}

export interface ImageOrigins { origins: string[] }

/** The remote image origins of a body (ReaderBody.origins), split by the user's allow and ignore lists. */
export function bodyOrigins(all: string[], allowed: string[], ignored: string[]) {
  return {
    all,
    blocked: all.filter((o) => !allowed.includes(o) && !ignored.includes(o)),
    allowed: all.filter((o) => allowed.includes(o)),
    ignored: all.filter((o) => ignored.includes(o)),
  };
}

/**
 * How email.parse reads a body (sinter-mail's ParseOptions): its @media rules for the reader's width, `media` (a phone's
 * below 640px, as sinter-mail's <mail-width> reports it, else a wide screen's); remote images through the image proxy, which
 * fetches only the origins the user allowed (a transparent pixel otherwise; `version` changes the URLs after an origin
 * is allowed, so the browser does not keep the pixel), inline ones (`cid:`) from the message's parts, or from `cids`
 * (a decrypted message's parts, as data: URLs).
 */
export function bodyImages(
  msg: MessageRef, cids: Record<string, string> | null, version: number, media: 'wide' | 'narrow' = 'wide',
  encrypted = false, consent = false,
): ParseOptions {
  const ref = `account_id=${encodeURIComponent(msg.account_id)}&mailbox=${encodeURIComponent(msg.mailbox)}&uid=${msg.uid}`;
  return {
    media,
    // a decrypted body: no remote image until the reader consents for this message (origins are still listed)
    encrypted,
    consent: encrypted && consent,
    images: 'proxy',
    proxy: `/api/email/proxy-image?v=${version}&url={url}`,
    cid: cids ?? `/api/email/proxy-image?${ref}&cid={cid}`,
  };
}

/**
 * The parse options of each of the reader's blocks (null: not HTML, or `media` not known yet): a decrypted part's
 * remote images blocked until `consent`, the sender's legacy header copy left out, its inline images (`cids`, by part
 * id: a decrypted part's as data: URLs; a part without an entry, or no `cids`: the server serves them by content id). The markup parses
 * with email.parse: this module never imports the parser, since every page imports the helpers.
 */
export function partOptions(
  parts: ReaderPart[] | null | undefined, msg: MessageRef, cids: Record<string, Record<string, string>> | null,
  version: number, media: 'wide' | 'narrow' | null, consent: boolean,
): { part: ReaderPart; options: ParseOptions | null }[] {
  return (parts ?? []).map((part) => ({
    part,
    options: part.kind === 'html' && media
      ? { ...bodyImages(msg, cids?.[part.id] ?? null, version, media, part.encrypted, consent), legacyDisplay: part.legacyDisplay }
      : null,
  }));
}

/** One block of the reader's body and, for an HTML part, its tree (sinter-mail's parse). */
export interface PartView { part: ReaderPart; tree: Body | null }

/** The remote image origins of the reader's HTML blocks; `encrypted`: only the decrypted ones'. */
export function viewOrigins(views: PartView[], encrypted = false): string[] {
  return [...new Set(views.filter((v) => !encrypted || v.part.encrypted).flatMap((v) => v.tree?.images.origins ?? []))];
}

/** The message a reply or forward starts from: the protected subject and reply addresses where the body has them. */
export function replyOf(msg: Message, b: { subject: string; reply: string[] | null } | null): Message {
  if (!b) return msg;
  return { ...msg, subject: b.subject || msg.subject, ...(b.reply ? { reply_to: b.reply } : {}) };
}

export function matching(origins: string[], q: string): string[] {
  return q ? origins.filter((o) => o.includes(q)) : origins;
}

// ── Compose ───────────────────────────────────────────────────────────────────

export type ComposeMode = 'new' | 'reply' | 'replyAll' | 'forward';

/**
 * The compose dialog's state: `body` what the user writes, as Markdown (sent formatted, src/lib/mail-format.ts), `files` the
 * attachments, `original*` the mail a reply or forward carries below that: its text and, when it has one, its HTML as it is.
 */
export interface ComposeDraft {
  mode: ComposeMode;
  identity_id: string;
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
  /** what goes below the text, above the original: null the identity's (signatureOf), also when that changes; '' none */
  signature: string | null;
  ccOpen: boolean;
  in_reply_to: string | null;
  references: string | null;
  originalHtml: string | null;
  originalText: string | null;
  originalRef: MessageRef | null;
  files: File[];
  /** the pictures the text shows by their content ids, and those taken out of it again (picturesIn) */
  pictures: ComposePicture[];
  /** encrypt the message: on from the start for a reply or forward of decrypted content; never dropped silently, only
   * by the user turning it off (mail.send refuses an encrypted draft it cannot encrypt for every recipient) */
  encrypt: boolean;
  /** the draft replies to or forwards a message with decrypted content: sending it unencrypted shows a warning */
  decrypted: boolean;
  sign: boolean;
  signOptOut: boolean;
  /** the Message-ID (bare) of the draft this is: set once it was saved, or when a saved draft is edited; saving it
   * again replaces that draft, sending it deletes it */
  message_id: string | null;
  /** the Message-ID of the mail it passes on: the server marks that one when this is sent */
  forwards: string | null;
  /** said when it opens: what of the mail it comes from could not be loaded */
  notice?: string;
}

function quoteHeaderLines(msg: Message, includeSubject: boolean): string[] {
  const lines: string[] = [];
  const date = messageDateTime(msg.sent_at);
  if (date) lines.push(`Date: ${date}`);
  if (msg.from) lines.push(`From: ${msg.from}`);
  if (msg.to.length > 0) lines.push(`To: ${msg.to.join(', ')}`);
  if (msg.cc.length > 0) lines.push(`Cc: ${msg.cc.join(', ')}`);
  if (includeSubject) lines.push(`Subject: ${msg.subject || m.mail_noSubject()}`);
  return lines;
}

const cleanQuoted = (text: string) => text.replace(/\r\n?/g, '\n').trim();

function replyQuote(msg: Message, text: string): string {
  const quoted = [...quoteHeaderLines(msg, false), '', cleanQuoted(text)]
    .join('\n').split('\n').map((line) => (line ? `> ${line}` : '>')).join('\n');
  return `\n\n${quoted}`;
}

const escaped = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

/** The mail a reply answers, `html` its body as mail.original gave it, under whom it is from and when. */
function replyHtml(msg: Message, html: string): string {
  const lines = quoteHeaderLines(msg, false).map((l) => `<div>${escaped(l)}</div>`).join('');
  return `<blockquote type="cite" style="margin:0;padding:0 0 0 0.8em;border-left:2px solid #999">${lines}<br>${html}</blockquote>`;
}

function forwardQuote(msg: Message, text: string): string {
  return ['', '', '--- Forwarded message ---', ...quoteHeaderLines(msg, true), '', cleanQuoted(text)]
    .join('\n').replace(/\n+$/, '');
}

function forwardHtml(msg: Message, html: string | null): string | null {
  if (!html) return null;
  const bodyMatch = html.match(/<body[^>]*>([\s\S]*?)<\/body>/i);
  const content = bodyMatch ? bodyMatch[1] : html
    .replace(/^[\s\S]*?<html[^>]*>/i, '').replace(/<\/html>\s*$/i, '').replace(/^[\s\S]*?<\/head>/i, '').trim();
  const lines: string[] = [];
  if (msg.from) lines.push(`From: ${escaped(msg.from)}`);
  const date = messageDateTime(msg.sent_at);
  if (date) lines.push(`Date: ${escaped(date)}`);
  if (msg.to.length > 0) lines.push(`To: ${escaped(msg.to.join(', '))}`);
  if (msg.cc.length > 0) lines.push(`Cc: ${escaped(msg.cc.join(', '))}`);
  lines.push(`Subject: ${escaped(msg.subject || '')}`);
  return `<br><div style="border-left:2px solid #ccc;padding-left:8px;margin:8px 0"><div>---------- Forwarded message ---------</div>${lines.map((l) => `<div>${l}</div>`).join('')}<br>${content}</div>`;
}

const replyRecipients = (msg: Message) => (msg.reply_to?.length ? msg.reply_to : msg.from ? [msg.from] : []);

/** the user's own addresses */
const ownAddresses = (identities: Identity[]) => new Set(identities.map((i) => i.email.trim().toLowerCase()).filter(Boolean));

/** Whether the user wrote it, to somebody else: an answer is then another mail to them, not one to oneself. */
function isOwnMail(msg: Message, mine: Set<string>): boolean {
  const from = replyRecipients(msg);
  return from.length > 0 && from.every((a) => mine.has(bareMailbox(a))) && (msg.to ?? []).some((a) => !mine.has(bareMailbox(a)));
}

/** The identity an answer is from: the one that wrote the mail (`own`) or that it was sent to (To before Cc), else the account's default. */
function replyIdentity(msg: Message, identities: Identity[], own = false): string {
  const there = identities.filter((i) => i.account_id === msg.account_id);
  const at = [...(own ? [msg.from ?? ''] : []), ...(msg.to ?? []), ...(msg.cc ?? [])].map(bareMailbox);
  const matched = at.flatMap((a) => there.find((i) => i.email.trim().toLowerCase() === a) ?? [])[0];
  return (matched ?? there.find((i) => i.is_default) ?? there[0] ?? identities[0])?.identity_id ?? '';
}

// (also as other programs write them, Outlook in German among them: no "Re: AW: Re: …")
const ANSWERED = /^\s*(re|aw|antw|sv)\s*(\[\d+\]|\(\d+\))?\s*:/i;
const FORWARDED = /^\s*(fwd?|wg)\s*:/i;

/** What an answer names: the mails the conversation had so far, as far as this one names them, and this one (RFC 5322 3.6.4). Of a very long one the first and the last. */
function referencesOf(msg: Message): string | null {
  if (!msg.message_id) return null;
  const before = (msg.references ?? '').split(/\s+/).filter((id) => id && id.replace(/[<>]/g, '') !== msg.message_id);
  return [...(before.length > 20 ? [before[0], ...before.slice(-19)] : before), msg.message_id].join(' ');
}

/**
 * A new compose draft (MailComposeDialog.open): `msg` is the message replied to or forwarded, `text`/`html` its
 * shown body; `files` the attachments to start with.
 */
/** A message to write that comes from elsewhere: another page's share ("send by email") or a `mailto:` link. */
export interface PendingCompose {
  subject: string;
  files: File[];
  to?: string;
  cc?: string;
  bcc?: string;
  body?: string;
}

/** The draft another page shared ("send by email": its subject and attachments) or a `mailto:` link asked for, from the default identity. */
export function sharedDraft(shared: PendingCompose, identities: Identity[]): ComposeDraft {
  const draft = composeDraft('new', null, identities, '', null, shared.files, shared.subject);
  draft.to = shared.to ?? '';
  draft.cc = shared.cc ?? '';
  draft.bcc = shared.bcc ?? '';
  draft.body = textAsMarkdown(shared.body ?? '');
  draft.ccOpen = !!(draft.cc || draft.bcc);
  return draft;
}

/** Each of `list` once, by address, without those in `taken`. */
function others(list: string[], taken: Set<string>): string[] {
  const seen = new Set(taken);
  return list.filter((a) => { const bare = bareMailbox(a); const keep = !seen.has(bare); seen.add(bare); return keep; });
}

export function composeDraft(mode: ComposeMode, msg: Message | null, identities: Identity[], text = '', html: string | null = null, files: File[] = [], subject = ''): ComposeDraft {
  const draft: ComposeDraft = {
    mode: 'new', identity_id: (identities.find((i) => i.is_default) ?? identities[0])?.identity_id ?? '',
    to: '', cc: '', bcc: '', subject, body: '', signature: null, ccOpen: false, in_reply_to: null, references: null,
    originalHtml: null, originalText: null, originalRef: null, files, pictures: [], encrypt: false, decrypted: false, sign: false, signOptOut: false,
    message_id: null, forwards: null,
  };
  if (!msg || mode === 'new') return draft;
  draft.mode = mode;
  const mine = ownAddresses(identities);
  const own = mode !== 'forward' && isOwnMail(msg, mine);
  draft.identity_id = replyIdentity(msg, identities, own);
  if (mode === 'forward') {
    draft.subject = FORWARDED.test(msg.subject ?? '') ? (msg.subject ?? '') : `Fwd: ${msg.subject || ''}`;
    draft.originalHtml = forwardHtml(msg, html);
    draft.originalText = forwardQuote(msg, text);
    draft.originalRef = refOf(msg);
    draft.forwards = msg.message_id;
    return draft;
  }
  const to = own ? msg.to : replyRecipients(msg);
  draft.to = to.join(', ');
  draft.subject = msg.subject && ANSWERED.test(msg.subject) ? msg.subject : `Re: ${msg.subject || ''}`;
  draft.originalHtml = html ? replyHtml(msg, html) : null;
  draft.originalText = replyQuote(msg, text);
  draft.originalRef = refOf(msg);
  draft.in_reply_to = msg.message_id;
  draft.references = referencesOf(msg);
  if (mode === 'replyAll') {
    const taken = new Set([...mine, ...[msg.from ?? '', ...to].map(bareMailbox)]);
    draft.cc = others([...(msg.to ?? []), ...(msg.cc ?? [])], taken).join(', ');
    draft.ccOpen = draft.cc.length > 0;
  }
  return draft;
}

/** What a reply or forward takes from the reader's body (actions/mail.ts ReaderBody). */
export interface DraftBody {
  subject: string;
  /** whom a reply goes to (ReaderBody.reply: for decrypted content only the protected message's, maybe none) */
  reply: string[] | null;
  /** the others a reply all adds, for decrypted content (the protected To and Cc); null: the server's To and Cc */
  replyCc: string[] | null;
  text: string;
  quotable: boolean;
  /** anything in the message was decrypted (sinter-mail's summary.encrypted is not 'none') */
  decrypted: boolean;
}

/** The draft starts encrypted when the message it comes from had decrypted content (and says so, for the warning). */
function fromDecrypted(draft: ComposeDraft, b: DraftBody | null): ComposeDraft {
  return b?.decrypted ? { ...draft, encrypt: true, decrypted: true } : draft;
}

/**
 * A reply (or reply all) to the message the reader shows, `b` its body. For decrypted content the recipients come
 * only from the protected message (b.reply, b.replyCc), never from the server's outer headers, which whoever re-sent
 * the ciphertext chose: none there leaves the field empty for the user; and decrypted text is quoted only when a
 * good signature binds the sender (b.quotable). `html`: the mail as it is, from mail.original; without it its text is quoted.
 */
export function replyDraft(mode: 'reply' | 'replyAll', msg: Message, b: DraftBody | null, identities: Identity[], html: string | null = null): ComposeDraft {
  const draft = composeDraft(mode, replyOf(msg, b), identities, b?.quotable ? b.text : '', b?.quotable ? html : null);
  if (!b?.decrypted) return draft;
  const mine = ownAddresses(identities);
  let to = b.reply ?? [];
  // (one's own mail, as a good signature says: whom it went to, by the protected headers)
  if (b.quotable && isOwnMail({ ...msg, reply_to: to, to: b.replyCc ?? [] }, mine)) {
    const sentTo = new Set(msg.to.map(bareMailbox));
    const all = others(b.replyCc ?? [], mine);
    to = all.some((a) => sentTo.has(bareMailbox(a))) ? all.filter((a) => sentTo.has(bareMailbox(a))) : all;
  }
  const cc = mode === 'replyAll' ? others(b.replyCc ?? [], new Set([...mine, ...to.map(bareMailbox)])) : [];
  return fromDecrypted({ ...draft, to: to.join(', '), cc: cc.join(', '), ccOpen: cc.length > 0 }, b);
}


/** A forward of the message the reader shows, `b` its body, with the HTML and attachments mail.forwardFiles gave; `missing`: the names of those that could not be loaded. */
export function forwardDraft(msg: Message, b: DraftBody | null, identities: Identity[], html: string | null, files: File[], missing: string[] = []): ComposeDraft {
  const draft = fromDecrypted(composeDraft('forward', replyOf(msg, b), identities, b?.text ?? '', html, files), b);
  return missing.length ? { ...draft, notice: m.mail_forwardMissing({ names: missing.join(', ') }) } : draft;
}

/**
 * The recipients (and the sender's identity) an encrypted draft has no trusted key for: while encryption is on and
 * this is not empty, the draft is not sent (mail.send refuses it); turning encryption off is the user's choice. While
 * the own keys are `unvouched` the identity is not listed: compose asks to unlock the vault instead (vaultUnlockNeeded).
 */
export function missingKeys(draft: ComposeDraft, identities: Identity[], keys: ComposeKeys | null): string[] {
  const identity = identities.find((i) => i.identity_id === draft.identity_id);
  if (!keys) return [];
  const missing = draftRecipients(draft).filter((r) => !keys.keys.some((k) => hasEmail(k, r)));
  if (identity && !keys.unvouched && !keys.keys.some((k) => k.is_own && hasEmail(k, identity.email))) missing.push(identity.email.toLowerCase());
  return [...new Set(missing)];
}

/** The signature the draft goes out with; '' none. */
export function signatureOf(draft: ComposeDraft, identities: Identity[]): string {
  return draft.signature ?? identities.find((i) => i.identity_id === draft.identity_id)?.signature ?? '';
}

/** The draft with its signature among what the user writes, to change it for this mail; `text`: its Markdown (mail.signatureText). */
export function signatureInText(draft: ComposeDraft, text: string): ComposeDraft {
  return { ...draft, body: [draft.body.trim(), text].filter(Boolean).join('\n\n'), signature: '' };
}

/** The draft with the original mail's text among what the user writes, as a quote to answer line by line. */
export function originalInText(draft: ComposeDraft): ComposeDraft {
  const quote = textAsMarkdown(draft.originalText ?? '');
  return { ...draft, body: [draft.body.trim(), quote].filter(Boolean).join('\n\n'), originalHtml: null, originalText: null, originalRef: null };
}

export function composeTitle(mode: ComposeMode): string {
  return mode === 'forward' ? m.mail_forward() : mode === 'replyAll' ? m.mail_replyAll() : mode === 'reply' ? m.mail_reply() : m.mail_newMessage();
}

/** The address being typed: what follows the last comma that separates entries (not one in a quoted name). */
export function recipientToken(value: string): string {
  return value.slice(lastEntryStart(value)).trim();
}

/** `value` with the address being typed replaced by `addr`. */
export function withRecipient(value: string, addr: string): string {
  const start = lastEntryStart(value);
  return `${start > 0 ? value.slice(0, start) + ' ' : ''}${addr}, `;
}

export interface AddressSuggestion { name: string; email: string }

/**
 * Every contact e-mail address once, with the contact's name (GET /api/contacts). A vCard's EMAIL is anyone's text:
 * one that is not a plain `local@domain` is not offered.
 */
export function contactAddresses(contacts: ContactAddresses[]): AddressSuggestion[] {
  const seen = new Set<string>();
  const out: AddressSuggestion[] = [];
  for (const c of contacts) for (const e of c.emails ?? []) {
    if (e.value && isPlainAddress(e.value) && !seen.has(e.value.toLowerCase())) {
      seen.add(e.value.toLowerCase());
      out.push({ name: c.fn_name || '', email: e.value });
    }
  }
  return out;
}

/**
 * Up to 7 recipient suggestions for `token`: matching contacts first (the name quoted as the backend quotes it, so a
 * name holding a comma or an address stays one recipient), then the plain addresses seen in mail.
 */
export function recipientHits(token: string, contacts: AddressSuggestion[], seen: string[]): string[] {
  if (token.length < 2) return [];
  const q = token.toLowerCase();
  const hits = contacts.filter((c) => c.email.toLowerCase().includes(q) || c.name.toLowerCase().includes(q));
  const emails = new Set(hits.map((c) => c.email.toLowerCase()));
  return [
    ...hits.slice(0, 5).map((c) => formatAddress(c.name, c.email)),
    ...seen.filter((a) => isPlainAddress(a) && !emails.has(a.toLowerCase())),
  ].slice(0, 7);
}

/** The sender filter's suggestion rows: contacts matching the input, then addresses from mail not yet listed. */
export function senderHits(input: string, contacts: AddressSuggestion[], seen: string[], chosen: string[]) {
  const q = input.toLowerCase();
  return {
    contacts: contacts.filter((c) => !q || c.email.toLowerCase().includes(q) || c.name.toLowerCase().includes(q)).slice(0, 12),
    seen: input.trim() ? seen.filter((a) => !contacts.some((c) => c.email.toLowerCase() === a) && !chosen.includes(a)) : [],
    canAdd: !!input && !contacts.some((c) => c.email.toLowerCase() === q) && !seen.includes(q),
  };
}

export function senderLabel(addr: string, contacts: AddressSuggestion[]): string {
  return contacts.find((c) => c.email === addr)?.name || addr;
}

/**
 * Public keys the compose dialog may encrypt to (mail.composeKeys): per trusted key the address it was stored for (an
 * own key: the addresses its user IDs name); `pending`: keys found in mail that wait to be accepted; `vault`: the
 * server's vault's key fingerprints when this browser is one of its devices; `unlocked`: the unlocked keys' emails;
 * `quantum`: what is encrypted to the key is safe against quantum computers;
 * `unvouched`: the server lists own trusted keys, but nothing is unlocked and this browser kept no manifest's keys,
 * so none of them counts (ownKeyFilter, src/lib/pgp/known-keys.ts) until the vault is unlocked here.
 */
export interface ComposeKey { fingerprint: string; emails: string[]; is_own: boolean; quantum: boolean }
export interface ComposeKeys { keys: ComposeKey[]; pending: PendingKey[]; vault: string[]; unlocked: string[]; unvouched: boolean }

const hasEmail = (k: ComposeKey, email: string) => k.emails.includes(email.trim().toLowerCase());

/**
 * Can the draft be signed: an unlocked key for the identity, or an own key stored in the vault (while the own keys
 * are `unvouched`: a vault this browser is a device of, which sending unlocks).
 */
export function canSign(draft: ComposeDraft, identities: Identity[], keys: ComposeKeys | null): boolean {
  const identity = identities.find((i) => i.identity_id === draft.identity_id);
  if (!identity || !keys) return false;
  return keys.unlocked.includes(identity.email.toLowerCase()) ||
    keys.keys.some((k) => k.is_own && keys.vault.includes(k.fingerprint.toUpperCase())) ||
    (keys.unvouched && keys.vault.length > 0);
}

/**
 * Does compose say that the vault must be unlocked in this browser before it encrypts: the own keys are `unvouched`,
 * and encryption is on or would be possible but for the own key (a recipient, each with a trusted key).
 */
export function vaultUnlockNeeded(draft: ComposeDraft, keys: ComposeKeys | null): boolean {
  if (!keys?.unvouched) return false;
  const recipients = draftRecipients(draft);
  return draft.encrypt || (recipients.length > 0 && recipients.every((r) => keys.keys.some((k) => hasEmail(k, r))));
}

/**
 * Why an `unvouched` browser does not encrypt yet: it unlocks the vault once (a device of the vault: `vault` lists its
 * keys), or it is added to the vault in Settings first.
 */
export function unvouchedNote(keys: ComposeKeys): string {
  return keys.vault.length > 0 ? m.pgp_composeUnlockToEncrypt() : m.pgp_composePairToEncrypt();
}

/** Can the draft be encrypted: a trusted key for every recipient and an own key for the identity. */
export function canEncrypt(draft: ComposeDraft, identities: Identity[], keys: ComposeKeys | null): boolean {
  const identity = identities.find((i) => i.identity_id === draft.identity_id);
  if (!identity || !keys) return false;
  const recipients = draftRecipients(draft);
  return recipients.length > 0 &&
    recipients.every((r) => keys.keys.some((k) => hasEmail(k, r))) &&
    keys.keys.some((k) => k.is_own && hasEmail(k, identity.email));
}

/**
 * What the encryption button says: while it is on, also whether the mail will be safe against quantum computers, which
 * it is only when every key it is encrypted to is (mail.send takes all that fit a recipient or the identity), or whose is not.
 */
export function encryptLabel(draft: ComposeDraft, identities: Identity[], keys: ComposeKeys | null): string {
  if (!draft.encrypt || !keys || !canEncrypt(draft, identities, keys)) return m.pgp_composeEncrypt();
  const own = identities.find((i) => i.identity_id === draft.identity_id)!.email.toLowerCase();
  const weak = (email: string, isOwn: boolean) => keys.keys.some((k) => k.is_own === isOwn && !k.quantum && hasEmail(k, email));
  const emails = [...new Set([...draftRecipients(draft).filter((r) => weak(r, false)), ...(weak(own, true) ? [own] : [])])];
  return emails.length ? m.pgp_composeEncryptedClassic({ emails: emails.join(', ') }) : m.pgp_composeEncryptedQuantum();
}

/** The draft's recipients (To, Cc, Bcc), lowercase, each once. */
export function draftRecipients(draft: ComposeDraft): string[] {
  return [...new Set([...parseEnvelopeAddresses(draft.to), ...parseEnvelopeAddresses(draft.cc), ...parseEnvelopeAddresses(draft.bcc)]
    .map((r) => r.trim().toLowerCase()))];
}

/**
 * The keys found in mail for the draft's recipients that wait to be accepted: a recipient with only such a key cannot
 * be encrypted to until the user accepts it; one whose key changed (`change`) is still encrypted to the trusted key.
 */
export function waitingKeys(draft: ComposeDraft, keys: ComposeKeys | null): PendingKey[] {
  if (!keys) return [];
  const recipients = new Set(draftRecipients(draft));
  return keys.pending.filter((k) => recipients.has(k.email));
}

/** Signing is on by default when possible, unless the user turned it off. */
export function signs(draft: ComposeDraft, identities: Identity[], keys: ComposeKeys | null): boolean {
  return canSign(draft, identities, keys) && (draft.sign || !draft.signOptOut);
}

// ── Accounts, identities, virtual folders ────────────────────────────────────

/** A mail account's protocol, and how a JMAP account signs in (`oidc`: the user's own OIDC sign-in). */
export type Protocol = 'imap' | 'jmap';
export type AccountAuth = 'password' | 'bearer' | 'oidc' | 'oauth';

export interface AccountForm {
  account_id: string | null; display_name: string; sender_name: string; protocol: Protocol; jmap_url: string; auth: AccountAuth;
  host: string; port: number | null; username: string; password: string; use_tls: boolean; smtp_host: string; smtp_port: number | null;
  /** `oauth`: the server's OAuth client for Caley, and whether an existing account signs in at the server again */
  oauth_client_id: string; oauth_client_secret: string; authorize: boolean;
  /** the authserv-ids of the account's own mail server (spaces between them): whose Authentication-Results count */
  authserv_id: string;
  /** an existing account's sign-in as the dialog was opened with it (`passwordAgain`, `secretAgain`); null for a new one */
  stored: AccountTarget | null;
}

/** Where and as whom an account's stored password (or client secret) is sent: what the server compares before reusing it. */
export type AccountTarget = Pick<AccountForm, 'protocol' | 'auth' | 'jmap_url' | 'host' | 'port' | 'use_tls' | 'username' | 'smtp_host' | 'smtp_port' | 'oauth_client_id'>;

/**
 * GET /api/email/autodiscover: `{ found: false }` alone, or `found: true` with the IMAP and SMTP servers; `jmap_url`
 * when the domain has a JMAP server.
 */
export interface Autodiscovery {
  found: boolean; jmap_url?: string; provider_name?: string | null; imap_host?: string; imap_port?: number; imap_use_tls?: boolean;
  imap_username?: string; smtp_host?: string; smtp_port?: number;
}

export function newAccount(): AccountForm {
  return {
    account_id: null, display_name: '', sender_name: '', protocol: 'imap', jmap_url: '', auth: 'password', host: '', port: 993,
    username: '', password: '', use_tls: true, smtp_host: '', smtp_port: 587, oauth_client_id: '', oauth_client_secret: '', authorize: false,
    authserv_id: '', stored: null,
  };
}

export function editAccount(acc: Account, identities: Identity[]): AccountForm {
  const stored: AccountTarget = {
    protocol: acc.protocol, jmap_url: acc.jmap_url ?? '', auth: acc.auth, host: acc.host, port: acc.port, username: acc.username,
    use_tls: acc.use_tls, smtp_host: acc.smtp_host || '', smtp_port: acc.smtp_port || 587, oauth_client_id: acc.oauth_client_id ?? '',
  };
  return {
    ...stored, account_id: acc.account_id, display_name: acc.display_name,
    sender_name: identities.find((i) => i.account_id === acc.account_id && i.is_default)?.name ?? '',
    password: '', oauth_client_secret: '', authorize: false, authserv_id: acc.authserv_id ?? '', stored,
  };
}

/** The account dialog around its form: the step, what autodiscovery found, the advanced settings, error, busy. */
export interface AccountUi {
  step: 'basic' | 'details'; discovery: Autodiscovery | null; advanced: boolean; error: string; busy: boolean;
}

/**
 * The account dialog at a step: 'basic' (name and address, before autodiscovery) or 'details' (the servers),
 * with the advanced settings open unless autodiscovery found them.
 */
export function accountUi(step: 'basic' | 'details', discovery: Autodiscovery | null = null): AccountUi {
  return { step, discovery, advanced: step === 'details' && !discovery?.found && !discovery?.jmap_url, error: '', busy: false };
}

/**
 * The form after autodiscovery (`found` fills the servers; a JMAP server is taken over IMAP, signing in with the
 * user's OIDC sign-in when there is one); the display name defaults to the provider or domain.
 */
export function discovered(form: AccountForm, d: Autodiscovery | null, oidc = false): AccountForm {
  const next = { ...form };
  if (d?.found) {
    next.host = d.imap_host ?? next.host;
    next.port = d.imap_port ?? next.port;
    next.use_tls = d.imap_use_tls ?? next.use_tls;
    next.username = d.imap_username ?? next.username;
    next.smtp_host = d.smtp_host ?? next.smtp_host;
    next.smtp_port = d.smtp_port ?? next.smtp_port;
  }
  if (d?.jmap_url) {
    next.protocol = 'jmap';
    next.jmap_url = d.jmap_url;
    if (oidc) next.auth = 'oidc';
  }
  if (!next.display_name) next.display_name = (d?.found && d.provider_name) || form.username.split('@')[1] || '';
  return next;
}

/** Whether the account dialog asks for a password (or token): not for a JMAP account that signs in with OIDC or at the server. */
export function needsPassword(f: AccountForm): boolean {
  return !(f.protocol === 'jmap' && (f.auth === 'oidc' || f.auth === 'oauth'));
}

/** A JMAP URL's origin as the server reads it (`https://` when none is given), or null when it is no URL. */
function jmapOrigin(input: string): string | null {
  const url = input.trim();
  if (!url) return null;
  try {
    return new URL(url.includes('://') ? url : `https://${url}`).origin;
  } catch {
    return null;
  }
}

/**
 * Whether an existing account's password (or API token) has to be entered again: the server keeps the stored one only
 * while everything deciding where and as whom it is sent is unchanged (the protocol and sign-in, the username; IMAP:
 * its server, port and TLS, and the SMTP server and port, the IMAP host and 587 when empty; JMAP: the URL's origin).
 */
export function passwordAgain(f: AccountForm): boolean {
  const s = f.stored;
  if (!s || !needsPassword(f)) return false;
  if (s.protocol !== f.protocol || (f.protocol === 'jmap' && s.auth !== f.auth) || s.username !== f.username) return true;
  if (f.protocol === 'jmap') {
    const origin = jmapOrigin(f.jmap_url);
    return !origin || origin !== jmapOrigin(s.jmap_url);
  }
  const smtp = (host: string, port: number | null, imap: string) => `${(host || imap).toLowerCase()}:${port || 587}`;
  return s.host.toLowerCase() !== f.host.toLowerCase() || s.port !== f.port || s.use_tls !== f.use_tls
    || smtp(s.smtp_host, s.smtp_port, s.host) !== smtp(f.smtp_host, f.smtp_port, f.host);
}

/**
 * Whether an account that signs in at the server is moved to another server with the same OAuth client: its stored
 * client secret (if it has one) is not sent there, so it has to be entered again.
 */
export function secretAgain(f: AccountForm): boolean {
  const s = f.stored;
  return !!s && signsInAtServer(f) && s.auth === 'oauth' && s.oauth_client_id === f.oauth_client_id.trim()
    && jmapOrigin(s.jmap_url) !== jmapOrigin(f.jmap_url);
}

/** The account dialog's error: the server's refusal to reuse a stored secret as the hint's sentence, else its words. */
export function accountSaveError(error: { detail?: string | null }): string {
  if (error.detail === 'password_required') return m.mail_passwordAgain();
  if (error.detail === 'client_secret_required') return m.mail_clientSecretAgain();
  return error.detail ?? m.mail_saveAccountError();
}

/** Whether the account signs in at the mail server itself (saving it may go to the server's sign-in page). */
export function signsInAtServer(f: AccountForm): boolean {
  return f.protocol === 'jmap' && f.auth === 'oauth';
}

/** The redirect URI to register at the mail server for its OAuth client: this Caley's `/auth/jmap`. */
export function jmapRedirectUri(): string {
  return `${globalThis.location?.origin ?? ''}/auth/jmap`;
}

/**
 * The account form's body (POST /api/email/account); the port field is `required`, so it is set when the form submits.
 * `authserv_id` is always sent: the server replaces the stored ids with it.
 */
export function accountBody(f: AccountForm) {
  const jmap = f.protocol === 'jmap';
  return {
    account_id: f.account_id, display_name: f.display_name, sender_name: f.sender_name || null, protocol: f.protocol,
    jmap_url: jmap ? f.jmap_url : null, auth: jmap ? f.auth : 'password' as const, host: jmap ? '' : f.host, port: jmap ? 443 : f.port ?? 0,
    username: f.username, password: needsPassword(f) ? f.password : '', use_tls: f.use_tls,
    smtp_host: jmap ? null : f.smtp_host || null, smtp_port: jmap ? null : f.smtp_port || null,
    authserv_id: f.authserv_id.trim() || null,
    ...(signsInAtServer(f) ? { oauth_client_id: f.oauth_client_id, oauth_client_secret: f.oauth_client_secret || null, authorize: f.authorize } : {}),
  };
}

export type IdentityForm = Omit<Identity, 'identity_id' | 'sort_order'> & { identity_id: string | null };

export function identityBody(f: IdentityForm | Identity, is_default: boolean) {
  return { identity_id: f.identity_id, account_id: f.account_id, name: f.name, email: f.email, is_default, signature: f.signature };
}

export interface FolderDraft { folder_id: string | null; name: string; boxes: string[]; only_flagged: boolean; only_attachments: boolean }

export function folderDraft(folder: VirtualFolder | null): FolderDraft {
  if (!folder) return { folder_id: null, name: '', boxes: [], only_flagged: false, only_attachments: false };
  const all = folder.rules.length === 1 && folder.rules[0].account_id === null && folder.rules[0].mailbox_pattern === null;
  return {
    folder_id: folder.folder_id, name: folder.display_name, only_flagged: folder.only_flagged ?? false,
    only_attachments: folder.only_attachments ?? false,
    boxes: all ? [] : folder.rules.map((r) => `${r.account_id ?? ''}::${r.mailbox_pattern ?? ''}`),
  };
}

export function folderBody(d: FolderDraft) {
  const rules = d.boxes.length === 0
    ? [{ account_id: null, mailbox_pattern: null }]
    : d.boxes.map((key) => {
        const sep = key.indexOf('::');
        return { account_id: key.slice(0, sep) || null, mailbox_pattern: key.slice(sep + 2) || null };
      });
  return { folder_id: d.folder_id, display_name: d.name || m.mail_folderNamePlaceholder(), rules, only_flagged: d.only_flagged, only_attachments: d.only_attachments };
}

export function subscribed(mailboxes: Mailbox[], account_id: string): Mailbox[] {
  return mailboxes.filter((mb) => mb.account_id === account_id && mb.subscribed);
}



/** What the mail page reads of GET /api/contacts: names and e-mail addresses. */
export interface ContactAddresses { fn_name?: string; emails?: { value: string }[] }

/** The text body as plain and link pieces (`href` null for plain text). */
export function textSegments(text: string): { text: string; href: string | null }[] {
  return linkifySegments(text).map((seg) => ({ text: seg.text, href: 'href' in seg ? seg.href : null }));
}

/** A message's identity in lists and marks: account, mailbox and UID. */
export function messageKey(msg: MessageRef): string {
  return `${msg.account_id} ${msg.mailbox} ${msg.uid}`;
}
