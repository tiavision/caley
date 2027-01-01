import { beforeEach, expect, test, vi } from 'vitest';
import { m } from '@tiaforge-ui/sinter/messages';
import type { CallContext } from '@tiaforge-ui/sinter';
import { openedLast, pagesLast } from '../actions/notes.ts';
import { hasGuests, noteLead, noteLink, ownLink } from './note-links.ts';
import { noteDoc } from './note-text.ts';
import { mailOpened, openedMails } from './opened-mails.ts';

beforeEach(() => localStorage.clear());
const here = location.origin;

test('a link has the whole address, and what it is called cannot end it', () => {
  expect(noteLink({ id: '/mail/?mid=a%40b', label: 'Re: [x](y)\n*z*' }, 'https://caley.example')).toBe('[Re: \\[x\\](y) \\*z\\*](https://caley.example/mail/?mid=a%40b)');
});

test('addresses of things in this Caley are its own, every other one is not', () => {
  const own = (url: string) => ownLink(url, 'https://caley.example')?.path ?? null;
  expect(own('https://caley.example/mail/?mid=a')).toBe('/mail/?mid=a');
  expect(own('https://caley.example/de/wiki/?space=s&id=p')).toBe('/wiki/?space=s&id=p');
  for (const url of ['https://caley.example/logout?t=1', 'https://caley.example/mail/?compose=mailto:a@b', 'https://caley.example/wiki/?path=a', 'https://caley.example.evil.example/mail/?mid=a',
    'https://caley.example@evil.example/mail/?mid=a', 'http://caley.example/mail/?mid=a', '/mail/?mid=a']) expect(own(url)).toBeNull();
  expect(noteLead(`${here}/tasks/?uid=t`)).toEqual({ name: m.nav_tasks(), href: '/tasks/?uid=t' });
  expect(noteLead('https://acme.example/')).toBeNull();
});

test('a note shows a link into Caley by its words, leading there in this tab', () => {
  const link = (text: string) => (noteDoc(text).children as any)[0].children[0];
  expect(link(`[bank.example: your invoice](${here}/mail/?mid=a%40b)`)).toMatchObject({ type: 'link', url: '/mail/?mid=a%40b', title: null, children: [{ value: 'bank.example: your invoice' }] });
  expect(link(`[out](${here}/logout)`).url).toBe(`${here}/logout`);
});

test('only guests with an address count', () => {
  expect([null, { attendees: [] }, { attendees: [{ email: ' ' }] }, { attendees: [{ email: 'a@b.example' }] }].map(hasGuests)).toEqual([false, false, false, true]);
});

const mail = (uid: number, mid: string | null = `<m${uid}@x>`, draft: unknown = null) => ({ account_id: 'a', mailbox: 'INBOX', uid, message_id: mid, draft }) as Parameters<typeof mailOpened>[0];

test('the mails opened last are kept by where they are, the latest first, each once', () => {
  for (let i = 1; i <= 10; i++) mailOpened(mail(i));
  mailOpened(mail(5)); mailOpened(mail(11, null)); mailOpened(mail(12, '<d@x>', {}));
  expect(openedMails().map((ref) => ref.uid)).toEqual([5, 10, 9, 8, 7, 6, 4, 3]);
  localStorage.setItem('caley:opened-mails', '{"a":1}');
  expect(openedMails()).toEqual([]);
});

test('a mail moved since it was opened is found again, one that is gone left out', async () => {
  for (const i of [1, 2, 3]) mailOpened(mail(i));
  const request = vi.fn(async (url: string) => {
    const q = new URL(url, here).searchParams;
    if (url.includes('/locate')) { if (q.get('mid') === 'm2@x') return { account_id: 'a', mailbox: 'Archive', uid: 20 }; throw new Error('404'); }
    if (q.get('uid') === '3') return mail(3);
    if (q.get('uid') === '20') return { ...mail(20), message_id: '<m2@x>' };
    throw new Error('404');
  });
  expect((await openedLast({ request } as unknown as CallContext)).map((msg) => msg.uid)).toEqual([3, 20]);
});

test('the pages changed last are those of all wikis together; one that does not answer leaves the others', async () => {
  const page = (id: string, at: string) => ({ id, path: id, updated_at: at, data: { title: id } });
  const request = async (url: string) => {
    if (url.endsWith('/spaces')) return { items: [{ id: 'me', personal: true, name: '' }, { id: 's', personal: false, name: 'Family' }, { id: 'x', personal: false, name: 'X' }] };
    if (url.includes('space=x')) throw new Error('500');
    return { items: url.includes('space=s') ? [page('b', '2027-01-02')] : [page('a', '2027-01-03'), page('c', '2027-01-01')] };
  };
  expect(await pagesLast({ request } as unknown as CallContext)).toEqual([
    { id: 'a', title: 'a', space: '', name: '' }, { id: 'b', title: 'b', space: 's', name: 'Family' }, { id: 'c', title: 'c', space: '', name: '' }]);
});
