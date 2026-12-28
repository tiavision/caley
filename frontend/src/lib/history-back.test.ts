import { describe, expect, it } from 'vitest';
import { entryBefore, entryLast, entryOutside, without } from './history-back.ts';

const at = (urls: string[]) => urls.map((url, i) => ({ key: `k${i}`, url: 'https://c.example/en/mail/' + url }));

describe('history-back', () => {
  it('goes back to the list the message was opened from', () => {
    expect(entryBefore(at(['?a=1&m=INBOX', '?a=1&m=INBOX&uid=3']), 1, 'uid')).toBe('k0');
  });

  it('skips the messages opened one after another', () => {
    expect(entryBefore(at(['?a=1&m=INBOX', '?a=1&m=INBOX&uid=3', '?a=1&m=INBOX&uid=4']), 2, 'uid')).toBe('k0');
  });

  it('takes a list whose parameters the message URL keeps (a virtual folder, a page)', () => {
    expect(entryBefore(at(['?folder=f&page=2', '?folder=f&page=2&a=1&m=INBOX&uid=3']), 1, 'uid')).toBe('k0');
  });

  it('answers none when the message was not opened from a list', () => {
    expect(entryBefore(at(['?a=1&m=INBOX&uid=3']), 0, 'uid')).toBeNull();
    expect(entryBefore(at(['?a=1&m=Sent', '?a=1&m=INBOX&uid=3']), 1, 'uid')).toBeNull();
    const other = [{ key: 'k0', url: 'https://c.example/en/calendar/' }, ...at(['?a=1&m=INBOX&uid=3']).map((e) => ({ ...e, key: 'k1' }))];
    expect(entryBefore(other, 1, 'uid')).toBeNull();
  });

  it('leaves for the page whose link opened the message, when asked to', () => {
    const from = (path: string) => [{ key: 'k0', url: `https://c.example${path}` },
      ...at(['?a=1&m=INBOX&uid=3', '?a=1&m=INBOX&uid=4']).map((e, i) => ({ ...e, key: `k${i + 1}` }))];
    expect(entryBefore(from('/en/wiki/?path=home'), 2, 'uid', true)).toBe('k0');
    expect(entryBefore(from('/en/wiki/?path=home'), 2, 'uid')).toBeNull();
    // the login page would only lead here again
    expect(entryBefore(from('/en/?next=%2Fen%2Fmail%2F'), 2, 'uid', true)).toBeNull();
    // the list still comes first
    expect(entryBefore(at(['?a=1&m=INBOX', '?a=1&m=INBOX&uid=3']), 1, 'uid', true)).toBe('k0');
  });

  it('finds what was shown before, one step at a time', () => {
    const urls = ['/en/wiki/?path=home', '/en/contacts/?uid=acme', '/en/contacts/?contact=ada', '/en/contacts/?contact=ada'];
    const entries = urls.map((url, i) => ({ key: `k${i}`, url: 'https://c.example' + url }));
    expect(entryLast(entries, 3)).toBe('k1');
    expect(entryLast(entries, 1)).toBe('k0');
    expect(entryLast(entries, 0)).toBeNull();
    expect(entryLast([{ key: 'k0', url: 'https://c.example/en/' }, entries[1]!], 1)).toBeNull();
  });

  it('finds the page a wiki page was opened from, past the wiki pages followed since', () => {
    const outside = (...urls: string[]) =>
      entryOutside(urls.map((url, i) => ({ key: `k${i}`, url: 'https://c.example' + url })), urls.length - 1, ['path', 'id']);
    expect(outside('/en/contacts/?contact=ada', '/en/wiki/?path=a', '/en/wiki/?space=s&path=b')).toBe('k0');
    // from the wiki's own list, or from nowhere
    expect(outside('/en/contacts/', '/en/wiki/', '/en/wiki/?path=a')).toBeNull();
    expect(outside('/en/wiki/?path=a')).toBeNull();
    expect(outside('/en/?next=%2Fen%2Fwiki%2F', '/en/wiki/?path=a')).toBeNull();
  });

  it('drops the parameter for a replace', () => {
    expect(without('https://c.example/en/mail/?a=1&m=INBOX&uid=3', 'uid')).toBe('?a=1&m=INBOX');
  });

  it('answers none when this entry does not show it', () => {
    expect(entryBefore(at(['?a=1&m=INBOX', '?a=1&m=INBOX']), 1, 'uid')).toBeNull();
  });
});
