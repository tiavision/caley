// Notes (src/lib/note-text.ts) without the Markdown parser: light, since every page imports the helpers.
import type { RtEntry, RtFormat } from '@tiavision/sinter-richtext';
import { m } from '@tiaforge-ui/sinter/messages';

/** What a note may be formatted with. The toolbar offers a few of these; a table or an image shows as its Markdown. */
const FORMATS: RtFormat[] = ['heading', 'bold', 'italic', 'strikethrough', 'code', 'link', 'bulletList', 'orderedList', 'taskList', 'quote', 'codeBlock', 'divider'];
export const noteFormats = () => FORMATS;

/** What the editor's menu (a typed `/`) offers besides its own. */
export const noteEntries = (): RtEntry[] => [{ id: 'page', label: m.wiki_linkTo() }];

/** Whether the note may have something to show besides its words: formatting, or an address. */
export const noteHasFormat = (note: string): boolean => /[*_`~[\]<\\|&@]|:\/\/|www\.|^ {0,3}(?:#|>|[-+](?:\s|$)|\d+[.)]\s|[-=]{2,}\s*$)|^(?: {4}|\t)/im.test(note);

/** A note in one line of plain text, for a list. */
export function noteLine(note: string): string {
  return note
    .replace(/^[ \t]*(?:#{1,6}[ \t]+|>[ \t]?|[-*+][ \t]+(?:\[[ xX]\][ \t]+)?)/gm, '')
    .replace(/!?\[([^\]\n]+)\]\([^)\s]+\)/g, '$1')
    .replace(/(\*\*|~~)(?=\S)([^\n]*?\S)\1/g, '$2')
    .replace(/\\(?=[!-/:-@[-`{-~])/g, '')
    .replace(/\s+/g, ' ').trim();
}
