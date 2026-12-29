import { expect, test } from 'vitest';
import { parseMailto } from './launch.ts';

test('mailto links: recipients, subject and body', () => {
  expect(parseMailto('mailto:alice@example.com')).toEqual({ to: 'alice@example.com', cc: '', bcc: '', subject: '', body: '' });
  expect(parseMailto('MAILTO:a@x.example,b@x.example?cc=c@x.example&bcc=d@x.example&subject=Hi%20there&body=Line%201%0D%0ALine+2&to=e@x.example'))
    .toEqual({ to: 'a@x.example, b@x.example, e@x.example', cc: 'c@x.example', bcc: 'd@x.example', subject: 'Hi there', body: 'Line 1\nLine+2' });
  expect(parseMailto('mailto:?subject=%E2%82%AC')).toEqual({ to: '', cc: '', bcc: '', subject: '€', body: '' });
  expect(parseMailto('mailto:bad%ZZ@x.example')?.to).toBe('bad%ZZ@x.example');
  expect(parseMailto('https://example.com')).toBeNull();
  expect(parseMailto(null)).toBeNull();
});
