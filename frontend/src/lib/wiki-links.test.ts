import { expect, test } from 'vitest';
import { parse, text, type Root } from '@tiaforge-ui/sinter-markdown';
import type { EventJson } from '../types/calendar.ts';
import type { Message } from './MailTypes.ts';
import type { Task } from './tasks.ts';
import { contactNote, eventNote, mailNote, noteBody, noteFileLink, noteFiles, noteForm, notePages, noteParent, noteSpace, withNote, wikiEventUrl, wikiFinds, wikiLead, wikiLinkKind, wikiMailUrl, wikiMdText } from './wiki-links.ts';
import { wikiLinkHref, wikiPublicLink, type WikiNode, type WikiSpace } from './wiki.ts';

const event = (over: Partial<EventJson> = {}): EventJson => ({
  account_id: 'secret-account', uid: 'ev(1)_x@host', time_range: '14:00-15:00', summary: 'Plan *all*', color: '', dtstart: '2026-12-28T14:00:00', dtend: '2026-12-28T15:00:00',
  start_date: '2026-12-28', end_date: '2026-12-28', is_all_day: false, tz: '', location: 'Room [2]', description: '', is_recurring: false, recurrence: null, calendar_href: '/cal/',
  master_dtstart: '', recurrence_id: '', recurrence_tz: '', alarms: [], attendees: [{ cn: 'Ada', email: 'ada@x.example', partstat: 'ACCEPTED' }, { cn: '', email: 'bob@x.example', partstat: 'ACCEPTED' }],
  read_only: false, ...over,
} as EventJson);

type Node = { type: string; url?: string; children?: Node[] };
const nodes = (doc: Root, type: string) => {
  const found: Node[] = [];
  const walk = (n: Node) => { if (n.type === type) found.push(n); n.children?.forEach(walk); };
  walk(doc as unknown as Node);
  return found;
};

test('text from a mail reads as it was written, whatever Markdown it holds', () => {
  for (const s of ['# no heading', '- no list', '+ a', '1. one', '2) two', '> x', '*a* _b_ `c` ~~d~~ ![i](http://x)', '<b>x</b> &amp; &copy;', '===', '---', 'a | b', '[x]: y', 'back\\slash', '$`a/b`$']) {
    const doc = parse(wikiMdText(s));
    expect(text(doc), s).toBe(s);
    expect((doc as unknown as Node).children!.map((n) => n.type), s).toEqual(['paragraph']);
  }
  const doc = parse(wikiMdText('See https://x.example/a_b?c=*d*, (https://y.example/z).'));
  expect(nodes(doc, 'link').map((n) => n.url)).toEqual(['https://x.example/a_b?c=*d', 'https://y.example/z']);
});

test('links name the thing itself, not the account', () => {
  expect(wikiMailUrl({ message_id: '<a(b)@x.example>' })).toBe('/mail/?mid=a%28b%29%40x.example');
  expect(wikiMailUrl({ message_id: null })).toBeNull();
  expect(wikiEventUrl(event())).toBe('/calendar/?uid=ev%281%29%5Fx%40host');
  expect(wikiEventUrl(event({ is_recurring: true }), true)).toBe('/calendar/?uid=ev%281%29%5Fx%40host&on=2026-12-28');
  expect(wikiLinkKind('/tasks/?uid=x')).toBe('tasks');
  expect(wikiLinkKind('/wiki/?path=x')).toBeNull();
  expect(wikiLinkKind('https://x.example/mail/?mid=x')).toBeNull();
  expect(wikiLinkHref('/mail/?mid=x')).toBe('/mail/?mid=x');
  expect(wikiPublicLink('/mail/?mid=x')).toBeNull();
  expect(wikiPublicLink('https://x.example/')).toBe('https://x.example/');
});

test('what the search finds, by kind, one per thing', () => {
  const mail = { message_id: '<m@x>', subject: 'Trip https://x.example/_a_ [1]', from: 'Ada', sent_at: 1 } as Message;
  const task = { uid: 't', summary: 'Book the trip', list_name: 'Home' } as Task;
  const found = wikiFinds('trip', [mail, mail, { ...mail, message_id: null }], [event()], [], [task, { ...task, uid: 'u', summary: 'Other' }], 'en');
  expect(found.map((g) => [g.kind, g.items.length])).toEqual([['mail', 1], ['calendar', 1], ['tasks', 1]]);
  const doc = parse(found[0]!.items[0]!.link);
  expect(nodes(doc, 'link').map((n) => n.url)).toEqual(['/mail/?mid=m%40x']);
  expect(text(doc)).toBe(mail.subject);
  expect(wikiFinds('t', [mail], [], [], [], 'en')).toEqual([]);
});

test('meeting notes start with the day, the place, the people and the link', () => {
  const note = eventNote(event(), 'en');
  expect(note.title).toBe('Plan *all*, December 28, 2026');
  const doc = parse(noteBody(note, true));
  expect((doc as unknown as Node).children!.map((n) => n.type)).toEqual(['paragraph', 'heading']);
  const read = text(doc);
  for (const part of ['Room [2]', 'Ada, bob@x.example', 'Plan *all*']) expect(read).toContain(part);
  expect(nodes(doc, 'link').map((n) => n.url)).toContain('/calendar/?uid=ev%281%29%5Fx%40host');
});

test('a mail\'s page quotes its text only when asked', () => {
  const note = mailNote({ message_id: 'm@x' }, { subject: ' Hi\n there ', from: 'Ada <ada@x.example>', date: 'today', encrypted: true }, 'Dear all,\r\n- one\r\n\r\n\r\n> old\r\n');
  expect(note.title).toBe('Hi there');
  expect(noteBody(note, false)).not.toContain('Dear');
  const quote = (parse(noteBody(note, true)) as unknown as Node).children![1]!;
  expect(quote.type).toBe('blockquote');
  expect(quote.children!.map((n) => n.type)).toEqual(['paragraph', 'paragraph']);
  expect(text(parse(noteBody(note, true)))).toContain('- one');
});

test('attachments for the wiki: those it takes, but for what the mail shows itself or is warned about; none of an encrypted mail unasked', () => {
  const att = (filename: string, content_type: string, more: object = {}) => ({ filename, content_type, size: 10, content_id: null, ...more });
  const ref = { account_id: 'a', mailbox: 'INBOX', uid: 1 };
  const files = noteFiles(ref, [att('a.pdf', 'application/octet-stream'), att('b.docm', 'application/msword', { risk: 'macro' }), att('huge.png', 'image/png', { size: 30 << 20 }),
    att('logo.png', 'image/png', { content_id: 'Logo@x' })], [att('secret.pdf', 'application/pdf')], '<img src="cid:logo@x">');
  expect(files.map((f) => [f.fits, f.inline, !!f.url])).toEqual([[true, false, true], [true, false, true], [false, false, true], [true, true, true], [true, false, false]]);
  const note = (encrypted: boolean) => mailNote({ message_id: 'm@x' }, { subject: 'Hi', from: 'Ada', date: 'today', encrypted }, 'Dear all', files);
  expect(noteForm(note(false))).toEqual({ title: 'Hi', withText: true, files: [0, 4], page: '' });
  expect(noteForm(note(true))).toMatchObject({ withText: false, files: [] });
});

test('added to a page, a mail is a section at its end, whatever its subject and file names hold', () => {
  const note = mailNote({ message_id: 'm@x' }, { subject: '# a [b](c)', from: 'Ada', date: 'today', encrypted: false }, 'Dear all');
  const file = noteFileLink('x](http://evil)\n![.png', { url: '/wiki-api/media/f/x.png', mime_type: 'image/png' });
  const doc = parse(withNote('- one\n- two\n\n\n', note, true, [file]));
  expect((doc as unknown as Node).children!.map((n) => n.type)).toEqual(['list', 'heading', 'paragraph', 'blockquote', 'paragraph']);
  expect(nodes(doc, 'image').map((n) => n.url)).toEqual(['/wiki-api/media/f/x.png']);
  expect(nodes(doc, 'link').map((n) => n.url)).toEqual(['/mail/?mid=m%40x']);
  expect(withNote('', note, false, [])).toMatch(/^## /);
});

test('the page added to last comes first, templates never', () => {
  const page = (id: string, parent_id: string | null = null) => ({ id, slug: id, path: id, title: id, parent_id, depth: 1, children: 0 });
  const pages = [page('home'), page('templates'), page('t', 'templates'), page('mail-templates'), page('mt', 'mail-templates'), page('work')];
  expect(notePages(pages, '', 'work').map((p) => p.id)).toEqual(['work', 'home']);
  expect(notePages(pages, 'HO', 'work').map((p) => p.id)).toEqual(['home']);
});

test('the place remembered counts while it is there and may be written to', () => {
  const spaces: WikiSpace[] = [{ id: 'home', name: '', personal: true, role: 'owner' }, { id: 'S', name: 'S', personal: false, role: 'editor' }, { id: 'V', name: 'V', personal: false, role: 'viewer' }];
  expect([noteSpace(spaces, 'S'), noteSpace(spaces, 'V'), noteSpace(spaces, 'gone'), noteSpace(spaces, '')]).toEqual(['S', '', '', '']);
  expect(noteParent([{ id: 'p' } as WikiNode], 'p')).toBe('p');
  expect(noteParent([], 'p')).toBe('');
});

test('a template takes the place of the heading for notes, after what the page is about and before a mail\'s text', () => {
  const note = eventNote(event(), 'en');
  expect(noteBody(note, false)).toBe(`${note.head}\n\n${note.start}\n\n`);
  expect(noteBody(note, false, '## Agenda\n')).toBe(`${note.head}\n\n## Agenda\n\n`);
  expect(noteBody(note, false, ' \n')).toBe(noteBody(note, false));
  const mail = mailNote({ message_id: 'm@x' }, { subject: 'Hi', from: 'Ada', date: 'today', encrypted: false }, 'Dear all');
  expect(noteBody(mail, true, '## Next')).toBe(`${mail.head}\n\n## Next\n\n> Dear all\n\n`);
});

test("a contact's note: the link that puts it on their page, whatever the template; a second one has its day in the title", () => {
  const ada = { uid: 'a b', fn_name: 'Ada [Lovelace]' };
  const note = contactNote(ada, false, '2026-12-28', 'en');
  expect(note.title).toBe('Ada [Lovelace]');
  expect(noteBody(note, false)).toContain('(/contacts/?uid=a%20b)');
  expect(noteBody(note, false, '## Calls\n')).toMatch(/uid=a%20b\)\n\n## Calls\n\n$/);
  expect(contactNote(ada, true, '2026-12-28', 'en').title).toMatch(/^Ada \[Lovelace\], .*28/);
  expect(contactNote({ uid: '1', fn_name: '' }, false, '2026-12-28', 'en').title).not.toBe('');
});

test('the card at a link says which page, file or part of the app it leads to', () => {
  const lead = wikiLead([{ id: '01A', path: 'travel/lisbon', title: 'Lisbon' } as never], 'fam');
  expect(lead('entry:01A')).toMatchObject({ name: 'Lisbon', href: expect.stringContaining('/wiki/?space=fam&path=travel/lisbon') });
  expect(lead('entry:01A~travel')!.name).toBe('Lisbon');
  expect(lead('entry:gone')!.href).toBeUndefined();
  expect(lead('/wiki-api/media/01B/my%20plan.pdf')).toEqual({ name: 'my plan.pdf', href: '/wiki-api/media/01B/my%20plan.pdf' });
  expect(lead('/tasks/?uid=x')!.href).toContain('/tasks/?uid=x');
  expect(lead('https://example.com')).toBeNull();
});
