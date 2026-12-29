import subjects from './page-icons.json';
import { leadingEmoji, pageTitle } from './page-title.ts';

/** What stands beside a wiki page: the emoji its title begins with, else an icon for what the title is about (lucide's
 *  name), else the title's first letter. `title` is the title without that emoji. */
export interface PageMark {
  emoji: string | null;
  icon: string | null;
  letter: string | null;
  title: string;
}

// The Android app has the same rule (android/core, PageMark.kt) over the same words (page-icons.json, copied there by
// `npm run build:app-icons`): change both; page-icons.cases.json is checked against both.
//
// The words of a subject, small letters: `x` the word itself, `x*` words that begin with it, `*x` words that end with
// it. The first subject that has a word of the title counts, so the narrower ones come first (`kindergarten` before
// `garten`), and an ending must not be one of other words (`*spiele` is in `Beispiele`).
const EXACT = new Map<string, number>();
const STARTS: [string, number][] = [];
const ENDS: [string, number][] = [];
subjects.forEach(({ words }, i) => {
  for (const w of words.split(' ')) {
    if (w.startsWith('*')) ENDS.push([w.slice(1), i]);
    else if (w.endsWith('*')) STARTS.push([w.slice(0, -1), i]);
    else EXACT.set(w, i);
  }
});

export function pageMark(text: string | null | undefined): PageMark {
  const title = (text ?? '').trim();
  const emoji = leadingEmoji(title);
  if (emoji) return { emoji, icon: null, letter: null, title: pageTitle(title) };
  let best = subjects.length;
  for (const word of title.normalize('NFC').toLowerCase().split(/[^\p{L}]+/u)) {
    if (!word) continue;
    best = Math.min(best, EXACT.get(word) ?? best);
    for (const [w, i] of STARTS) if (i < best && word.startsWith(w)) best = i;
    for (const [w, i] of ENDS) if (i < best && word.endsWith(w)) best = i;
  }
  const letter = best < subjects.length ? null : /[\p{L}\p{N}]/u.exec(title.normalize('NFC'))?.[0].toUpperCase() ?? null;
  return { emoji: null, icon: subjects[best]?.icon ?? (letter ? null : 'book-open'), letter, title };
}
