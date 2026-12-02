import { m } from '@tiaforge-ui/sinter/messages';
import { pagePath } from './locale-path.ts';

export interface NewMailNotification {
  account_id: string;
  uid: number;
  mailbox: string;
  from: string | null;
  subject: string | null;
}

export const mailNotificationsStorageKey = 'mail-notifications-enabled';

export function mailNotificationsSupported(): boolean {
  return 'Notification' in window;
}

export function mailNotificationsEnabled(): boolean {
  return mailNotificationsSupported() &&
    Notification.permission === 'granted' &&
    localStorage.getItem(mailNotificationsStorageKey) === '1';
}

/** A mail's notification tag, the one the server's pushes use too (backend/src/notifications.rs `mail_tag`). */
function mailTag(mail: { account_id: string; mailbox: string; uid: number }): string {
  return `${mail.account_id}|${mail.mailbox}|${mail.uid}`;
}

// this page's mail notifications by tag, to take back once the mail is read
const shown = new Map<string, Notification>();

export function showNewMailNotification(mail: NewMailNotification): void {
  if (!mailNotificationsEnabled()) return;

  const tag = mailTag(mail);
  const notification = new Notification(m.mail_notificationTitle(), {
    body: `${mail.from || m.mail_unknownSender()}\n${mail.subject || m.mail_noSubject()}`,
    icon: '/icons/icon-192x192.png',
    tag,
  });
  shown.set(tag, notification);
  notification.onclose = () => {
    if (shown.get(tag) === notification) shown.delete(tag);
  };
  notification.onclick = () => {
    window.focus();
    window.location.assign(pagePath(`/mail/view/?account_id=${encodeURIComponent(mail.account_id)}&mailbox=${encodeURIComponent(mail.mailbox)}&uid=${mail.uid}`));
    notification.close();
  };
}

/**
 * A mail's notification taken back: the mail was read (`email_updated` with `\\Seen`), moved or deleted
 * (`email_removed`), here or in another client.
 */
export function dismissMailNotification(mail: { account_id: string; mailbox: string; uid: number }): void {
  const tag = mailTag(mail);
  const notification = shown.get(tag);
  if (!notification) return;
  shown.delete(tag);
  notification.close();
}
