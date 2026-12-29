// The `invite` actions: an invitation in the open mail, read and answered by the server (src/lib/invitations.ts), which
// is sent the file, since only the browser has an encrypted mail's.
import type { CallContext } from '@tiaforge-ui/sinter';
import { apiFetch } from '../lib/api.ts';
import { decryptedFiles } from '../lib/decrypted-files.ts';
import type { GuestReply, Invitation, InvitationAnswer, InvitationFile, MailedInvitation } from '../lib/invitations.ts';
import { attachmentUrl, messageKey } from '../lib/mail.ts';
import { browserTimeZone } from '../lib/date-format.ts';

async function request(path: string, file: InvitationFile, extra: object, ctx: CallContext): Promise<unknown> {
  const kept = decryptedFiles.get(file.filename);
  let text: string;
  if (kept) {
    text = new TextDecoder().decode(kept);
  } else {
    const response = await apiFetch(attachmentUrl(file, file.filename));
    if (!response.ok) throw new Error(`${response.status}`);
    text = await response.text();
  }
  return await ctx.request(path, {
    method: 'POST',
    body: {
      file: text, tz: browserTimeZone(),
      email_account_id: file.account_id, email_mailbox: file.mailbox, email_uid: file.uid, ...extra,
    },
  });
}

/** What the mail's calendar file is, beside the user's calendar: an invitation, a guest's answer (noted in the event when
 *  the mail is the guest's), or neither. */
export async function read(file: InvitationFile | null, ctx: CallContext): Promise<MailedInvitation | null> {
  if (!file) return null;
  const read = (await request('/api/invitation', file, {}, ctx)) as Omit<MailedInvitation, 'key'>;
  return { ...read, key: messageKey(file) };
}

/** Answers: the calendar `cal` (a calendarKey) gets the event unless one has it, and the organizer a mail. */
export async function answer(file: InvitationFile, answer: InvitationAnswer, cal: string, lang: string, ctx: CallContext): Promise<Invitation> {
  const [account_id, calendar_href] = cal.split('\0');
  return await request('/api/invitation/answer', file, { answer, lang, ...(cal ? { account_id, calendar_href } : {}) }, ctx) as Invitation;
}

/** Takes a cancelled event out of the calendar. */
export async function remove(file: InvitationFile, ctx: CallContext): Promise<Invitation> {
  return await request('/api/invitation/remove', file, {}, ctx) as Invitation;
}

/** Notes a guest's answer in the user's event, where the mail is not surely the guest's own. */
export async function note(file: InvitationFile, ctx: CallContext): Promise<GuestReply> {
  return await request('/api/invitation/reply', file, {}, ctx) as GuestReply;
}
