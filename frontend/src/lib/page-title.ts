// The emoji a wiki page's title begins with, which stands beside the title in lists (page-icons.ts). Apart from that
// module: the page tree's first paint needs the titles, not the icons' words.

// One emoji: a flag, a key (1️⃣), or a picture with its skin tone and what is joined to it. Signs that are text unless
// U+FE0F follows (★, ❤) count only with it.
const PICTURE = '(?:[\\u{1F000}-\\u{1F1E5}\\u{1F200}-\\u{1FAFF}\\u231A\\u231B\\u23E9-\\u23EC\\u23F0\\u23F3\\u25FD\\u25FE\\u2614\\u2615\\u2648-\\u2653\\u267F\\u2693\\u26A1\\u26AA\\u26AB\\u26BD\\u26BE\\u26C4\\u26C5\\u26CE\\u26D4\\u26EA\\u26F2\\u26F3\\u26F5\\u26FA\\u26FD\\u2705\\u270A\\u270B\\u2728\\u274C\\u274E\\u2753-\\u2755\\u2757\\u2795-\\u2797\\u27B0\\u27BF\\u2B1B\\u2B1C\\u2B50\\u2B55]|[\\u2190-\\u2BFF\\u203C\\u2049\\u2122\\u2139\\u3030\\u303D\\u3297\\u3299\\u00A9\\u00AE]\\uFE0F)\\uFE0F?[\\u{1F3FB}-\\u{1F3FF}]?[\\u{E0020}-\\u{E007F}]*';
const EMOJI = new RegExp(`^(?:[\\u{1F1E6}-\\u{1F1FF}]{2}|[0-9#*]\\uFE0F?\\u20E3|${PICTURE}(?:\\u200D(?:${PICTURE}|[\\u2190-\\u2BFF]))*)`, 'u');

/** The emoji `title` (trimmed) begins with. */
export function leadingEmoji(title: string): string | null {
  return EMOJI.exec(title)?.[0] ?? null;
}

/** A page's title as it stands beside its mark: without the emoji that is the mark, unless it is nothing else. */
export function pageTitle(text: string | null | undefined): string {
  const title = (text ?? '').trim();
  return title.slice(leadingEmoji(title)?.length ?? 0).trim() || title;
}
