// "Link to…" in a task's notes and an event's description (<note-link>), and where such a link leads (<note-text>,
// <note-editor>). The links are those of the wiki's pages (src/lib/wiki-links.ts), with this server's address before them,
// since other calendar apps show the notes too. Pure helpers, without the Markdown parser.
import type { RtLead } from '@tiavision/sinter-richtext';
import { m } from '@tiaforge-ui/sinter/messages';
import { pagePath } from './locale-path.ts';
import type { Message } from './MailTypes.ts';
import { pageOrigin } from './mail-tasks.ts';
import type { FoundPage } from './find.ts';
import { wikiMailFind, wikiMdLink, wikiPageUrl, type WikiFind, type WikiFinds } from './wiki-links.ts';

/** A page found or changed last, and the wiki it is in (`name`: '' for the user's own). */
export type NotePage = Pick<FoundPage, 'id' | 'title' | 'space' | 'name'>;

/** The Markdown of a link to what was found; `origin`: this page's. */
export function noteLink(found: Pick<WikiFind, 'id' | 'label'>, origin = pageOrigin()): string {
  return wikiMdLink(found.label, `${origin}${found.id}`);
}

/** Pages as things a link can go to. */
function notePagesFound(pages: readonly NotePage[] | null | undefined): WikiFind[] {
  return (pages ?? []).map((p) => {
    const url = wikiPageUrl(p.id, p.space), label = p.title.trim() || m.wiki_untitled();
    return { id: url, label, detail: p.name || m.wiki_mine(), link: wikiMdLink(label, url) };
  });
}

/** Mails opened last, as things a link can go to. */
function noteMailsFound(mails: readonly Message[] | null | undefined): WikiFind[] {
  return (mails ?? []).flatMap((msg) => wikiMailFind(msg) ?? []);
}

/** What the dialog lists under one heading. */
export interface NoteGroup {
  kind: WikiFinds['kind'] | 'wiki';
  title: string;
  items: WikiFind[];
}

const some = (groups: NoteGroup[]) => groups.filter((g) => g.items.length);

/** Before anything is typed: the mails opened last and the pages changed last. */
export function noteLast(mails: readonly Message[] | null | undefined, pages: readonly NotePage[] | null | undefined): NoteGroup[] {
  return some([
    { kind: 'mail', title: m.notes_linkMailsLast(), items: noteMailsFound(mails) },
    { kind: 'wiki', title: m.notes_linkPagesLast(), items: notePagesFound(pages) },
  ]);
}

/** What was found, the pages first as in the wiki's own "Link to…". */
export function noteGroups(pages: readonly NotePage[] | null | undefined, others: readonly WikiFinds[]): NoteGroup[] {
  return some([{ kind: 'wiki', title: m.nav_wiki(), items: notePagesFound(pages).slice(0, 8) }, ...others]);
}

const AREA = /^(?:\/[a-z]{2}(?:-[A-Za-z]+)?)?(\/(mail|calendar|tasks|contacts|wiki)\/\?([^#]*))$/;
const NAMED = { mail: 'mid', calendar: 'uid', tasks: 'uid', contacts: 'uid', wiki: 'id' } as const;

/** What in this Caley a complete address leads to, its path without a language; null for any other address, in Caley too. */
export function ownLink(url: string, origin = pageOrigin()): { area: keyof typeof NAMED; path: string } | null {
  if (!origin || !url.startsWith(`${origin}/`)) return null;
  const found = AREA.exec(url.slice(origin.length));
  if (!found) return null;
  const area = found[2] as keyof typeof NAMED;
  return new URLSearchParams(found[3]).get(NAMED[area]) ? { area, path: found[1]! } : null;
}

/** What the editor's card at a link says of one into Caley: which part of it; null for any other. */
export function noteLead(url: string): RtLead | null {
  const own = ownLink(url);
  if (!own) return null;
  const name = { mail: m.nav_mail(), calendar: m.nav_calendar(), tasks: m.nav_tasks(), contacts: m.nav_contacts(), wiki: m.nav_wiki() }[own.area];
  return { name, href: pagePath(own.path) };
}

/** The editor's `lead`: one function, so that the editor is not told of a new one each time. */
export const noteLeads = () => noteLead;

/** Whether an event has guests, who are sent its description. */
export function hasGuests(draft: { attendees: readonly { email: string }[] } | null): boolean {
  return !!draft?.attendees.some((a) => a.email.trim());
}
