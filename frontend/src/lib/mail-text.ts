// The text of a mail being written: Markdown (the editor's value), made of plain text here. What it is sent as is in
// src/lib/mail-format.ts, which needs the parser; this module is light, since every page imports the helpers.
import type { RtFormat } from '@tiavision/sinter-richtext';
import { wikiMdText } from './wiki-links.ts';

/** What the text of a mail may be formatted with: all the editor knows but images, which are attached. */
const FORMATS: RtFormat[] = ['heading', 'bold', 'italic', 'strikethrough', 'code', 'link', 'bulletList', 'orderedList', 'taskList', 'quote', 'codeBlock', 'divider', 'table'];
export const mailFormats = () => FORMATS;

/** Plain text as the Markdown that reads as exactly that text: its paragraphs, its lines, its `>` quotes as quotes. */
export function textAsMarkdown(text: string): string {
  const blocks: string[] = [];
  let run: string[] = [], quoted = false;
  const end = () => {
    if (quoted) blocks.push(textAsMarkdown(run.map((l) => l.replace(/^> ?/, '')).join('\n')).split('\n').map((l) => (l ? `> ${l}` : '>')).join('\n'));
    else blocks.push(...run.join('\n').split(/\n[ \t]*\n\s*/).map((p) => p.trim()).filter(Boolean)
      .map((p) => p.split('\n').map((l) => wikiMdText(l.trim())).join('\\\n')));
    run = [];
  };
  for (const line of text.replace(/\r\n?/g, '\n').trim().split('\n')) {
    if (line.startsWith('>') !== quoted) { end(); quoted = !quoted; }
    run.push(line);
  }
  end();
  return blocks.filter(Boolean).join('\n\n');
}

/** A wiki page's Markdown for a mail: without images, and links that lead into Caley as their text. */
export function pageForMail(source: string): string {
  return source.replace(/!\[[^\]\n]*\]\([^)\n]*\)/g, '').replace(/\[([^\]\n]*)\]\((?:entry:|\/)[^)\n]*\)/g, '$1').trim();
}

/** The templates of one wiki (src/actions/mail-templates.ts). */
export interface MailTemplateGroup {
  /** '' the user's own */
  space: string;
  name: string;
  /** the path of the page they are below; null while there is none */
  path: string | null;
  templates: { id: string; title: string }[];
}

/** What compose keeps of templates: whether one was saved, and the form that saves one. */
export interface MailTemplateState {
  saved: boolean;
  name: string;
  busy: boolean;
  error: string;
}

export function noMailTemplate(): MailTemplateState {
  return { saved: false, name: '', busy: false, error: '' };
}

/** The name offered for a template made of a draft: its subject without what a reply or forward puts before it. */
export function mailTemplateName(subject: string): string {
  return subject.replace(/^(\s*(re|aw|fwd?|wg)\s*:)+/i, '').trim().slice(0, 200);
}
