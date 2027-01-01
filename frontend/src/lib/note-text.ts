// The notes of a task and the description of an event: Markdown, in a field other apps show as plain text. So a line that
// ends is a line that ends (Markdown would join it with the next), and is stored as nothing but that. This module needs the
// Markdown parser: <note-text> and <note-editor> load it with `import()`, and only for a text that has something to show.
import { parse, type Root } from '@tiaforge-ui/sinter-markdown';
import { pagePath } from './locale-path.ts';
import { ownLink } from './note-links.ts';
import { tokenize, type Token } from '@tiaforge-ui/sinter-markdown/parser';

// ── The editor's text ─────────────────────────────────────────────────────────

/** The note as the editor's Markdown, in which a line's end is written as a break (`\`), else shown as a space. */
export const noteForEditor = (note: string): string => rewritten(note, (line) => (/\\$| {2}$/.test(line) ? line : `${line}\\`));

/** The editor's Markdown as it is stored: its line breaks as the ends of lines. */
export const noteFromEditor = (text: string): string => rewritten(text, (line) => line.replace(/\\$/, ''));

/** `source` with `end` applied to every line that another line of the same paragraph follows; code and the like stay. */
function rewritten(source: string, end: (line: string) => string): string {
  if (!source.includes('\n')) return source;
  const lines = source.split('\n'), tokens = tokenize(source);
  const starts = tokens.flatMap((t, i) => (t.lines ? [i] : []));
  starts.forEach((from, n) => {
    const block = tokens.slice(from, starts[n + 1]), [first, last] = tokens[from]!.lines!;
    const before = lines.slice(first, last), after = [...before];
    let at = 0;
    for (const t of block) {
      const text = t.type === 'inline' ? t.content.split('\n').map((l) => l.trim()) : [];
      if (text.length < 2) continue;
      // (the parser says only where the outermost blocks are: the paragraph's lines are looked for in theirs)
      while (at + text.length <= before.length && !text.every((l, k) => before[at + k]!.trimEnd().endsWith(l))) at++;
      if (at + text.length > before.length) return;
      for (let k = 0; k < text.length - 1; k++) after[at + k] = end(before[at + k]!);
      at += text.length;
    }
    // a line's end that is none (in code of two lines) leaves the block as it is
    if (says(tokenize(after.join('\n'))) === says(tokenize(before.join('\n')))) lines.splice(first, after.length, ...after);
  });
  return lines.join('\n');
}

/** What tokens say, a line's end and a line break being the same. */
function says(tokens: readonly Token[]): string {
  const inline = (list: readonly Token[]) => list.map((t) => (t.type === 'softbreak' || t.type === 'hardbreak' ? '\n'
    : t.type === 'text' ? t.content : JSON.stringify([t.type, t.content, t.attrGet('href'), t.attrGet('src')]))).join('').replace(/ *\n */g, '\n');
  return JSON.stringify(tokens.map((t) => [t.type, t.tag, t.type === 'inline' ? inline(t.children ?? []) : t.content]));
}

// ── The text shown ────────────────────────────────────────────────────────────

interface Node { type: string; value?: string; url?: string; title?: string | null; children?: readonly Node[] }

const plain = (n: Node): string => n.value ?? (n.type === 'break' ? ' ' : (n.children ?? []).map(plain).join(''));

const host = (address: string) => /^(?:https?:\/\/)?(?:[^/?#\s]*@)?((?:[\p{L}\p{N}_-]+\.)+\p{L}{2,})(?=[:/?#\s]|$)/iu.exec(address)?.[1]?.toLowerCase().replace(/^www\./, '');

/** Links as a note may have them, whoever wrote it: to the web, a mail address or a phone number, and to a
 *  mail, an event, a task, a contact or a wiki page in this Caley ("Link to…"), nowhere else in it without its address in full;
 *  one that reads as another address than its own shows its own. */
function safe(n: Node): Node {
  const children = n.children?.map(safe);
  if (n.type !== 'link') return children ? { ...n, children } : n;
  const url = n.url ?? '', text = plain(n).trim();
  if (!/^(?:https?:\/\/|mailto:|tel:)/i.test(url)) return { type: 'text', value: text };
  // (in this tab, and by its words, whatever they look like: a mail's subject may begin with an address)
  const own = ownLink(url);
  if (own) return { type: 'link', url: pagePath(own.path), title: null, children };
  const says = host(text);
  if (/^https?:/i.test(url) && (says ? says !== host(url) : /^https?:\/\//i.test(text) && text !== url)) return { type: 'link', url, title: null, children: [{ type: 'text', value: url }] };
  return { ...n, title: text === url ? null : url.replace(/^(?:mailto|tel):/i, ''), children };
}

/** The note parsed, to be drawn: headings as bold lines, images as links (nothing is loaded), HTML as it is written. */
export function noteDoc(note: string): Root {
  return safe(parse(note, { headings: 'strong', images: 'link', html: 'text' }) as Node) as Root;
}
