// The wiki and the rest of Caley: links from a page to mails, events, contacts and tasks (the editor's "Link to…",
// <wiki-insert>), and pages made from a mail, an event or a contact (<wiki-note>). Pure helpers.
//
// A link names the thing by an id that is its own (a mail's Message-ID, the others' UIDs), never by the account or
// mailbox it is in: it goes on working when the thing moves, says nothing of the user's accounts to those who read a
// shared page, and opens for each of them who has the thing too. The page it leads to finds it (`/mail/?mid=`,
// `/calendar/?uid=`, `/contacts/?uid=`, `/tasks/?uid=`) or says that it is not there.
import type { RtLead } from '@tiavision/sinter-richtext';
import { m } from '@tiaforge-ui/sinter/messages';
import type { CalendarJson, ContactJson, EventJson } from '../types/calendar.ts';
import { eventDateLong, eventDay, shiftIso } from './events.ts';
import { formatEventTimes } from './format.ts';
import { attachmentUrl } from './mail.ts';
import type { Attachment, Message } from './MailTypes.ts';
import { mailMid } from './mail-tasks.ts';
import { formatDate } from './mailUtils.ts';
import { newTaskDraft, type Task, type TaskDraft } from './tasks.ts';
import { pagePath } from './locale-path.ts';
import { WIKI_SHOWN_MAX, wikiFileMax } from './wiki-files.ts';
import { sealedFileUrl, wikiAmongTemplates, wikiHref, wikiLinkHref, wikiMatches, wikiMailTemplates, wikiSealed, wikiSpace, wikiTemplates, wikiTitle, wikiWritable, type WikiNode, type WikiSpace } from './wiki.ts';

const escaped = (text: string) => text
  .replace(/[\\`*_[\]<>~|]|&(?=#?\w+;)/g, '\\$&')
  // what begins a list, a heading or a line under one
  .replace(/^([ \t]*)([-+=#])/gm, '$1\\$2')
  .replace(/^([ \t]*\d+)([.)])/gm, '$1\\$2');

const WEB_ADDRESS = /(https?:\/\/[^\s<>"\\`]*[^\s<>"\\`.,;:!?)\]}'*_])/;

/** Text as Markdown that reads as exactly that text, whoever wrote it. Web addresses become links to what they say. */
export function wikiMdText(text: string): string {
  return text.split(WEB_ADDRESS).map((part, i) => (i % 2 ? `<${part}>` : escaped(part))).join('');
}

/** A value in a link's address, with what would end the address in Markdown. */
const inUrl = (value: string) => encodeURIComponent(value).replace(/[!'()*~_]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);

const oneLine = (text: string) => text.replace(/\s+/g, ' ').trim();
/** A link in Markdown, `label` as its words, whoever wrote them. */
export const wikiMdLink = (label: string, url: string) => `[${escaped(oneLine(label))}](${url})`;

/** The link to a mail; none without a Message-ID. */
export function wikiMailUrl(msg: { message_id: string | null }): string | null {
  const mid = mailMid(msg);
  return mid ? `/mail/?mid=${inUrl(mid)}` : null;
}

/** The link to an event; `on`: to this occurrence of a recurring one (else it opens at the next). */
export function wikiEventUrl(ev: EventJson, on = false): string {
  return `/calendar/?uid=${inUrl(ev.uid)}${on && ev.is_recurring ? `&on=${eventDay(ev)}` : ''}`;
}

/** The link to a contact. */
export function wikiContactUrl(c: Pick<ContactJson, 'uid'>): string {
  return `/contacts/?uid=${inUrl(c.uid)}`;
}

/** The part of the app a link leads to (its icon stands beside it); null for any other link. */
export function wikiLinkKind(url: string): WikiFinds['kind'] | null {
  return (/^\/(mail|calendar|contacts|tasks)\/\?/.exec(url)?.[1] ?? null) as WikiFinds['kind'] | null;
}

// ── The editor's "Link to…" ────────────────────────────────────────────────────────────────────────────────

/** Something found that a link can go to; `link`: its Markdown. */
export interface WikiFind {
  id: string;
  label: string;
  detail: string;
  link: string;
}

export interface WikiFinds {
  kind: 'mail' | 'calendar' | 'contacts' | 'tasks';
  title: string;
  items: WikiFind[];
}

/** Whether `q` is enough to search mails, events, contacts and tasks with. */
export function wikiSearches(q: string): boolean {
  return q.trim().length > 1;
}

const PER_KIND = 5;

const holds = (words: readonly string[], ...texts: string[]) => {
  const text = texts.join(' ').toLocaleLowerCase();
  return words.every((w) => text.includes(w));
};

/** The first of `items` per id, as many as are shown. */
function some<T>(items: readonly T[] | null | undefined, find: (item: T) => WikiFind | null): WikiFind[] {
  const found = new Map<string, WikiFind>();
  for (const item of items ?? []) {
    const f = find(item);
    if (f && !found.has(f.id)) found.set(f.id, f);
    if (found.size === PER_KIND) break;
  }
  return [...found.values()];
}

/** A mail as something a link can go to; null without a Message-ID. */
export function wikiMailFind(msg: Message): WikiFind | null {
  const url = wikiMailUrl(msg), label = msg.subject?.trim() || m.mail_noSubject();
  return url === null ? null : { id: url, label, detail: [msg.from, formatDate(msg.sent_at)].filter(Boolean).join(' · '), link: wikiMdLink(label, url) };
}

/** What `q` finds outside the wiki, by kind. Mails and events come searched by the server; contacts and tasks whole. */
export function wikiFinds(q: string, mails: readonly Message[], events: readonly EventJson[], contacts: readonly ContactJson[],
  tasks: readonly Task[], locale: string): WikiFinds[] {
  if (!wikiSearches(q)) return [];
  const words = q.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  const all: WikiFinds[] = [
    { kind: 'mail', title: m.nav_mail(), items: some(mails, wikiMailFind) },
    { kind: 'calendar', title: m.nav_calendar(), items: some(events, (ev) => {
      const url = wikiEventUrl(ev), label = ev.summary.trim() || m.wiki_untitled();
      return { id: url, label, detail: ev.is_recurring ? m.event_repeats() : eventDateLong(ev.dtstart, locale), link: wikiMdLink(label, url) };
    }) },
    { kind: 'contacts', title: m.nav_contacts(), items: some(contacts, (c) => {
      const mail = c.emails[0]?.value ?? '', label = c.fn_name.trim() || mail;
      if (!label || !holds(words, c.fn_name, c.org, ...c.emails.map((e) => e.value))) return null;
      const url = wikiContactUrl(c);
      return { id: url, label, detail: mail || c.org, link: wikiMdLink(label, url) };
    }) },
    { kind: 'tasks', title: m.nav_tasks(), items: some(tasks, (t) => {
      if (!holds(words, t.summary, t.list_name)) return null;
      const url = `/tasks/?uid=${inUrl(t.uid)}`, label = t.summary.trim() || m.wiki_untitled();
      return { id: url, label, detail: t.list_name, link: wikiMdLink(label, url) };
    }) },
  ];
  return all.filter((g) => g.items.length);
}

// ── What a link opens ──────────────────────────────────────────────────────────────────────────────────────

/** The contact shown: the one the page's own `?contact=` names, or a link's `?uid=`. */
export function contactShown<T extends { uid: string }>(contacts: readonly T[], param: string | null | undefined,
  uid: string | null | undefined, paramOf: (c: T) => string): T | undefined {
  if (param) return contacts.find((c) => paramOf(c) === param);
  return uid ? contacts.find((c) => c.uid === uid) : undefined;
}

// ── Tasks about a page ─────────────────────────────────────────────────────────────────────────────────────

/** The link to a page by its id, which it keeps wherever it is moved; the wiki page goes on to its path. */
export function wikiPageUrl(id: string, space: string): string {
  return `/wiki/?${space ? `space=${inUrl(space)}&` : ''}id=${inUrl(id)}`;
}

/** The page a task's URL leads to; null for any other. */
export function taskPage(t: { url?: string | null }): { id: string; space: string } | null {
  const query = /^https?:\/\/[^/?#]+(?:\/[a-z-]+)?\/wiki\/\?([^#]+)$/i.exec(t.url ?? '')?.[1];
  const params = new URLSearchParams(query ?? ''), id = params.get('id');
  return id ? { id, space: params.get('space') ?? '' } : null;
}

/** Where a task about a page leads, in this page's language; '' for any other task. */
export function taskPageHref(t: { url?: string | null }): string {
  const page = taskPage(t);
  return page ? pagePath(wikiPageUrl(page.id, page.space)) : '';
}

/** The tasks about the page. */
export function tasksOfPage<T extends { url?: string | null }>(tasks: readonly T[] | null | undefined, id: string): T[] {
  return (tasks ?? []).filter((t) => taskPage(t)?.id === id);
}

/** A task to get back to the page, due tomorrow, in the task list used last. Tasks are not encrypted: about a page of an
 *  encrypted wiki, the form says so. */
export function pageTaskDraft(page: { id: string; title: string }, space: string, lists: readonly CalendarJson[], today: string, last: string,
  origin: string): TaskDraft {
  return {
    ...newTaskDraft(null, lists, today, last),
    summary: page.title, dueDate: shiftIso(today, 1), url: `${origin}${wikiPageUrl(page.id, space)}`,
    ...(wikiSealed(space) ? { fromEncrypted: true } : {}),
  };
}

// ── Pages made from a mail or an event ─────────────────────────────────────────────────────────────────────

/** A page to be made (<wiki-note>). */
export interface WikiNote {
  kind: 'mail' | 'event' | 'contact';
  title: string;
  /** Markdown: what it is about, with the link back */
  head: string;
  /** Markdown: how its own text begins when it is not made from a template */
  start?: string;
  /** the mail's text, quoted, when it can be taken over; '' for none */
  quote: string;
  /** the mail was encrypted: the form says the wiki is not */
  encrypted: boolean;
  /** the mail's attachments */
  files?: WikiNoteFile[];
}

/** An attachment that can go into the wiki with its mail. */
export interface WikiNoteFile {
  name: string;
  type: string;
  size: number;
  /** where the server has it; '' for a decrypted one (src/lib/decrypted-files.ts) */
  url: string;
  /** shown within the mail (a signature's logo, mostly): not chosen at first */
  inline: boolean;
  /** one the reader warns about (it runs code, or opens as a web page): not chosen at first */
  risky: boolean;
  /** the wiki takes a file of this size */
  fits: boolean;
}

/** What came of it: the page made or added to, and the attachments that did not get there. */
export interface WikiNoted {
  id: string;
  path: string;
  title: string;
  failed: string[];
}

/** Where a kind of page was made last: the wiki ('' the user's own), and the page above it. */
export interface WikiNotePlace {
  space: string;
  parent: string;
  /** the template it was made from, none in a place kept before there were templates */
  template?: string;
  /** the page something was added to last, listed first */
  page?: string;
  /** whether it was a page that was there already */
  adding?: boolean;
}

/** Lines `Name: value`, one under the other in one paragraph. */
const facts = (rows: readonly (readonly [string, string])[]) =>
  rows.filter(([, value]) => value).map(([name, value]) => `**${name}:** ${value}`).join('\\\n');

const MAX_QUOTE = 100_000;

/** A mail's text as a quote. */
function quoted(text: string): string {
  const cut = text.length > MAX_QUOTE ? `${text.slice(0, MAX_QUOTE)}…` : text;
  const lines = cut.replace(/\r\n?/g, '\n').trim().split('\n').map((l) => l.replace(/[\u200b\ufeff]/g, '').trim());
  const kept = lines.filter((l, i) => l || lines[i - 1]);
  return kept.map((l, i) => (l ? `> ${wikiMdText(l)}${kept[i + 1] ? '\\' : ''}` : '>')).join('\n');
}

/** The images the wiki shows, by what the mail calls them. */
const WIKI_IMAGE = /^image\/(?:png|jpeg|gif|webp|avif)$/i;
const WIKI_IMAGE_NAME = /\.(?:png|jpe?g|gif|webp|avif)$/i;

/** The mail's attachments for the wiki: the ones the server has, and the decrypted ones the reader has; `html`: the mail's
 *  HTML, which shows some of them itself; `maxMb`: `user.wiki_max_file_mb`. */
export function noteFiles(msg: Pick<Message, 'account_id' | 'mailbox' | 'uid'>, stored: readonly Attachment[], decrypted: readonly Attachment[], html: string, maxMb?: number): WikiNoteFile[] {
  const text = html.toLowerCase(), max = wikiFileMax(maxMb);
  const file = (a: Attachment, url: string): WikiNoteFile => {
    const type = a.content_type?.split(';', 1)[0]!.trim() ?? '';
    return {
      name: a.filename, type, size: a.size, url,
      inline: !!a.content_id && text.includes(`cid:${a.content_id.replace(/^<|>$/g, '').toLowerCase()}`),
      risky: !!a.risk,
      fits: a.size <= (WIKI_IMAGE.test(type) || WIKI_IMAGE_NAME.test(a.filename) ? Math.min(max, WIKI_SHOWN_MAX) : max),
    };
  };
  return [...stored.map((a) => file(a, attachmentUrl(msg, a.filename))), ...decrypted.map((a) => file(a, ''))];
}

/** The form as it opens: an encrypted mail's text and attachments go in only when asked for, and no page is chosen. `files`:
 *  the attachments chosen, by their index. */
export function noteForm(note: WikiNote | null): { title: string; withText: boolean; files: number[]; page: string } {
  const files = (note?.files ?? []).flatMap((f, i) => (f.fits && !f.inline && !f.risky ? [i] : []));
  return { title: note?.title ?? '', withText: !!note?.quote && !note.encrypted, files: note?.encrypted ? [] : files, page: '' };
}

/** `picked` with `i` in it, or without. */
export function noteFlipped(picked: readonly number[], i: number): number[] {
  return picked.includes(i) ? picked.filter((x) => x !== i) : [...picked, i];
}

/** An uploaded attachment in the page: an image shown, any other as a link. */
export function noteFileLink(name: string, file: { url: string; mime_type: string }): string {
  return `${file.mime_type.startsWith('image/') ? '!' : ''}${wikiMdLink(name, file.url)}`;
}

/** The page of a mail: its subject as the title; whom it is from, when, the link to it, its text. */
export function mailNote(msg: { message_id: string | null }, mail: { subject: string; from: string; date: string; encrypted: boolean }, text: string,
  files: WikiNoteFile[] = []): WikiNote {
  const subject = oneLine(mail.subject) || m.mail_noSubject(), url = wikiMailUrl(msg);
  return {
    kind: 'mail', title: subject.slice(0, 200), encrypted: mail.encrypted, quote: text.trim() ? quoted(text) : '', files,
    head: facts([
      [m.wiki_noteFrom(), wikiMdText(oneLine(mail.from))],
      [m.wiki_noteDate(), wikiMdText(mail.date)],
      [m.wiki_noteMail(), url ? wikiMdLink(subject, url) : ''],
    ]),
  };
}

/** The page for a meeting's notes: the event and its day as the title; when, where and with whom, the link to it. */
export function eventNote(ev: EventJson, locale: string): WikiNote {
  const summary = oneLine(ev.summary) || m.wiki_untitled(), day = eventDateLong(ev.dtstart, locale);
  const people = ev.attendees.map((a) => a.cn || a.email).filter(Boolean).join(', ');
  return {
    kind: 'event', title: `${summary.slice(0, 160)}, ${day}`, encrypted: false, quote: '', start: `## ${m.wiki_noteNotes()}`,
    head: facts([
      [m.event_time(), wikiMdText(formatEventTimes(ev).localText)],
      [m.event_location(), wikiMdText(oneLine(ev.location))],
      [m.event_attendees(), wikiMdText(oneLine(people))],
      [m.wiki_noteEvent(), wikiMdLink(summary, wikiEventUrl(ev, true))],
    ]),
  };
}

/** A page of notes about a contact: the link that puts it on their page. `more`: they have notes already, so the day is
 *  in the title (two pages in one place cannot share one). */
export function contactNote(c: Pick<ContactJson, 'uid' | 'fn_name'>, more: boolean, today: string, locale: string): WikiNote {
  const name = oneLine(c.fn_name) || m.contacts_unnamed();
  return {
    kind: 'contact', title: more ? `${name.slice(0, 160)}, ${eventDateLong(today, locale)}` : name.slice(0, 200), encrypted: false, quote: '',
    head: facts([[m.wiki_noteContact(), wikiMdLink(name, wikiContactUrl(c))]]),
  };
}

/** The heading of the dialog that makes the page. */
export function noteHeading(note: WikiNote | null): string {
  if (note?.kind === 'contact') return m.contacts_newNote();
  return note?.kind === 'event' ? m.wiki_noteMeeting() : m.wiki_noteAdd();
}

/** The Markdown of the page, with the text of the `template` it is made from and the attachments (`files`, their Markdown). */
export function noteBody(note: WikiNote, withQuote: boolean, template = '', files: readonly string[] = []): string {
  return [note.head, template.trim() ? template.trimEnd() : note.start, withQuote ? note.quote : '', ...files].filter(Boolean).map((part) => `${part}\n\n`).join('');
}

/** A page's text with `note` as a section of its own at the end. */
export function withNote(body: string, note: WikiNote, withQuote: boolean, files: readonly string[]): string {
  return `${body.trim() ? `${body.trimEnd()}\n\n` : ''}## ${escaped(note.title)}\n\n${noteBody(note, withQuote, '', files)}`;
}

/** The pages something can be added to that `q` finds, the one used last (`last`) first; not the templates. */
export function notePages(pages: readonly WikiNode[], q: string, last: string | undefined): WikiNode[] {
  const mail = wikiMailTemplates(pages);
  const found = wikiMatches(pages, q).filter((n) => !wikiAmongTemplates(pages, n.id) && n.id !== mail.above?.id && !mail.templates.includes(n));
  return [...found.filter((n) => n.id === last), ...found.filter((n) => n.id !== last)];
}

/** The wikis a page can be made in. */
export function noteSpaces(spaces: readonly WikiSpace[]): WikiSpace[] {
  return spaces.filter((s) => s.personal || wikiWritable(spaces, s.id));
}

/** The wiki remembered, while the user may still write there; else their own (''). */
export function noteSpace(spaces: readonly WikiSpace[], space: string): string {
  return space && wikiSpace(noteSpaces(spaces), space) ? space : '';
}

/** The page above remembered, while it is still there; else the top level (''). */
export function noteParent(pages: readonly WikiNode[], parent: string): string {
  return pages.some((p) => p.id === parent) ? parent : '';
}

/** The template remembered, while it is still there; else none (''). */
export function noteTemplate(pages: readonly WikiNode[], template: string | undefined): string {
  return wikiTemplates(pages).find((t) => t.id === template)?.id ?? '';
}

/** A page just made, open in the editor. */
export function wikiEditHref(path: string, space: string): string {
  return `${wikiHref(path, space)}&edit=1`;
}

/** What the editor's card at a link says of an address of the wiki's: the page's title, the file's name, or which part of
 *  the app it leads to; null for any other, which speaks for itself. */
export function wikiLead(pages: readonly WikiNode[], space: string): (url: string) => RtLead | null {
  return (url) => {
    if (url.startsWith('entry:')) {
      // (hazel-cms writes the page's address behind the id, for people)
      const id = url.slice('entry:'.length).split('~')[0], page = pages.find((n) => n.id === id);
      return page ? { name: wikiTitle(page), href: wikiHref(page.path, space) } : { name: m.wiki_rtPageGone() };
    }
    if (sealedFileUrl(url)) return { name: m.wiki_rtFile(), href: url };
    const file = /^\/wiki-api\/media\/[^/]+\/([^/?#]+)$/.exec(url)?.[1];
    if (file) return { name: decoded(file), href: url };
    const kind = wikiLinkKind(url);
    return kind ? { name: { mail: m.nav_mail(), calendar: m.nav_calendar(), contacts: m.nav_contacts(), tasks: m.nav_tasks() }[kind], href: wikiLinkHref(url) } : null;
  };
}

const decoded = (text: string): string => {
  try { return decodeURIComponent(text); } catch { return text; }
};
