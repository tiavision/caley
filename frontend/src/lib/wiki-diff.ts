// What changed between two versions of a wiki page, as one text to read: the newer version with what was taken out of
// the older one left in, each marked (<wiki-history>). Done in the browser over the parsed Markdown, so it works for
// encrypted wikis as well. Loaded when a comparison is first shown (`wiki.compared`).
//
// Blocks (and a list's items, a table's rows) are matched first, then the words of those that changed. The result is an
// ordinary tree for <md-doc>; what is marked is a node of a kind that has a slot there: a text, code or formula in a line
// as `inlineCode`, a picture or a code block as itself, with `changed` (`wikiMark` in wiki.ts reads it).
import { diffArrays } from 'diff';
import { text as textOf } from '@tiaforge-ui/sinter-markdown';
import type { Block, Inline, ListItem, Root, Table, TableRow } from '@tiaforge-ui/sinter-markdown';
import type { WikiChanged, WikiCodeLine, WikiMarked, WikiPiece, WikiPart } from './wiki.ts';

type Cell = TableRow['children'][number];
type Kind = 'added' | 'removed';

/** Unchanged blocks shown around a change. */
const CONTEXT = 1;
/** After this long (ms) a comparison no longer looks for the smallest difference. */
const TIMEOUT = 300;
/** How much two blocks must have in common to be one that was edited. */
const ALIKE = 0.4;
/** Above this many possible pairs, blocks are matched in order. */
const MAX_PAIRS = 2500;

// ── Matching ───────────────────────────────────────────────────────────────────────────────────────────────

/** Two lists in step: what is in both, and in between what only one of them has. */
function inStep<T>(before: readonly T[], after: readonly T[], key: (t: T) => string): { same?: [T, T]; gone: T[]; come: T[] }[] {
  const a = before.map(key), b = after.map(key);
  const parts = diffArrays(a, b, { timeout: TIMEOUT }) ?? [{ value: a, removed: true, added: false }, { value: b, removed: false, added: true }];
  const out: { same?: [T, T]; gone: T[]; come: T[] }[] = [];
  let i = 0, j = 0;
  for (const p of parts) {
    const n = p.value.length;
    if (!p.added && !p.removed) {
      for (let k = 0; k < n; k++) out.push({ same: [before[i++]!, after[j++]!], gone: [], come: [] });
      continue;
    }
    let last = out.at(-1);
    if (!last || last.same) out.push(last = { gone: [], come: [] });
    if (p.removed) for (let k = 0; k < n; k++) last.gone.push(before[i++]!);
    else for (let k = 0; k < n; k++) last.come.push(after[j++]!);
  }
  return out;
}

/** What a text is made of: words, white space, and single characters (of scripts without spaces, too). */
const wordsOf = (s: string): string[] =>
  s.match(/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]|(?:(?![\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}])[\p{L}\p{M}\p{N}_])+|\s+|[^]/gu) ?? [];

/** How much two texts have in common, 0 to 1: the words both have, whatever their order. */
function alike(a: string, b: string): number {
  if (a === b) return 1;
  const count = new Map<string, number>();
  const real = (s: string) => wordsOf(s).filter((w) => /[\p{L}\p{N}]/u.test(w));
  const x = real(a), y = real(b);
  if (!x.length || !y.length) return 0;
  for (const w of x) count.set(w, (count.get(w) ?? 0) + 1);
  let both = 0;
  for (const w of y) {
    const n = count.get(w) ?? 0;
    if (n) { both++; count.set(w, n - 1); }
  }
  return (2 * both) / (x.length + y.length);
}

/** Pairs of what went and what came that are one thing edited, in order; the rest alone. */
function paired<T>(gone: readonly T[], come: readonly T[], score: (a: T, b: T) => number): [T | null, T | null][] {
  const n = gone.length, k = come.length;
  const out: [T | null, T | null][] = [];
  if (!n || !k || n * k > MAX_PAIRS) {
    // (one long text in place of another: compared in order, as far as both go)
    for (let i = 0; i < Math.max(n, k); i++) {
      const a = gone[i] ?? null, b = come[i] ?? null;
      if (a && b && score(a, b) < ALIKE) out.push([a, null], [null, b]);
      else out.push([a, b]);
    }
    return out;
  }
  const scores = gone.map((a) => come.map((b) => { const s = score(a, b); return s >= ALIKE ? s : 0; }));
  // best[i][j]: the most that gone[i..] and come[j..] can have in common
  const best = Array.from({ length: n + 1 }, () => new Array<number>(k + 1).fill(0));
  for (let i = n - 1; i >= 0; i--)
    for (let j = k - 1; j >= 0; j--)
      best[i]![j] = Math.max(best[i + 1]![j]!, best[i]![j + 1]!, scores[i]![j]! ? scores[i]![j]! + best[i + 1]![j + 1]! : 0);
  let i = 0, j = 0;
  while (i < n || j < k) {
    if (i < n && j < k && scores[i]![j]! && best[i]![j] === scores[i]![j]! + best[i + 1]![j + 1]!) out.push([gone[i++]!, come[j++]!]);
    else if (i < n && (j === k || best[i]![j] === best[i + 1]![j])) out.push([gone[i++]!, null]);
    else out.push([null, come[j++]!]);
  }
  return out;
}

// ── Text in a line ─────────────────────────────────────────────────────────────────────────────────────────

type Wrapper = Exclude<Inline, { type: 'text' | 'inlineCode' | 'break' | 'image' }>;
/** A word, or what is one piece (code, a picture, a break), and what it is in: bold, a link. */
interface Leaf { node: Inline; within: Wrapper[]; key: string }

const shellKey = (w: Wrapper) => (w.type === 'link' ? `link ${w.url} ${w.title ?? ''}` : w.type);

function leaves(nodes: readonly Inline[], within: Wrapper[] = [], out: Leaf[] = []): Leaf[] {
  const at = within.map(shellKey).join('\n');
  for (const n of nodes) {
    if (n.type === 'text') for (const w of wordsOf(n.value)) out.push({ node: { type: 'text', value: w }, within, key: `${w}\0${at}` });
    else if ('children' in n) leaves(n.children, [...within, n], out);
    else out.push({ node: n, within, key: `${JSON.stringify(n)}\0${at}` });
  }
  return out;
}

const isSpace = (l: Leaf) => l.node.type === 'text' && !l.node.value.trim();

/** A node as marked; a break has no look of its own. */
function marked(n: Inline, changed: Kind): Inline {
  if (n.type === 'text') return { type: 'inlineCode', value: n.value, as: 'text', changed } as WikiMarked as Inline;
  if (n.type === 'break') return { type: 'inlineCode', value: '↵\n', as: 'text', changed } as WikiMarked as Inline;
  return { ...n, changed } as Inline;
}

/** Leaves back into a tree: neighbours in the same link or bold are in one. */
function grown(list: readonly { leaf: Leaf; changed: Kind | null }[]): Inline[] {
  const out: Inline[] = [];
  const open: { shell: Wrapper; key: string; children: Inline[] }[] = [];
  for (const { leaf, changed } of list) {
    let same = 0;
    while (same < open.length && same < leaf.within.length && open[same]!.key === shellKey(leaf.within[same]!)) same++;
    open.length = same;
    for (const w of leaf.within.slice(same)) {
      const children: Inline[] = [];
      (open.at(-1)?.children ?? out).push({ ...w, children } as Inline);
      open.push({ shell: w, key: shellKey(w), children });
    }
    const into = open.at(-1)?.children ?? out;
    const node = changed ? marked(leaf.node, changed) : leaf.node;
    const last = into.at(-1) as WikiMarked | undefined;
    const now = node as WikiMarked;
    const joins = last && ((node.type === 'text' && last.type === 'text') || (now.as === 'text' && last.as === 'text' && now.changed === last.changed));
    if (joins) into[into.length - 1] = { ...last, value: last.value + now.value } as Inline;
    else into.push(node);
  }
  return out;
}

function wholeInline(nodes: readonly Inline[], changed: Kind): Inline[] {
  return grown(leaves(nodes).map((leaf) => ({ leaf, changed })));
}

function inlineOf(before: readonly Inline[], after: readonly Inline[]): Inline[] {
  const steps = inStep(leaves(before), leaves(after), (l) => l.key);
  // a space between two changed words belongs to them: "old words" → "new ones" is one change, not two
  const runs: { same: boolean; gone: Leaf[]; come: Leaf[] }[] = [];
  steps.forEach((s, i) => {
    if (s.same && !(isSpace(s.same[1]) && steps[i - 1] && !steps[i - 1]!.same && steps[i + 1] && !steps[i + 1]!.same))
      return void runs.push({ same: true, gone: [], come: [s.same[1]] });
    const gone = s.same ? [s.same[0]] : s.gone, come = s.same ? [s.same[1]] : s.come;
    const last = runs.at(-1);
    if (last && !last.same) { last.gone.push(...gone); last.come.push(...come); }
    else runs.push({ same: false, gone: [...gone], come: [...come] });
  });
  return grown(runs.flatMap((r) => {
    // (a space both end with stays as it is)
    const end = !r.same && r.gone.length && r.come.length && isSpace(r.come.at(-1)!) && r.gone.at(-1)!.key === r.come.at(-1)!.key ? r.come.at(-1)! : null;
    return end ? [{ ...r, gone: r.gone.slice(0, -1), come: r.come.slice(0, -1) }, { same: true, gone: [], come: [end] }] : [r];
  }).flatMap((r) =>
    r.same ? r.come.map((leaf) => ({ leaf, changed: null }))
      : [...r.gone.map((leaf) => ({ leaf, changed: 'removed' as const })), ...r.come.map((leaf) => ({ leaf, changed: 'added' as const }))]));
}

// ── Blocks ─────────────────────────────────────────────────────────────────────────────────────────────────

/** What makes two blocks the same: everything but a heading's anchor, which depends on the headings before it. */
const keyOf = (b: unknown): string => JSON.stringify(b, (k, v) => (k === 'slug' ? undefined : v));

/** A word that says what a line cannot show (an item ticked). */
const said = (value: string): Inline => ({ type: 'inlineCode', value, as: 'note', changed: 'added' }) as WikiMarked as Inline;

function wholeBlock(b: Block, changed: Kind): Block {
  switch (b.type) {
    case 'paragraph': case 'heading': return { ...b, children: wholeInline(b.children, changed) };
    case 'blockquote': return { ...b, children: b.children.map((c) => wholeBlock(c, changed)) };
    case 'details': return { ...b, summary: wholeInline(b.summary, changed), children: b.children.map((c) => wholeBlock(c, changed)) };
    case 'list': return { ...b, children: b.children.map((i) => wholeItem(i, changed)) };
    case 'table': return { ...b, children: b.children.map((r) => wholeRow(r, changed)) };
    case 'code': return { ...b, changed } as Block;
    case 'thematicBreak': return { type: 'paragraph', children: [marked({ type: 'text', value: '———' }, changed)] };
  }
}
const wholeItem = (i: ListItem, changed: Kind): ListItem => ({ ...i, children: i.children.map((c) => wholeBlock(c, changed)) });
const wholeCell = (c: Cell, changed: Kind): Cell => ({ ...c, children: wholeInline(c.children, changed) });
const wholeRow = (r: TableRow, changed: Kind): TableRow => ({ ...r, children: r.children.map((c) => wholeCell(c, changed)) });

const sameKind = (a: Block, b: Block): boolean =>
  a.type === b.type && (a.type !== 'heading' || a.depth === (b as typeof a).depth) && (a.type !== 'list' || a.ordered === (b as typeof a).ordered)
  && (a.type !== 'code' || a.lang === (b as typeof a).lang);

/** Whether two blocks are one edited. Lists, tables and code are, sooner than lines: what is in them is compared itself. */
function blocksAlike(a: Block, b: Block): number {
  if (!sameKind(a, b)) return 0;
  const s = alike(textOf(a), textOf(b));
  return a.type === 'list' || a.type === 'table' || a.type === 'code' ? (s > 0.15 ? Math.max(s, ALIKE) : 0) : s;
}

interface Words { ticked: string; unticked: string }

/** One line of a list of blocks, items or rows as the comparison shows it. */
interface Shown<T> { now: T; same: boolean }

function listOf<T>(before: readonly T[], after: readonly T[], score: (a: T, b: T) => number, whole: (t: T, c: Kind) => T, edited: (a: T, b: T) => T): Shown<T>[] {
  return inStep(before, after, keyOf).flatMap((s): Shown<T>[] =>
    s.same ? [{ now: s.same[1], same: true }]
      : paired(s.gone, s.come, score).map(([a, b]) => ({ now: a && b ? edited(a, b) : a ? whole(a, 'removed') : whole(b!, 'added'), same: false })));
}

const blocksOf = (before: readonly Block[], after: readonly Block[], words: Words): Shown<Block>[] =>
  listOf(before, after, blocksAlike, wholeBlock, (a, b) => editedBlock(a, b, words));

function itemsOf(before: readonly ListItem[], after: readonly ListItem[], words: Words): Shown<ListItem>[] {
  // (an item by its own line: the lists below it may have changed entirely)
  const line = (i: ListItem) => textOf(i.children.slice(0, 1));
  return listOf(before, after, (a, b) => Math.max(alike(line(a), line(b)), alike(textOf(a), textOf(b))), wholeItem, (a, b) => {
    const children = blocksOf(a.children, b.children, words).map((s) => s.now);
    if (a.checked === b.checked || b.checked === null) return { ...b, children };
    const note = said(b.checked ? words.ticked : words.unticked);
    const first = children[0];
    if (first?.type === 'paragraph') children[0] = { ...first, children: [...first.children, { type: 'text', value: ' ' }, note] };
    else children.unshift({ type: 'paragraph', children: [note] });
    return { ...b, children };
  });
}

/** A table with the columns of both: those of the same heading are one. */
function tableOf(a: Table, b: Table): Table {
  const heads = (t: Table) => (t.children[0]?.children ?? []).map((c, at) => ({ at, text: textOf(c) }));
  const columns = inStep(heads(a), heads(b), (h) => h.text).flatMap((s): [number | null, number | null][] =>
    s.same ? [[s.same[0].at, s.same[1].at]]
      // (as many gone as come: headings that were renamed)
      : s.gone.length === s.come.length ? s.gone.map((g, i) => [g.at, s.come[i]!.at])
        : [...s.gone.map((g): [number, null] => [g.at, null]), ...s.come.map((c): [null, number] => [null, c.at])]);
  const empty: Cell = { type: 'tableCell', children: [] };
  // a row of one version, in the columns of both
  const wide = (r: TableRow, side: 0 | 1): TableRow => ({ ...r, children: columns.map((c) => (c[side] === null ? empty : r.children[c[side]] ?? empty)) });
  const both = (x: TableRow, y: TableRow): TableRow => ({
    ...y,
    children: columns.map(([i, j]) => {
      const from = i === null ? null : x.children[i] ?? empty, to = j === null ? null : y.children[j] ?? empty;
      return from && to ? { ...to, children: inlineOf(from.children, to.children) } : from ? wholeCell(from, 'removed') : wholeCell(to ?? empty, 'added');
    }),
  });
  const [x, ...xs] = a.children, [y, ...ys] = b.children;
  // rows are matched by what stands in the columns both have
  const shared = columns.filter((c) => c[0] !== null && c[1] !== null);
  const row = (r: TableRow, side: 0 | 1) => ({ r, side, key: keyOf(shared.map((c) => r.children[c[side]!]?.children)), text: shared.map((c) => textOf(r.children[c[side]!])).join(' ') });
  const rows = inStep(xs.map((r) => row(r, 0)), ys.map((r) => row(r, 1)), (r) => r.key).flatMap((s) =>
    (s.same ? [s.same] : paired(s.gone, s.come, (p, q) => alike(p.text, q.text))).map(([p, q]) =>
      p && q ? both(p.r, q.r) : p ? wholeRow(wide(p.r, 0), 'removed') : wholeRow(wide(q!.r, 1), 'added')));
  return { ...b, align: columns.map(([i, j]) => (j !== null ? b.align[j] : a.align[i!]) ?? null), children: [...(x && y ? [both(x, y)] : []), ...rows] };
}

/** The lines of a code block, a changed one before and after with the words marked. */
function codeLines(before: string, after: string): WikiCodeLine[] {
  const plain = (text: string): WikiPiece[] => [{ text, hit: false }];
  return inStep(before.split('\n'), after.split('\n'), (l) => l).flatMap((s): WikiCodeLine[] => {
    if (s.same) return [{ changed: null, parts: plain(s.same[1]) }];
    return paired(s.gone, s.come, alike).flatMap(([a, b]): WikiCodeLine[] => {
      if (a === null || b === null) return [{ changed: a === null ? 'added' : 'removed', parts: plain((a ?? b)!) }];
      const words = inStep(wordsOf(a), wordsOf(b), (w) => w);
      const side = (of: 0 | 1): WikiPiece[] => words.map((w) => ({ text: w.same ? w.same[of] : (of ? w.come : w.gone).join(''), hit: !w.same })).filter((p) => p.text);
      return [{ changed: 'removed', parts: side(0) }, { changed: 'added', parts: side(1) }];
    });
  });
}

function editedBlock(a: Block, b: Block, words: Words): Block {
  if ((a.type === 'paragraph' && b.type === 'paragraph') || (a.type === 'heading' && b.type === 'heading')) return { ...b, children: inlineOf(a.children, b.children) };
  if (a.type === 'blockquote' && b.type === 'blockquote') return { ...b, children: blocksOf(a.children, b.children, words).map((s) => s.now) };
  if (a.type === 'details' && b.type === 'details') return { ...b, summary: inlineOf(a.summary, b.summary), children: blocksOf(a.children, b.children, words).map((s) => s.now) };
  if (a.type === 'list' && b.type === 'list') return { ...b, children: itemsOf(a.children, b.children, words).map((s) => s.now) };
  if (a.type === 'table' && b.type === 'table') return tableOf(a, b);
  if (a.type === 'code' && b.type === 'code') return { ...b, lines: codeLines(a.value, b.value) } as Block;
  return b;
}

// ── A page ─────────────────────────────────────────────────────────────────────────────────────────────────

/** The top blocks of both, a list as one of its items each, so that the unchanged part of a long one can be folded too. */
function units(before: Root, after: Root, words: Words): (Shown<Block> & { list?: number })[] {
  let lists = 0;
  return inStep(before.children, after.children, keyOf).flatMap((s): (Shown<Block> & { list?: number })[] => {
    if (s.same) return [{ now: s.same[1], same: true }];
    return paired(s.gone, s.come, blocksAlike).flatMap(([a, b]) => {
      if (a?.type === 'list' && b?.type === 'list') {
        const list = ++lists;
        let n = b.start ?? 1;
        return itemsOf(a.children, b.children, words).map(({ now, same }) => ({ now: { ...b, start: b.ordered ? n++ : null, children: [now] }, same, list }));
      }
      return [{ now: a && b ? editedBlock(a, b, words) : a ? wholeBlock(a, 'removed') : wholeBlock(b!, 'added'), same: false }];
    });
  });
}

/** What changed from one version's text to another's, in parts: what is far from any change is a part `folded`. */
function partsOf(before: Root, after: Root, words: Words): WikiPart[] {
  const all = units(before, after, words);
  if (all.every((u) => u.same)) return [];
  const near = all.map((_, i) => all.slice(Math.max(0, i - CONTEXT), i + CONTEXT + 1).some((u) => !u.same));
  // (one block alone is shown sooner than folded)
  near.forEach((n, i) => { if (!n && near[i - 1] !== false && near[i + 1] !== false) near[i] = true; });
  const parts: WikiPart[] = [];
  let heads = 0, list: number | undefined;
  all.forEach((u, i) => {
    let part = parts.at(-1);
    if (!part || part.folded === near[i]) {
      parts.push(part = { key: parts.length, folded: !near[i], doc: { type: 'root', children: [] } });
      list = undefined;
    }
    const into = part.doc.children, last = into.at(-1);
    if (u.list && u.list === list && last?.type === 'list' && u.now.type === 'list') last.children.push(...u.now.children);
    // (anchors of their own: the page behind the dialog has the headings' too)
    else into.push(u.now.type === 'heading' ? { ...u.now, slug: `changed-${heads++}` } : u.now);
    list = u.list;
  });
  return parts;
}

/** A text of one line (a title), in pieces. */
function lineOf(before: string, after: string): WikiChanged['title'] {
  if (alike(before, after) < ALIKE) return [{ text: before, changed: 'removed' as const }, { text: after, changed: 'added' as const }].filter((p) => p.text);
  const line = (value: string): Inline[] => [{ type: 'text', value }];
  return inlineOf(line(before), line(after)).map((n) => ({ text: (n as WikiMarked).value, changed: (n as WikiMarked).changed ?? null }));
}

/** What changed from one version of a page to another. `words`: how a ticked item is said. */
export function changedBetween(before: { title: string; body: Root; stage: string | null }, after: typeof before, words: Words): Pick<WikiChanged, 'title' | 'stage' | 'parts' | 'nothing'> {
  const parts = partsOf(before.body, after.body, words);
  const stage = before.stage === after.stage ? null : { from: before.stage, to: after.stage };
  return {
    title: before.title === after.title ? [{ text: after.title, changed: null }] : lineOf(before.title, after.title),
    stage, parts, nothing: !parts.length && !stage && before.title === after.title,
  };
}
