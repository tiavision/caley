// What files a wiki takes, and what is said when it does not take one (backend/src/wiki.rs has the same limits; the largest file is the server's setting, `user.wiki_max_file_mb`). Apart
// from wiki.ts, and light: the mail pages use it too.
import { m } from '@tiaforge-ui/sinter/messages';

const MB = 1024 * 1024;
/** The largest image, and the largest PDF that is looked into. */
export const WIKI_SHOWN_MAX = 20 * MB;
/** The largest file, in bytes, for the server's `user.wiki_max_file_mb` (its default until the user is loaded). */
export const wikiFileMax = (mb = 1024): number => mb * MB;

/** A limit in words, which are the same in every language. */
const words = (max: number) => (max % (1024 * MB) ? `${max / MB} MB` : `${max / (1024 * MB)} GB`);

/** A file that is too large, as an error to show. */
export function wikiTooLarge(max: number, image = false): Error {
  return new Error(image ? m.wiki_imageTooLarge({ size: words(max) }) : m.wiki_fileTooLarge({ size: words(max) }));
}

/** What the wiki takes, below a file field. */
export function wikiUploadHint(mb?: number): string {
  const max = wikiFileMax(mb);
  return m.wiki_uploadHint({ size: words(max), image: words(Math.min(max, WIKI_SHOWN_MAX)) });
}

/** Whether a link's address in a page's text is a file of the wiki's. */
export function wikiFileLink(url: string): boolean {
  return url.startsWith('/wiki-api/media/');
}
