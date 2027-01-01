import '../test-messages.ts';
import { expect, test } from 'vitest';
import {
  filesForLinks, filesLarge, filesTooLarge, linkBody, linkDraft, linkMarkdown, linksWanted, noLinkWork, storageCrumbs, storageDraft, storagePasswordNeeded,
  storageSaveError, withLinkChanged, withoutLink, type SharedFile,
} from './storage.ts';

const MB = 1024 * 1024;
const file = (name: string, size: number) => Object.defineProperty(new File([''], name), 'size', { value: size });
const link: SharedFile = {
  id: 'a1', url: 'https://caley.example/f/a1', name: 'Plan [v2]_final.pdf', size: 12 * MB, created_at: 0,
  expires_at: Date.UTC(2027, 0, 27, 12) / 1000, password: null, storage: 'Cloud',
};

test('the largest files go as links until the rest is small', () => {
  const text = { body: '', pictures: [] };
  const files = [file('a', 3 * MB), file('b', 20 * MB), file('c', 4 * MB)];
  expect(filesForLinks({ files, ...text }).map((f) => f.name)).toEqual(['b', 'c']);
  expect(filesTooLarge({ files, ...text, encrypt: false })).toBe(true);
  expect(filesTooLarge({ files: files.slice(1, 2), ...text, encrypt: false })).toBe(false);
  expect(filesTooLarge({ files: files.slice(1, 2), ...text, encrypt: true })).toBe(true);
  expect(filesForLinks({ files: [files[0]!], ...text })).toEqual([]);
  // a picture counts while it stands in the text, and cannot be a link
  const shown = { body: '![](cid:1@x)', pictures: [{ cid: '1@x', file: file('p', 6 * MB) }, { cid: '2@x', file: file('q', 90 * MB) }] };
  expect(filesForLinks({ files: [files[0]!], ...shown })).toEqual([files[0]]);
  expect([filesLarge({ files: [], ...shown }), filesTooLarge({ files: [], ...shown, encrypt: false })]).toEqual([false, false]);
});

test('a link in the text: its name is no Markdown, it goes with what stands behind it, and its date follows', () => {
  const text = linkMarkdown(link);
  expect(text).toMatch(/^\[Plan \\\[v2\\\]\\_final\.pdf\]\(https:\/\/caley\.example\/f\/a1\) \(.*12\.0 MB.*2027\)$/);
  expect(withoutLink(`Hello,\n\n${text}\n\nBye`, link)).toBe('Hello,\n\nBye');
  // changed by hand: only the link itself goes
  expect(withoutLink(`See [the plan](${link.url}), please`, link)).toBe('See , please');
  const other = { ...link, url: 'https://caley.example/f/b2' };
  expect(withoutLink(linkMarkdown(other), link)).toBe(linkMarkdown(other));
  const longer = { ...link, expires_at: link.expires_at + 7 * 86_400 };
  expect(withLinkChanged(`A\n\n${text}`, link, longer)).toBe(`A\n\n${linkMarkdown(longer)}`);
});

test('a link lasts until the day chosen, and as long as before when none was', () => {
  const draft = linkDraft(link)!;
  const now = new Date(2027, 0, 20, 15);
  expect(linkBody(draft, now)).toEqual({ id: 'a1', days: null, password: '' });
  expect(linkBody({ ...draft, until: '2027-01-25' }, now).days).toBe(5);
  expect(linkBody({ ...draft, until: '2029-01-25' }, now).days).toBe(365);
});

test('files of an encrypted mail are asked about first', () => {
  const files = [file('a', 1)];
  expect(linksWanted(noLinkWork(), files, { encrypt: true, decrypted: false })).toMatchObject({ asked: files, linking: [] });
  expect(linksWanted(noLinkWork(), files, { encrypt: false, decrypted: true })).toMatchObject({ asked: files, linking: [] });
  expect(linksWanted(noLinkWork(), files, null)).toMatchObject({ asked: [], linking: files });
});

test('the password is needed for a new storage and for another server or user', () => {
  const d = storageDraft({ storage_id: 's', display_name: 'Cloud', base_url: 'https://a.example/dav/', username: 'ada', link_folder: null }, false);
  expect(storagePasswordNeeded(d)).toBe(false);
  expect(storagePasswordNeeded({ ...d, base_url: 'https://a.example/other/' })).toBe(false);
  expect(storagePasswordNeeded({ ...d, base_url: 'https://b.example/dav/' })).toBe(true);
  expect(storagePasswordNeeded({ ...d, username: 'eve' })).toBe(true);
  expect(storagePasswordNeeded(storageDraft(null, true))).toBe(true);
});

test('the folders above', () => {
  expect(storageCrumbs('Cloud', 'A/B')).toEqual([{ name: 'Cloud', path: '' }, { name: 'A', path: 'A' }, { name: 'B', path: 'A/B' }]);
});

test('a refused folder is told apart from a refused sign-in', () => {
  const said = (detail: string) => storageSaveError({ status: 400, detail } as Parameters<typeof storageSaveError>[0]);
  expect(said('folder_refused')).toMatch(/^The sign-in worked, .*folder/);
  expect(said('sign_in_refused')).toContain('password');
});
