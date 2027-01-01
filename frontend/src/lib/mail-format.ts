// What a mail is sent as: its Markdown (what the compose dialog's editor holds) as HTML and as plain text, and the
// original mail a reply or forward carries, as HTML that stands on its own. Pure. The actions load this module with
// `import()`, since the mail pages have no other use for the Markdown parser.
import { m } from '@tiaforge-ui/sinter/messages';
import { parse } from '@tiaforge-ui/sinter-markdown';
import type { Body, Element, Node, Style } from '@tiavision/sinter-mail';
import { noteForEditor } from './note-text.ts';
import { wikiImageSize } from './wiki.ts';

/** a node of the Markdown's tree, as far as it is read here */
interface Md {
  type: string;
  value?: string;
  url?: string;
  alt?: string | null;
  depth?: number;
  ordered?: boolean | null;
  start?: number | null;
  spread?: boolean | null;
  checked?: boolean | null;
  align?: (string | null)[];
  children?: readonly unknown[];
}

const kids = (n: Md) => (n.children ?? []) as readonly Md[];
const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

/** where a link leads for the one who gets the mail; null: nowhere (a link into Caley, a script) */
const target = (n: Md) => (/^(https?|mailto|tel):/i.test(n.url ?? '') ? n.url! : null);

/** a picture that is a part of the mail (src/lib/mail-pictures.ts); any other is only what it shows, in words */
type Pictures = ReadonlySet<string>;
const NONE: Pictures = new Set();
const cidOf = (n: Md, pictures: Pictures): string | null => { const cid = n.type === 'image' && /^cid:(.+)$/.exec(n.url ?? '')?.[1]; return cid && pictures.has(cid) ? cid : null; };

const plainOf = (n: Md): string => n.type === 'break' ? '\n' : n.type === 'image' ? n.alt ?? '' : n.value ?? kids(n).map(plainOf).join('');

/** a link that only says its own address, which mail programs make of the bare address */
const bare = (n: Md) => { const to = target(n), says = plainOf(n); return !to || says === to || `mailto:${says}` === to || `tel:${says}` === to || /^https?:\/\/(.*?)\/?$/.exec(to)?.[1] === says; };

// ── Plain text ────────────────────────────────────────────────────────────────

function textInline(n: Md, p: Pictures): string {
  if (cidOf(n, p)) return `[${wikiImageSize(n.alt ?? '').alt || m.mail_picture()}]`;
  if (n.type !== 'link') return n.children ? kids(n).map((k) => textInline(k, p)).join('') : plainOf(n);
  const says = kids(n).map((k) => textInline(k, p)).join('');
  return bare(n) ? says : `${says} (${target(n)!.replace(/^(mailto|tel):/i, '')})`;
}

function textBlock(n: Md, p: Pictures): string {
  switch (n.type) {
    case 'list': return kids(n).map((item, i) => {
      const mark = n.ordered ? `${(n.start ?? 1) + i}. ` : typeof item.checked === 'boolean' ? `[${item.checked ? 'x' : ' '}] ` : '- ';
      return mark + textBlocks(kids(item), p, '\n').replace(/\n(?=[^\n])/g, `\n${' '.repeat(mark.length)}`);
    }).join('\n');
    case 'blockquote': return textBlocks(kids(n), p).split('\n').map((l) => (l ? `> ${l}` : '>')).join('\n');
    case 'table': return kids(n).map((row) => kids(row).map((cell) => textInline(cell, p).replace(/\n/g, ' ')).join(' | ')).join('\n');
    case 'thematicBreak': return '---';
    default: return textInline(n, p);
  }
}

const textBlocks = (list: readonly Md[], p: Pictures, between = '\n\n'): string => list.map((n) => textBlock(n, p)).filter((t) => t.trim()).join(between);

// ── HTML ──────────────────────────────────────────────────────────────────────

// (styles on the elements: mail programs drop a stylesheet, and each has other defaults for these)
const QUOTE = 'margin:0 0 1em;padding:0 0 0 0.8em;border-left:2px solid #999';
const CELL = 'border:1px solid #999;padding:4px 8px;vertical-align:top';
const MONO = 'font-family:ui-monospace,Menlo,Consolas,monospace';

const htmlOf = (n: Md, p: Pictures): string => kids(n).map((k) => htmlInline(k, p)).join('');

function htmlInline(n: Md, p: Pictures): string {
  switch (n.type) {
    case 'image': {
      const cid = cidOf(n, p);
      if (!cid) return esc(plainOf(n));
      // (the width as an attribute: some mail programs know no other)
      const { alt, width } = wikiImageSize(n.alt ?? '');
      return `<img src="cid:${esc(cid)}" alt="${esc(alt)}"${width ? ` width="${width}"` : ''} style="max-width:100%;height:auto">`;
    }
    case 'break': return '<br>\n';
    case 'strong': return `<strong>${htmlOf(n, p)}</strong>`;
    case 'emphasis': return `<em>${htmlOf(n, p)}</em>`;
    case 'delete': return `<del>${htmlOf(n, p)}</del>`;
    case 'inlineCode': return `<code style="${MONO}">${esc(n.value ?? '')}</code>`;
    case 'link': { const to = target(n); return to ? `<a href="${esc(to)}">${htmlOf(n, p)}</a>` : htmlOf(n, p); }
    default: return n.children ? htmlOf(n, p) : esc(plainOf(n));
  }
}

function htmlBlock(n: Md, p: Pictures, tight = false): string {
  switch (n.type) {
    case 'heading': return `<h${n.depth} style="margin:0 0 0.5em">${htmlOf(n, p)}</h${n.depth}>`;
    case 'list': {
      const tag = n.ordered ? 'ol' : 'ul', start = n.ordered && (n.start ?? 1) !== 1 ? ` start="${n.start}"` : '';
      const items = kids(n).map((item) => {
        const task = typeof item.checked === 'boolean';
        return `<li${task ? ' style="list-style:none"' : ''}>${task ? (item.checked ? '☑ ' : '☐ ') : ''}${kids(item).map((b) => htmlBlock(b, p, !n.spread)).join('')}</li>`;
      });
      return `<${tag}${start} style="margin:0${tight ? '' : ' 0 1em'};padding-left:2em">${items.join('')}</${tag}>`;
    }
    case 'blockquote': return `<blockquote style="${QUOTE}">${htmlBlocks(kids(n), p)}</blockquote>`;
    case 'code': return `<pre style="margin:0 0 1em;white-space:pre-wrap;${MONO}">${esc(n.value ?? '')}</pre>`;
    case 'thematicBreak': return '<hr>';
    case 'table': return `<table style="border-collapse:collapse;margin:0 0 1em">${kids(n).map((row, r) => `<tr>${kids(row).map((cell, c) => {
      const tag = r ? 'td' : 'th', align = n.align?.[c] ?? 'left';
      return `<${tag} style="${CELL};text-align:${align}">${htmlOf(cell, p)}</${tag}>`;
    }).join('')}</tr>`).join('')}</table>`;
    case 'paragraph': return tight ? htmlOf(n, p) : `<p style="margin:0 0 1em">${htmlOf(n, p)}</p>`;
    default: return htmlInline(n, p);
  }
}

const htmlBlocks = (list: readonly Md[], p: Pictures): string => list.map((n) => htmlBlock(n, p)).join('\n');

/** whether plain text says all there is: paragraphs, quotes and bare addresses */
const isPlain = (n: Md): boolean => ['root', 'paragraph', 'blockquote', 'text', 'break'].includes(n.type) ? kids(n).every(isPlain) : n.type === 'link' && bare(n);

/** A mail's Markdown as it is sent; `plain`: nothing in it needs the HTML. `pictures`: the content ids of those the mail has. */
export function mailBody(markdown: string, pictures = NONE): { text: string; html: string; plain: boolean } {
  const doc = parse(markdown) as Md;
  return { text: textBlocks(kids(doc), pictures), html: htmlBlocks(kids(doc), pictures), plain: isPlain(doc) };
}

/** What the user wrote with the signature below it (each read by itself, so that nothing left open in the text reaches it). */
export function signedBody(markdown: string, signature: string, pictures = NONE): { text: string; html: string; plain: boolean } {
  const parts = [mailBody(markdown, pictures), mailBody(noteForEditor(signature))].filter((p) => p.html);
  return { text: parts.map((p) => p.text).join('\n\n'), html: parts.map((p) => p.html).join('\n'), plain: parts.every((p) => p.plain) };
}

/** Plain text as HTML, line by line, its `>` quotes as quotes. */
export function textAsHtml(text: string): string {
  return text.replace(/^\n+/, '').split(/(^(?:>.*(?:\n|$))+)/m).filter(Boolean).map((run) => run.startsWith('>')
    ? `<blockquote type="cite" style="${QUOTE}">${textAsHtml(run.replace(/^> ?/gm, ''))}</blockquote>`
    : esc(run.replace(/\n$/, '')).replace(/\n/g, '<br>\n')).join('');
}

// ── The original mail ─────────────────────────────────────────────────────────

/** `light-dark(a, b)` is for this app's reader: the light one, which every mail program knows */
function light(value: string): string {
  const at = value.indexOf('light-dark(');
  if (at < 0) return value;
  let depth = 0, comma = -1;
  for (let i = at + 10; i < value.length; i++) {
    if (value[i] === '(') depth++;
    else if (value[i] === ',' && depth === 1 && comma < 0) comma = i;
    else if (value[i] === ')' && --depth === 0) return value.slice(0, at) + value.slice(at + 11, comma < 0 ? i : comma).trim() + light(value.slice(i + 1));
  }
  return value;
}

const css = (style: Style) => Object.entries(style).map(([p, v]) => `${p}:${light(v)}`).join(';');

const VOID = new Set(['br', 'hr', 'img', 'col', 'wbr']);

/** an address in quotes in CSS: nothing in it ends the quotes (encodeURIComponent leaves `'()` as they are) */
const inCss = (url: string) => url.replace(/["'\\\s()]/g, (c) => `%${c.charCodeAt(0).toString(16).padStart(2, '0')}`);

/** what stands for an image's address in the HTML */
type Source = (src: string) => string;

function element(n: Element, source: Source): string {
  let style = css(n.style);
  const bg = n.background, image = bg && source(bg.src);
  if (bg && image && /^(?:https?|cid):/.test(image)) style += `;background-image:url('${inCss(image)}');background-size:${bg.size};background-position:${bg.position};background-repeat:${bg.repeat}`;
  const attrs = Object.entries(n.attrs).map(([k, v]) => ` ${k}="${esc(k === 'src' ? source(v) : v)}"`).join('');
  const open = `<${n.tag}${attrs}${style ? ` style="${esc(style)}"` : ''}>`;
  return VOID.has(n.tag) ? open : `${open}${nodes(n.children, source)}</${n.tag}>`;
}

const nodes = (list: readonly Node[], source: Source): string => list.map((n) => (n.type === 'text' ? esc(n.value) : element(n, source))).join('');

/**
 * A mail's parsed body as HTML to quote: as the mail looked, each element with the styles the mail's stylesheet gave it, so
 * the text written above it does not take them, and a mail program that drops stylesheets shows it as it was. `source`: what
 * to write for an image's address. The HTML goes out in the user's name, so nothing of the tree gets into it unescaped.
 */
export function originalHtml(body: Body, source: Source = (src) => src): string {
  const style = css(body.style);
  return style ? `<div style="${esc(style)}">${nodes(body.children, source)}</div>` : nodes(body.children, source);
}
