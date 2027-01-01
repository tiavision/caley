// HTML mail bodies outside the reader: their text, the inline images they reference, a forward's inline images.
// The reader renders a body with sinter-mail (email.parse and <mail-body>), which keeps only what is safe to show:
// nothing here sanitizes, and nothing here is shown as HTML.
import type { Body, Element, Node, Style } from '@tiavision/sinter-mail';

/** The text of an HTML body, for a decrypted message without a text part (replies quote it). */
export function htmlToPlainText(html: string): string {
  const doc = new DOMParser().parseFromString(html, 'text/html');
  doc.querySelectorAll('script, style, title, noscript').forEach(el => el.remove());
  doc.querySelectorAll('br, p, div, li, tr, h1, h2, h3, h4, h5, h6, blockquote, hr').forEach(el => {
    el.appendChild(doc.createTextNode('\n'));
  });
  return (doc.body.textContent ?? '')
    .replace(/\r\n?/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}

/** The content ids of the inline images (`cid:`) an HTML body references. */
export function cidReferencesFromHtml(html: string): string[] {
  const found = new Set<string>();
  const doc = new DOMParser().parseFromString(html, 'text/html');
  doc.querySelectorAll('img[src]').forEach(img => {
    const src = (img.getAttribute('src') ?? '').trim();
    if (src.toLowerCase().startsWith('cid:')) found.add(src.slice(4));
  });
  return [...found];
}

/** `html` with its inline images (`cid:…`) replaced by the URLs of `cids` (by content id); the others kept. */
export function withInlineImages(html: string, cids: Record<string, string>): string {
  let out = html;
  for (const [cid, url] of Object.entries(cids)) {
    out = out.replace(new RegExp(`cid:${cid.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}`, 'gi'), url);
  }
  return out;
}

const attr = (s: string) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

/** A draft's HTML as it is kept in the Drafts folder: `own`, what the user wrote and the signature, with their Markdown, and `original` below it with its text. */
export function draftHtml(draft: { body: string; signature: string; originalHtml: string | null; originalText: string | null }, own: string, original: string): string {
  return `<div data-caley-text="${attr(draft.body)}"${draft.signature ? ` data-caley-signature="${attr(draft.signature)}"` : ''}>${own}</div>`
    + (draft.originalText === null ? '' : `<div data-caley-original="${attr(draft.originalText)}"${draft.originalHtml === null ? ' data-caley-plain=""' : ''}>${original}</div>`);
}

/**
 * The draft that draftHtml kept; null for one that is not from here, or that another program changed since: what it shows is
 * not what its Markdown (`asHtml`, of the text and the signature) or the original's text (`plainAsHtml`) says any more.
 */
export function draftFromHtml(html: string, asHtml: (markdown: string, signature: string) => string, plainAsHtml: (text: string) => string): { body: string; signature: string; originalHtml: string | null; originalText: string | null } | null {
  const doc = new DOMParser().parseFromString(html, 'text/html');
  const [own, original, ...more] = doc.body.children;
  const body = own?.getAttribute('data-caley-text'), originalText = original?.getAttribute('data-caley-original') ?? null;
  if (body == null || (original && originalText === null) || more.length) return null;
  const signature = own!.getAttribute('data-caley-signature') ?? '';
  const says = (el: globalThis.Element) => [(el.textContent ?? '').replace(/\s+/g, ''), ...[...el.querySelectorAll('img')].map((i) => i.getAttribute('src'))].join('\n');
  const same = (el: globalThis.Element, now: string) => says(el) === says(new DOMParser().parseFromString(now, 'text/html').body);
  const plain = !!original?.hasAttribute('data-caley-plain');
  if (!same(own, asHtml(body, signature)) || (plain && !same(original, plainAsHtml(originalText!)))) return null;
  return { body, signature, originalHtml: original && !plain ? original.innerHTML : null, originalText };
}

/** a background colour that paints nothing (as sinter-mail's cascade writes it) */
const CLEAR = /^(?:transparent|initial|inherit|unset|currentcolor)$|^#(?:[\da-f]{3}0|[\da-f]{6}00)$|^(?:rgba|hsla)\([^)]*[,/]\s*0\)$/i;
/** an element that lays out as a block across its container (a div's default) when it sets no width */
const BLOCKS = new Set(['div', 'center', 'section', 'article', 'header', 'footer', 'main', 'aside', 'nav', 'figure', 'form']);
/** the parts of a table between it and its cells: they span what the table spans */
const TABLE_PARTS = new Set(['tbody', 'thead', 'tfoot', 'tr', 'td', 'th']);

/**
 * Whether an HTML body brings its own page layout (sinter-mail's tree, email.parse): everything it shows is in blocks
 * that span the width and paint a background (a newsletter's outer `<table width="100%" bgcolor>`, a coloured
 * `<div>`), found through wrappers that span it too (`<center>`, a plain `<div>`, a full-width table's single cell).
 * Such a mail is shown edge to edge: the reader's padding around it would be a frame in the page's colour around the
 * mail's own. Any other mail keeps it: a reply's text, an Outlook or Gmail reply with fonts and colours, a banner over
 * plain text (Exchange's "external sender") whose text sits outside it, a 600px table on its own.
 */
export function ownLayout(body: Body | null | undefined): boolean {
  // a page colour on the <body> makes a full-width table on it a page of its own (`<body bgcolor><table width="100%">`)
  return !!body && spans(body.children, paints(body.style));
}

function paints(st: Style): boolean {
  const bg = st['background-color'];
  return bg !== undefined && !CLEAR.test(bg);
}

/** every node shown is a block across the width that paints a background (or holds only such blocks); at least one */
function spans(nodes: readonly Node[], onPage: boolean): boolean {
  let any = false;
  for (const n of nodes) {
    if (n.type === 'text') { if (n.value.trim()) return false; continue; }
    if (n.style.display === 'none' || n.tag === 'br') continue;
    if (!spansWidth(n, onPage)) return false;
    any = true;
  }
  return any;
}

function spansWidth(el: Element, onPage: boolean): boolean {
  const st = el.style, display = st.display, width = st.width;
  if (display && (display.startsWith('inline') || display === 'contents')) return false;
  if (el.tag === 'table') {
    if (width !== '100%') return false;
  } else if (BLOCKS.has(el.tag)) {
    if ((width !== undefined && width !== 'auto' && width !== '100%') || st['max-width'] !== undefined) return false;
  } else if (!TABLE_PARTS.has(el.tag)) return false; // a row or cell spans what its table spans (checked above it)
  if (paints(st) || !!el.background || (onPage && el.tag === 'table')) return true;
  return spans(el.children, false);
}
