// The search over everything (find/index.html): what is found, by the part of the app it is in, as rows that link to
// it. The server searches mails, events and pages; contacts and tasks are few and come whole, searched here. The
// Android app's SearchScreen.kt is its counterpart.
import { m } from '@tiaforge-ui/sinter/messages';
import type { ContactJson, EventJson } from '../types/calendar.ts';
import type { Message } from './MailTypes.ts';
import { contactInitial, contactKey, contactParam, contactPhotoUrl, contactSeed, nameInitial, nameSeed } from './contacts.ts';
import { eventDateLong } from './events.ts';
import { pagePath } from './locale-path.ts';
import { formatDate, senderName } from './mailUtils.ts';
import { folderName } from './mail.ts';
import { noteLine } from './note-plain.ts';
import { completedText, dueText, isOpen, type Task } from './tasks.ts';
import { pageTitle } from './page-title.ts';
import { wikiHref, type WikiHit } from './wiki.ts';
import { wikiEventUrl } from './wiki-links.ts';

export type FindArea = 'contacts' | 'wiki' | 'tasks' | 'calendar' | 'mail';
const AREAS: readonly FindArea[] = ['contacts', 'wiki', 'tasks', 'calendar', 'mail'];

/** How many of each are shown beside the others. */
export const FIND_FEW = 5;

/** A page found, and the wiki it is in (`name`: '' for the user's own). */
export interface FoundPage extends WikiHit {
  space: string;
  name: string;
}

/** `whole`: every wiki answered. */
export interface FoundPages {
  pages: FoundPage[];
  whole: boolean;
}

export interface FindRow {
  id: string;
  href: string;
  title: string;
  /** a line under the title */
  detail: string;
  /** a second one: where a page has the words */
  parts?: { text: string; hit: boolean }[];
  /** what stands before it: an avatar (`hue`, `initial`, `photo`, or a company's sign), a list's colour, `pageTitle` for a page's mark */
  hue?: string;
  initial?: string;
  photo?: string;
  company?: boolean;
  color?: string;
  page?: string;
  done?: boolean;
  unread?: boolean;
}

export interface FindGroup {
  area: FindArea;
  title: string;
  rows: FindRow[];
  /** where all of them are, while only a few are shown; '' when these are all */
  all: string;
}

/** What is searched with, without the spaces around it; '' while that is too short. */
export function findWords(q: string | null | undefined): string {
  const words = (q ?? '').trim();
  return words.length > 1 ? words : '';
}

/** The one part of the app shown (the URL's `in`), or '' for all. The calendar has a search of its own (/search/). */
export function findIn(param: string | null | undefined): FindArea | '' {
  return AREAS.find((a) => a === param && a !== 'calendar') ?? '';
}

export function findHref(q: string, area: FindArea | '' = ''): string {
  const params = new URLSearchParams();
  if (q) params.set('q', q);
  if (area) params.set('in', area);
  const query = params.toString();
  return pagePath(`/find/${query ? `?${query}` : ''}`);
}

export function findTitle(area: FindArea): string {
  switch (area) {
    case 'contacts': return m.nav_contacts();
    case 'wiki': return m.nav_wiki();
    case 'tasks': return m.nav_tasks();
    case 'calendar': return m.nav_calendar();
    case 'mail': return m.nav_mail();
  }
}

/** Those of `items` that have every word somewhere in `texts`; first those that have them all in the first text. */
function matching<T>(items: readonly T[] | null | undefined, q: string, texts: (item: T) => readonly string[]): T[] {
  const words = q.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  const first: T[] = [], rest: T[] = [];
  for (const item of items ?? []) {
    const lower = texts(item).map((t) => t.toLocaleLowerCase());
    if (words.every((w) => lower[0]!.includes(w))) first.push(item);
    else if (words.every((w) => lower.some((t) => t.includes(w)))) rest.push(item);
  }
  return [...first, ...rest];
}

const joined = (...texts: (string | null | undefined)[]) => texts.filter(Boolean).join(' · ');

function contactRow(c: ContactJson): FindRow {
  const mail = c.emails[0]?.value ?? '';
  return {
    id: contactKey(c), href: pagePath(`/contacts/?contact=${encodeURIComponent(contactParam(c))}`), title: c.fn_name || mail || '—',
    detail: joined(c.company ? m.contacts_company() : c.org, mail || c.phones[0]?.value),
    hue: contactSeed(c), initial: contactInitial(c), company: c.company, ...(c.has_photo ? { photo: contactPhotoUrl(c) } : {}),
  };
}

function pageRow(p: FoundPage): FindRow {
  return {
    id: `${p.space}\n${p.id}`, href: wikiHref(p.path, p.space), title: pageTitle(p.title) || m.wiki_untitled(),
    detail: p.name, parts: p.snippet.parts, page: p.title,
  };
}

function taskRow(t: Task, today: string, locale: string): FindRow {
  return {
    id: t.key, href: pagePath(`/tasks/?uid=${encodeURIComponent(t.uid)}`), title: t.summary || m.wiki_untitled(),
    detail: joined(isOpen(t) ? dueText(t, today, locale) : completedText(t, today, locale), t.list_name), color: t.color, done: !isOpen(t),
  };
}

function eventRow(ev: EventJson, locale: string): FindRow {
  return {
    id: `${ev.account_id}\n${ev.calendar_href}\n${ev.uid}\n${ev.dtstart}`, href: pagePath(wikiEventUrl(ev)), title: ev.summary || m.wiki_untitled(),
    detail: joined(ev.is_recurring ? m.event_repeats() : eventDateLong(ev.dtstart, locale), ev.location), color: ev.color,
  };
}

function mailRow(msg: Message): FindRow {
  const who = senderName(msg.from) || m.mail_unknownSender();
  const query = new URLSearchParams({ account_id: msg.account_id, mailbox: msg.mailbox, uid: String(msg.uid) });
  return {
    id: `${msg.account_id}\n${msg.mailbox}\n${msg.uid}`, href: pagePath(`/mail/?${query}`), title: msg.subject || m.mail_noSubject(),
    detail: joined(who, formatDate(msg.sent_at), folderName(msg.mailbox)), hue: nameSeed(who), initial: nameInitial(who), unread: !msg.is_read,
  };
}

/** What there is to look through; each list as far as it has loaded. */
export interface FindSources {
  contacts: readonly ContactJson[];
  pages: FoundPages | null;
  tasks: readonly Task[];
  events: readonly EventJson[];
  mails: readonly Message[];
}

/** What `q` finds: a few of each part of the app, or all of the one in `area`; parts without any are left out. A part
 *  waits for those above it (`waiting`: not answered yet), so that none is pushed down as it is read. */
export function findGroups(q: string, area: FindArea | '', from: FindSources, waiting: Readonly<Record<FindArea, boolean>>, today: string, locale: string): FindGroup[] {
  const words = findWords(q);
  if (!words) return [];
  const some = <T>(of: FindArea, items: readonly T[], row: (item: T) => FindRow): FindGroup => ({
    area: of, title: findTitle(of), rows: (area ? items : items.slice(0, FIND_FEW)).map(row),
    all: area || items.length <= FIND_FEW ? '' : of === 'calendar' ? pagePath(`/search/?${new URLSearchParams({ q: words })}`) : findHref(words, of),
  });
  const groups: Record<FindArea, () => FindGroup> = {
    contacts: () => some('contacts', matching(from.contacts, words, (c) => [c.fn_name, c.org, ...c.emails.map((e) => e.value), ...c.phones.map((p) => p.value)]), contactRow),
    wiki: () => some('wiki', from.pages?.pages ?? [], pageRow),
    tasks: () => {
      const found = matching(from.tasks, words, (t) => [t.summary, noteLine(t.description), t.location, ...t.categories]);
      return some('tasks', [...found.filter(isOpen), ...found.filter((t) => !isOpen(t))], (t) => taskRow(t, today, locale));
    },
    calendar: () => some('calendar', from.events, (ev) => eventRow(ev, locale)),
    mail: () => some('mail', from.mails, mailRow),
  };
  const areas = area ? [area] : AREAS, wait = areas.findIndex((a) => waiting[a]);
  return (wait < 0 ? areas : areas.slice(0, wait)).map((a) => groups[a]()).filter((g) => g.rows.length);
}

/** The result `step` rows from the one that has the focus (the field: from before the first), or the field above the first. */
export function findStep(from: EventTarget | null, step: number): HTMLElement | null {
  if (!(from instanceof HTMLElement)) return null;
  const all = [...(from.closest('main')?.querySelectorAll<HTMLElement>('#find-field, .find-row') ?? [])];
  const at = all.indexOf(from);
  return at < 0 ? null : all[at + step] ?? null;
}
