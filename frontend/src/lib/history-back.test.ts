import { describe, expect, it } from 'vitest';
import { entryBefore, without } from './history-back.ts';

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

  it('drops the parameter for a replace', () => {
    expect(without('https://c.example/en/mail/?a=1&m=INBOX&uid=3', 'uid')).toBe('?a=1&m=INBOX');
  });

  it('answers none when this entry does not show it', () => {
    expect(entryBefore(at(['?a=1&m=INBOX', '?a=1&m=INBOX']), 1, 'uid')).toBeNull();
  });
});
