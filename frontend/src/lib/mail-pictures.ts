// The pictures in the text of a mail being written. In its Markdown a picture is `![what it shows|300](cid:<content id>)`, the
// address it has in the mail too; the file itself is beside the text, in the draft. Pure and light: every page imports the helpers.
import type { RtSize } from '@tiavision/sinter-richtext';
import { m } from '@tiaforge-ui/sinter/messages';

export interface ComposePicture {
  cid: string;
  file: File;
}

/** What a mail shows is seldom wider, and some mail programs show a picture as wide as it says it is. */
const WIDEST = 800;

/** The sizes offered at a picture. */
export function mailPictureSizes(): RtSize[] {
  return [
    { label: m.wiki_imageSmall(), width: 200 }, { label: m.wiki_imageMedium(), width: 400 },
    { label: m.wiki_imageLarge(), width: WIDEST }, { label: m.wiki_imageFull() },
  ];
}

/** What stands in the text for a picture `width` pixels wide (null: not known). */
export function pictureMarkdown(cid: string, width: number | null): string {
  return `![${width && width > WIDEST ? `|${WIDEST}` : ''}](cid:${cid})`;
}

/** The pictures that stand in the text: one that was taken out is kept in the draft, for undo, and not sent. */
export function picturesIn(draft: { body: string; pictures: ComposePicture[] }): ComposePicture[] {
  return draft.pictures.filter((p) => draft.body.includes(`](cid:${p.cid}`));
}

const PICTURE = String.raw`!\[(?:\\.|[^\]\\])*\]`;

/** The text without the picture at `src`, as the editor wrote it: one pasted with a page's text is somewhere else. */
export function withoutPicture(body: string, src: string): string {
  const url = src.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return body.replace(new RegExp(String.raw`${PICTURE}\(<?${url}>?(?:\s+"(?:\\.|[^"\\])*")?\)`, 'g'), '');
}

/** The text without the mail's own pictures, for a template: a wiki page has no use for their addresses. */
export function withoutPictures(body: string): string {
  return body.replace(new RegExp(String.raw`${PICTURE}\(cid:[^)\n]*\)`, 'g'), '');
}
