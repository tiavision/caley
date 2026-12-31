// What files a wiki takes, and what is said when it does not take one (backend/src/wiki.rs has the same limits). Apart
// from wiki.ts, and light: the mail pages use it too.
import { m } from '@tiaforge-ui/sinter/messages';

const MB = 1024 * 1024;
/** The largest image, and the largest PDF that is looked into. */
export const WIKI_SHOWN_MAX = 20 * MB;
export const WIKI_FILE_MAX = 1024 * MB;
/** In an encrypted wiki: each file is encrypted whole, in the browser's memory. */
export const SEALED_FILE_MAX = 100 * MB;

/** A limit in words, which are the same in every language. */
const words = (max: number) => (max < 1024 * MB ? `${max / MB} MB` : `${max / (1024 * MB)} GB`);

/** A file that is too large, as an error to show. */
export function wikiTooLarge(max: number, image = false): Error {
  return new Error(image ? m.wiki_imageTooLarge({ size: words(max) }) : m.wiki_fileTooLarge({ size: words(max) }));
}

/** What the wiki takes, below a file field. */
export function wikiUploadHint(sealed: boolean): string {
  return m.wiki_uploadHint({ size: words(sealed ? SEALED_FILE_MAX : WIKI_FILE_MAX), image: words(WIKI_SHOWN_MAX) });
}

/** Whether a link's address in a page's text is a file of the wiki's. */
export function wikiFileLink(url: string): boolean {
  return url.startsWith('/wiki-api/media/');
}
