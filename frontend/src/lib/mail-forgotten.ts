// What a mail about to be sent may lack: asked about before it goes (<email-compose>). Pure, exported to templates through
// src/sinter.helpers.ts. The app asks by the same rule (android/core, Forgotten.kt): change both; mail-forgotten.cases.json
// is checked against both.
import { m } from '@tiaforge-ui/sinter/messages';
import type { ComposeDraft } from './mail.ts';
import { picturesIn } from './mail-pictures.ts';

const ATTACHMENT = /(?<![\p{L}\p{N}])(attached|attaching|attachments?|enclosed|anbei|anhangs?|anhängen?|angeh[aä]ngte?[nrsm]?|angehangen|beigef[uü]gte?[nrsm]?|beiliegende?[nrsm]?|(?:als|der|siehe|in den) anlagen?)(?![\p{L}\p{N}])/iu;

/** Whether what the user wrote says that a file comes with it: not in what they quote, nor in a link's address. */
export function speaksOfAttachment(text: string): boolean {
  return ATTACHMENT.test(text.split('\n').filter((line) => !/^\s*>/.test(line)).join('\n')
    .replace(/\]\([^)\s]*\)/g, ']').replace(/https?:\/\/\S+/g, ''));
}

/** What the mail may lack, in a sentence each. `linked`: files go along as links. */
export function forgottenIn(draft: ComposeDraft, linked: boolean): string[] {
  // (an answer's subject is the other mail's)
  const own = draft.mode === 'new' && !draft.in_reply_to && !draft.forwards ? `${draft.subject}\n${draft.body}` : draft.body;
  const nothing = !linked && draft.files.length === 0 && picturesIn(draft).length === 0;
  return [
    ...(draft.subject.trim() ? [] : [m.mail_askSubject()]),
    ...(nothing && speaksOfAttachment(own) ? [m.mail_askAttachment()] : []),
  ];
}
