// The search in an encrypted wiki, done in the browser (sealed-wiki.ts has the texts): a page is found by what it says
// literally, parts of words included, with accents and case aside, and, where the server names a language (`SEARCH_MODE`),
// by other forms of a word (Snowball's stems, as the other wikis' index has them).
import type { WikiHit } from './wiki.ts';

/** A word's stem, folded. */
export type Stem = (word: string) => string;

const stemmers: Record<string, () => Promise<{ default: new () => { stem(word: string): string } }>> = {
  arabic: () => import('./snowball/arabic.js'),
  danish: () => import('./snowball/danish.js'),
  dutch: () => import('./snowball/dutch.js'),
  english: () => import('./snowball/english.js'),
  finnish: () => import('./snowball/finnish.js'),
  french: () => import('./snowball/french.js'),
  german: () => import('./snowball/german.js'),
  greek: () => import('./snowball/greek.js'),
  hungarian: () => import('./snowball/hungarian.js'),
  italian: () => import('./snowball/italian.js'),
  norwegian: () => import('./snowball/norwegian.js'),
  portuguese: () => import('./snowball/portuguese.js'),
  romanian: () => import('./snowball/romanian.js'),
  russian: () => import('./snowball/russian.js'),
  spanish: () => import('./snowball/spanish.js'),
  swedish: () => import('./snowball/swedish.js'),
  tamil: () => import('./snowball/tamil.js'),
  turkish: () => import('./snowball/turkish.js'),
};

/** The stems of `language` (lower case); null for one there are no rules for, or none. */
export async function stemsOf(language: string | null): Promise<Stem | null> {
  const load = language && Object.hasOwn(stemmers, language) ? stemmers[language] : null;
  if (!load) return null;
  const stemmer = new (await load()).default(), known = new Map<string, string>();
  return (word) => {
    let stem = known.get(word);
    if (stem === undefined) known.set(word, stem = fold(stemmer.stem(word.normalize('NFC').toLowerCase())));
    return stem;
  };
}

const ALIKE: Record<string, string> = { ß: 'ss', ø: 'o', ł: 'l', ς: 'σ' };

/** `text` as it is compared: lower case, without accents. */
export const fold = (text: string): string =>
  text.toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]+/g, '').normalize('NFC').replace(/[ßøłς]/g, (c) => ALIKE[c]!);

const WORD = /[\p{L}\p{M}\p{N}]+/gu;
const LETTER = /[\p{L}\p{M}\p{N}]/u;

/** The words of a search. */
export const searchWords = (q: string): string[] => q.split(/\s+/).filter((w) => fold(w));

/** A page's text, made ready once for all searches. */
export interface Searchable {
  /** the title, and the text as it reads (no Markdown) */
  title: string; text: string;
  /** both, folded */
  lowTitle: string; low: string;
  /** how often each stem is in them; only with a language */
  stems: ReadonlyMap<string, number> | null;
  titleStems: ReadonlySet<string> | null;
}

export function searchable(title: string, text: string, stem: Stem | null): Searchable {
  const of = (s: string) => (s.match(WORD) ?? []).map(stem!);
  let stems: Map<string, number> | null = null;
  const inTitle = stem ? of(title) : [];
  if (stem) {
    stems = new Map();
    for (const s of [...inTitle, ...of(text)]) stems.set(s, (stems.get(s) ?? 0) + 1);
  }
  return { title, text, lowTitle: fold(title), low: fold(`${title}\n${text}`), stems, titleStems: stem && new Set(inTitle) };
}

/** A word looked for: as it is written, and the stems of what it is made of. */
interface Wanted { low: string; stems: string[] }

/** Whether a word of stem `has` is a form of the wanted one, or is made with it: `Lehrer` and `Lehrerinnen`, `Rechnung` and
 *  `Rechnungsnummer` (as the other wikis' search), `Häuser` and `Krankenhaus`. */
const related = (has: string, wanted: string): boolean => has.startsWith(wanted) || (wanted.length > 3 && has.endsWith(wanted));

/** How well a word is there: itself 4, as part of another 3, in another form 2, only in a word made with it 1, not 0; and how often. */
function found(w: Wanted, low: string, stems: ReadonlyMap<string, number> | null): { how: number; times: number } {
  let times = 0, whole = false;
  for (let at = low.indexOf(w.low); at >= 0; at = low.indexOf(w.low, at + w.low.length)) {
    times++;
    whole ||= !LETTER.test(low[at - 1] ?? ' ') && !LETTER.test(low[at + w.low.length] ?? ' ');
  }
  if (times || !stems || !w.stems.length) return { how: whole ? 4 : times ? 3 : 0, times };
  const each = w.stems.map((s) => stems.get(s) ?? 0);
  if (each.every(Boolean)) return { how: 2, times: Math.min(...each) };
  const around = w.stems.map((s) => {
    let n = 0;
    for (const [has, count] of stems) if (related(has, s)) n += count;
    return n;
  });
  return around.every(Boolean) ? { how: 1, times: Math.min(...around) } : { how: 0, times: 0 };
}

/** What `q` looks for. */
export function wanted(q: string, stem: Stem | null): Wanted[] {
  return searchWords(q).map((w) => ({ low: fold(w), stems: stem ? (w.match(WORD) ?? []).map(stem).filter(Boolean) : [] }));
}

/** How a page is placed among the hits; null when it does not hold every word. */
export interface Rank { title: boolean; how: number; times: number }

export function rank(page: Searchable, words: readonly Wanted[]): Rank | null {
  let how = 4, times = 0, title = true;
  for (const w of words) {
    const here = found(w, page.low, page.stems);
    if (!here.how) return null;
    how = Math.min(how, here.how);
    times += here.times;
    title &&= page.lowTitle.includes(w.low) || (!!w.stems.length && w.stems.every((s) => !!page.titleStems?.has(s)));
  }
  return { title, how, times };
}

/** Those with every word in the title first, then the words themselves before other forms of them, then the more often the
 *  earlier. */
export const byRank = (a: Rank, b: Rank): number => Number(b.title) - Number(a.title) || b.how - a.how || b.times - a.times;

type Parts = NonNullable<WikiHit['snippet']>['parts'];

/** Where the words stand in `line`, in order and apart from each other. */
function places(line: string, words: readonly Wanted[], stem: Stem | null): { from: number; to: number }[] {
  // (folded, a character can be longer or none: `at` has the place in the line of each of `low`'s, and its end)
  let low = '';
  const at: number[] = [], end: number[] = [];
  for (let i = 0; i < line.length;) {
    const c = String.fromCodePoint(line.codePointAt(i)!), f = fold(c);
    for (let k = 0; k < f.length; k++) { at.push(i); end.push(i + c.length); }
    // (an accent of its own belongs to the letter before it)
    if (!f && end.length) end[end.length - 1] = i + c.length;
    low += f;
    i += c.length;
  }
  const all: { from: number; to: number }[] = [];
  for (const w of words) {
    const before = all.length;
    for (let i = low.indexOf(w.low); i >= 0; i = low.indexOf(w.low, i + w.low.length)) all.push({ from: at[i]!, to: end[i + w.low.length - 1]! });
    if (all.length > before || !stem || !w.stems.length) continue;
    for (const word of line.matchAll(WORD)) {
      const has = stem(word[0]);
      if (w.stems.some((s) => related(has, s))) all.push({ from: word.index, to: word.index + word[0].length });
    }
  }
  all.sort((a, b) => a.from - b.from || b.to - a.to);
  let last = 0;
  return all.filter((p) => p.from >= last && ((last = p.to), true));
}

/** Where `words` stand in `text`, as a search result shows it: a piece of the text around the first of them, in parts. */
export function snippet(text: string, words: readonly Wanted[], stem: Stem | null): Parts {
  const AROUND = 60, LENGTH = 180;
  const line = text.normalize('NFC').replace(/\s+/g, ' ').trim(), hits = places(line, words, stem);
  if (!hits.length) return line ? [{ text: line.slice(0, LENGTH) + (line.length > LENGTH ? '…' : ''), hit: false }] : [];
  const first = hits[0]!.from;
  const from = first > AROUND ? Math.max(0, line.lastIndexOf(' ', first - AROUND) + 1) : 0;
  const to = Math.min(line.length, from + LENGTH);
  const parts: Parts = from ? [{ text: '…', hit: false }] : [];
  let at = from;
  for (const h of hits) {
    if (h.from >= to) break;
    if (h.from > at) parts.push({ text: line.slice(at, h.from), hit: false });
    parts.push({ text: line.slice(h.from, h.to), hit: true });
    at = h.to;
  }
  if (at < to) parts.push({ text: line.slice(at, to), hit: false });
  return to < line.length ? [...parts, { text: '…', hit: false }] : parts;
}
