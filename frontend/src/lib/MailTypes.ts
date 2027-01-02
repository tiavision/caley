import type { FileRisk } from '@tiavision/sinter-mail';

export interface Account {
  account_id: string;
  display_name: string;
  /** `imap` or `jmap` */
  protocol: 'imap' | 'jmap';
  /** a JMAP account's session URL */
  jmap_url: string | null;
  /** how a JMAP account signs in (`password` for IMAP; `oauth`: at the server itself) */
  auth: 'password' | 'bearer' | 'oidc' | 'oauth';
  /** `oauth`: the OAuth client the server has for Caley */
  oauth_client_id: string | null;
  host: string;
  port: number;
  username: string;
  use_tls: boolean;
  smtp_host: string | null;
  smtp_port: number | null;
  /** the authserv-ids of the account's own mail server, space-separated: whose `Authentication-Results` count
   * (Message.sender.auth); null: none */
  authserv_id: string | null;
}

export interface Identity {
  identity_id: string;
  account_id: string;
  name: string;
  email: string;
  is_default: boolean;
  sort_order: number;
  /** put below the mails written as it: Markdown in which a line's end is one, as a note's (src/lib/note-text.ts); '' none */
  signature: string;
}

export interface Mailbox {
  account_id: string;
  name: string;
  delimiter: string | null;
  subscribed: boolean;
  /** whether its unread messages are counted (badges, the tab title): the user's choice, else all but Junk and Trash */
  show_unread: boolean;
}

export interface SidebarMailbox {
  mailbox: Mailbox;
  unread_count: number;
}

export interface SidebarAccountSection {
  account: Account;
  collapsed: boolean;
  unread_count: number;
  mailboxes: SidebarMailbox[];
}

export interface VirtualFolder {
  folder_id: string;
  display_name: string;
  sort_order: number;
  only_flagged: boolean;
  only_attachments: boolean;
  rules: { account_id: string | null; mailbox_pattern: string | null }[];
}

export interface Attachment {
  filename: string;
  content_type: string;
  size: number;
  content_id: string | null;
  /** what opening it may do, by its name (sinter-mail's mail.fileRisk): put on by the reader's actions (mail.open,
   * mail.body), never by the server; missing elsewhere */
  risk?: FileRisk | null;
}

/** How the user knows a sender's address (SenderFacts.known), the strongest that applies. */
export type KnownSender = 'self' | 'contact' | 'written' | 'received' | 'new';

/**
 * What the user's own data says of a message's sender (GET /api/email/message's `sender`; null in lists and when
 * `from_address` is): from the user's identities, accounts, contacts and cached mail, and the account's own mail
 * server's `Authentication-Results` (`auth`, null without the account's `authserv_id` or a result from it).
 */
export interface SenderFacts {
  known: KnownSender;
  /** the From name is a contact's (or, `own`, one of the user's identities') on an address that is not theirs;
   * `addresses`: up to 3 the name is known under. Only for `received` and `new` */
  impersonates: { name: string; own: boolean; addresses: string[] } | null;
  /** a domain the user trusts that the sender's looks like but is not (ASCII form). Only for `received` and `new` */
  resembles: string | null;
  /** `pass` with the domain the server authenticated; `fail`: DMARC failed; `none`: nothing proven */
  auth: { result: 'pass' | 'fail' | 'none'; domain: string | null } | null;
}

export interface Message {
  uid: number;
  account_id: string;
  mailbox: string;
  rowid: number;
  message_id: string | null;
  thread_id: string | null;
  /** the From header, for display only */
  from: string | null;
  /** the sender's address (lowercase), the From header's single mailbox as the server parsed it: what a sender's keys
   * are bound to, never `from`; null without one (or in lists) */
  from_address: string | null;
  /** what the user's own data says of `from_address` (phishing hints); null in lists, search and threads */
  sender: SenderFacts | null;
  to: string[];
  cc: string[];
  reply_to?: string[];
  /** the Bcc of the user's own copy of a sent mail, and the conversation's Message-IDs (`<id>` list): GET /email/message only */
  bcc?: string[];
  references?: string | null;
  subject: string | null;
  sent_at: number | null;
  flags: string[];
  has_attachments: boolean;
  body_cached: boolean;
  is_read: boolean;
  is_flagged: boolean;
  is_encrypted: boolean;
  is_signed: boolean;
  attachments: Attachment[];
  /** a draft's fields only its source has (GET /email/message, for a draft); null otherwise */
  draft?: DraftFields | null;
  /** the list as conversations (GET /email/messages?conversations=true): which one it is in, and whether it is in another
   * mailbox than the one listed; else null, false */
  conversation?: number | null;
  elsewhere?: boolean;
}

/** What editing a draft needs beyond the message's other fields. */
export interface DraftFields {
  bcc: string[];
  /** `<id>` */
  in_reply_to: string | null;
  /** `<id>` list */
  references: string | null;
}

export interface ThreadNode {
  uid: number;
  account_id: string;
  mailbox: string;
  message_id: string | null;
  parent_message_id: string | null;
  from: string | null;
  subject: string | null;
  sent_at: number | null;
  is_read: boolean;
}

export interface ThreadTreeNode {
  message: ThreadNode;
  children: ThreadTreeNode[];
}

export type FolderKind = 'inbox' | 'sent' | 'drafts' | 'trash' | 'junk' | 'archive' | 'folder';

export type BodySegment = { text: string } | { href: string; text: string };
