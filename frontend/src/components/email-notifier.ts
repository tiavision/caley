// The script of <email-notifier>: listens to the page's server events while the component is rendered.
import { instance } from '@tiaforge-ui/sinter';
import { dismissMailNotification, type NewMailNotification, showNewMailNotification } from '../lib/mail-notifications.ts';
import { EmailNotifierComponent } from './email-notifier.html';

type MailRef = { account_id: string; mailbox: string; uid: number };

export class EmailNotifier extends EmailNotifierComponent {
  #off: (() => void)[] = [];

  connected() {
    const page = instance(document);
    this.#off = [
      page.on('new_email', (mail) => showNewMailNotification(mail as NewMailNotification)),
      // read, moved or deleted: its notification is no longer wanted
      page.on('email_updated', (mail) => {
        const updated = mail as MailRef & { flags: string[] };
        if (updated.flags.includes('\\Seen')) dismissMailNotification(updated);
      }),
      page.on('email_removed', (mail) => dismissMailNotification(mail as MailRef)),
    ];
  }

  disconnected() {
    for (const off of this.#off) off();
    this.#off = [];
  }
}
