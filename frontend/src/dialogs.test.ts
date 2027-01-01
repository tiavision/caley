// Dialogs in which something is written or chosen stay open on a click beside them (`closedby="closerequest"`: Escape,
// Back and their buttons close them); `closedby="any"` is for those that only show or confirm something.
import { expect, it } from 'vitest';

const pages = import.meta.glob<string>(['./components/*.html', '../*/index.html', '!../dist/**', '!../node_modules/**'], { query: '?raw', import: 'default', eager: true });
/** dialogs with a field whose loss costs nothing: a search, a pick, how something is shown, a switch that saves at once */
const NOTHING_LOST = ['email-origins', 'wiki-link', 'note-link', 'wiki-file', 'wiki-public', 'email-unread-counts', 'email-key-import', 'wiki-history'];

it('no dialog with something to fill in closes by a click outside', () => {
  const closing: string[] = [];
  let seen = 0;
  for (const html of Object.values(pages)) {
    for (const [dialog, id] of html.replace(/<!--[^]*?-->/g, '').matchAll(/<dialog id="([^"]+)"[^]*?<\/dialog>/g)) {
      seen++;
      if (/<(input|select|textarea|note-editor|rt-visual|agent-access)\b/.test(dialog)
          && !/closedby="closerequest"/.test(dialog) && !NOTHING_LOST.includes(id!)) closing.push(id!);
    }
  }
  expect(seen).toBeGreaterThan(40);
  expect(closing).toEqual([]);
});
