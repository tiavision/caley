import type { Body, Element, Node, ParseOptions } from '@tiavision/sinter-mail';
import { ownLayout as own } from '../../src/lib/mail-html.ts';

export * as email from '@tiavision/sinter-mail';

/** Whether a mail brings its own page layout and is shown edge to edge, as in the web's reader. */
export const ownLayout = (body: Body): boolean => own(body);

/** Images are asked of the app, which loads the mail's own and those of the origins the user allows. */
export function appOptions(media: 'wide' | 'narrow'): ParseOptions {
  return { media, images: 'proxy', proxy: '/image?url={url}', cid: '/image?cid={cid}' };
}

const REMOTE = '/image?url=';
// a transparent pixel, what the app would answer for an image it does not load
const PIXEL = 'data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7';

const cut = new WeakMap<Body, { allowed: string; tree: Body }>();

/**
 * The mail with only the images the app would load: a newsletter names hundreds, and asking for each one that is not
 * allowed kept a long mail from being painted for seconds. (Kept: a let is read at every binding.)
 */
export function onlyAllowed(tree: Body, allowed: string[]): Body {
  if (tree.images.origins.every((o) => allowed.includes(o))) return tree;
  const key = allowed.join(' ');
  const had = cut.get(tree);
  if (had?.allowed === key) return had.tree;
  // (as the parser wrote them: the image's address, encoded, begins with its origin)
  const loaded = allowed.map((o) => REMOTE + encodeURIComponent(`${o}/`));
  const src = (s: string) => (s.startsWith(REMOTE) && !loaded.some((o) => s.startsWith(o)) ? PIXEL : s);
  const node = (n: Node): Node => {
    if (n.type === 'text') return n;
    const e: Element = { ...n, children: n.children.map(node) };
    if (e.attrs.src) e.attrs = { ...e.attrs, src: src(e.attrs.src) };
    if (e.background) e.background = { ...e.background, src: src(e.background.src) };
    if (e.darkBackground) e.darkBackground = { ...e.darkBackground, src: src(e.darkBackground.src) };
    return e;
  };
  const of = { ...tree, children: tree.children.map(node) };
  cut.set(tree, { allowed: key, tree: of });
  return of;
}

// characters of a long mail's beginning, after its stylesheets: more than a screen of the densest newsletter
const FIRST = 24_000;

/**
 * The beginning of a long mail, more than a screen of it: shown first, since the time to read a mail and to lay it out
 * grows with its length. It ends after a row or a paragraph; the parser closes what is open. A short one is itself.
 */
export function beginning(html: string): string {
  const start = Math.max(html.toLowerCase().lastIndexOf('</style>'), html.search(/<body/i), 0);
  if (html.length - start < FIRST * 2) return html;
  const ends = [...html.slice(start + FIRST / 2, start + FIRST).matchAll(/<\/(?:tr|p|div)>/gi)];
  const last = ends.at(-1);
  return last ? html.slice(0, start + FIRST / 2 + last.index + last[0].length) : html;
}

/**
 * A mail that only says it works on a dark page (`color-scheme: light dark`) without a rule for one is read as if it had
 * not said so: many set black text all the same. With colours of its own it then gets the light sheet.
 */
export function unclaimed(html: string): string {
  if (/prefers-color-scheme\s*:\s*dark|light-dark\(/i.test(html)) return html;
  return html.replace(/<style[\s\S]*?<\/style>|<[^>]*>/gi, (tag) => tag.replace(/color-scheme/gi, 'x-scheme'));
}
