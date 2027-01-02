import '../test-messages.ts';
// The mail page's state helpers (src/lib/mail.ts "Page state", keys) and the settings helpers they sit next to.
import { describe, expect, test } from 'vitest';
import {
  accountUi, addableSender, afterBulk, bodyOf, canDrop, mailboxOfKey, messageKey, cleared, currentView, folderView, inMailbox, mailboxView, noView, listStatus, markedRead, noReader, noSearch,
  noSelection, openedAt, opensRow, pageKey, readerOn, scrollTopFor, searchActive, senderAdded, sharedDraft,
  siblingRow, unmarked, urlRef, urlView, shownView, viewHref, urlLags, noSearchBox, mailSearch, newAccount, editAccount, discovered,
  accountBody, needsPassword, passwordAgain, secretAgain, accountSaveError, signsInAtServer, replyDraft, forwardDraft, missingKeys, recipientToken, withRecipient,
  recipientHits, contactAddresses, canEncrypt, canSign, vaultUnlockNeeded, unvouchedNote, draftRecipients, isSentMailbox, junkMailbox, inJunk, isDraft, bulkOf, spamBody, type Account, type Mailbox, type Message, type VirtualFolder,
} from './mail.ts';
import { allMarked, dragOf, folding, mailRows, neighbor, pageSpan, rowClick, rowMarked, rowShows, tabRow, unfolding } from './mail-rows.ts';
import { folderKind, mailboxTitle } from './mailUtils.ts';
import { caldavBody, caldavDraft, enrollErrorText, keyImportError, withCalendarActive } from './settings.ts';
import { loadErrorOr } from './errors.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import { importSummary } from './import.ts';
import { attachedKey, fingerprintText, keyState } from './pgp-keys.ts';

const msg = (uid: number, extra: Partial<Message> = {}) => ({ uid, account_id: 'a', mailbox: 'INBOX', flags: [], ...extra }) as unknown as Message;
const list = [msg(1), msg(2), msg(3)];
const key = (uid: number) => `a INBOX ${uid}`;
const rows = mailRows(list, []);
const click = (init: Partial<MouseEvent> = {}) => ({ ctrlKey: false, metaKey: false, shiftKey: false, ...init });

describe('conversations', () => {
  const talk = (uid: number, conversation: number, extra: Partial<Message> = {}) =>
    msg(uid, { conversation, rowid: uid, sent_at: uid, is_read: true, from: `P${uid} <p${uid}@x>`, subject: 'Re: Plan', ...extra });
  // 1 was sent first; 4 is the newest in the inbox, 3 an answer of one's own
  const found = [talk(4, 9), talk(2, 9, { is_read: false }), talk(1, 9, { subject: 'Plan', is_flagged: true }), talk(3, 9, { mailbox: 'Sent', elsewhere: true }), talk(7, 7, { subject: 'Else' })];
  const opened = { ...noSelection(), unfolded: [key(4)] };
  const sent = 'a Sent 3';

  test('one row per conversation: everyone in it, its first subject, opened at the first unread mail', () => {
    const [row, single, ...more] = mailRows(found, []);
    expect(more).toEqual([]);
    expect(row).toMatchObject({ kind: 'talk', open: false, who: 'P4, Me, P2, P1', face: 'P4', subject: 'Plan', sent_at: 4, unread: true, flagged: true, msg: { uid: 2 } });
    expect([row!.mails.length, row!.all.map((x) => x.uid)]).toEqual([3, [1, 2, 3, 4]]);
    expect(single).toMatchObject({ kind: 'mail', key: key(7), subject: 'Else' });
    expect([rowShows(row!, found[3]!), rowShows(single!, found[3]!)]).toEqual([true, false]);
    // everything read: the newest; the last of the mailbox gone: no row for what is elsewhere
    expect(mailRows(found.map((x) => ({ ...x, is_read: true })), [])[0]!.msg.uid).toBe(4);
    expect(mailRows([found[3]!], [])).toEqual([]);
  });
  test('unfolded: its mails below it, the oldest first, with a subject only where it is another', () => {
    const rows = mailRows(found, opened.unfolded);
    expect(rows.map((r) => [r.kind, r.msg.uid, r.subject])).toEqual([['talk', 2, 'Plan'], ['part', 1, ''], ['part', 2, ''], ['part', 3, ''], ['part', 4, ''], ['mail', 7, 'Else']]);
    expect(rowShows(rows[0]!, found[0]!)).toBe(false);
    expect(mailRows(found, folding(opened, rows[0]!).unfolded)).toHaveLength(2);
    expect(unfolding(mailRows(found, []), noSelection(), found[2]!).unfolded).toHaveLength(4);
    expect(unfolding(rows, opened, found[4]!)).toBe(opened);
    expect([tabRow(rows, null), tabRow(rows, key(7)), tabRow(mailRows(found, []), key(1)), tabRow([], null)]).toEqual(['talk 9', key(7), 'talk 9', null]);
  });
  test('j and k go through the mails shown', () => {
    const folded = mailRows(found, []), rows = mailRows(found, opened.unfolded);
    expect([neighbor(folded, null, 1)?.uid, neighbor(folded, key(4), 1)?.uid, neighbor(folded, key(7), -1)?.uid, neighbor(folded, key(7), 1)]).toEqual([2, 7, 2, null]);
    expect([neighbor(rows, key(2), 1)?.uid, neighbor(rows, key(4), 1)?.uid, neighbor(rows, key(7), -1)?.uid, neighbor(rows, 'talk 9', 1)?.uid, neighbor(rows, 'talk 9', -1)]).toEqual([3, 7, 4, 1, null]);
  });
  test('marks and drags take the mails of this mailbox, one from elsewhere only by itself', () => {
    const rows = mailRows(found, opened.unfolded), ctrl = click({ ctrlKey: true });
    const all = [key(4), key(2), key(1)];
    let sel = rowClick(ctrl, opened, 'talk 9', rows);
    expect(sel.keys).toEqual(all);
    expect([rowMarked(rows[0]!, sel.keys), rowMarked(rows[3]!, sel.keys), rowMarked(rows[5]!, sel.keys)]).toEqual([true, false, false]);
    expect(rowClick(ctrl, sel, 'talk 9', rows).keys).toEqual([]);
    expect(rowClick(ctrl, opened, sent, rows).keys).toEqual([sent]);
    sel = rowClick(ctrl, sel, key(2), rows);
    expect([sel.keys, rowMarked(rows[0]!, sel.keys)]).toEqual([[key(4), key(1)], false]);
    expect(rowClick(click({ shiftKey: true }), { ...opened, keys: [key(1)], anchor: key(1) }, key(7), rows).keys).toEqual([key(1), key(2), key(4), key(7)]);
    expect(new Set(allMarked(opened, rows).keys)).toEqual(new Set([...all, key(7)]));
    expect(dragOf(rows, [], 'talk 9').msgs.map((x) => x.uid)).toEqual([4, 2, 1]);
    expect(dragOf(rows, [found[0]!, found[4]!], key(7)).msgs).toHaveLength(2);
  });
  test('the page counts conversations', () => {
    expect([pageSpan(2, 130), pageSpan(3, 130), pageSpan(1, 0), pageSpan(null, null)]).toEqual([{ start: 51, end: 100, total: 130 }, { start: 101, end: 130, total: 130 }, { start: 0, end: 0, total: 0 }, { start: 0, end: 0, total: 0 }]);
  });
});

describe('selection', () => {
  test('a plain click moves the cursor and unmarks; Ctrl marks one, Shift a range', async () => {
    const { messageKey } = await import('./mail.ts');
    const keys = list.map(messageKey);
    let sel = rowClick(click({ ctrlKey: true }), noSelection(), keys[0]!, rows);
    expect([sel.keys, sel.anchor]).toEqual([[keys[0]], keys[0]]);
    sel = rowClick(click({ shiftKey: true }), { ...sel, error: 'x', move: true }, keys[2]!, rows);
    expect([sel.keys, sel.error, sel.move]).toEqual([keys, '', false]);
    sel = rowClick(click({ metaKey: true }), sel, keys[1]!, rows);
    expect(sel.keys).toEqual([keys[0], keys[2]]);
    sel = rowClick(click(), sel, keys[1]!, rows);
    expect(sel).toMatchObject({ keys: [], anchor: null, cursor: keys[1] });
    expect([opensRow(click() as MouseEvent, sel), opensRow(click({ shiftKey: true }) as MouseEvent, sel)]).toEqual([true, false]);
  });

  test('selection mode: a plain tap marks and unmarks, opens nothing; an action that fails for none ends it', async () => {
    const { messageKey, selecting, bulkBack, afterBulk, cleared } = await import('./mail.ts');
    const keys = list.map(messageKey);
    let sel = selecting(noSelection());
    sel = rowClick(click(), sel, keys[1]!, rows);
    sel = rowClick(click(), sel, keys[2]!, rows);
    expect([sel.selecting, sel.keys]).toEqual([true, [keys[1], keys[2]]]);
    expect(opensRow(click() as MouseEvent, sel)).toBe(false);
    sel = rowClick(click(), sel, keys[1]!, rows);
    expect(sel.keys).toEqual([keys[2]]);
    expect(allMarked(sel, rows).keys).toEqual(keys);
    expect(bulkBack({ ...sel, more: true })).toMatchObject({ selecting: true, more: false, keys: [keys[2]] });
    expect(bulkBack({ ...sel, selecting: false })).toMatchObject({ keys: [] });
    expect(afterBulk({ ...sel, more: true }, [list[2]!])).toMatchObject({ selecting: true, more: true, keys: [keys[2]] });
    expect(afterBulk({ ...sel, more: true }, [])).toMatchObject({ selecting: false, more: false, keys: [] });
    expect([unmarked(sel).selecting, cleared(sel).selecting]).toEqual([false, false]);
  });
  test('with nothing marked, the open message counts as the first one marked', () => {
    const open = list[0]!;
    expect(rowClick(click({ ctrlKey: true }), noSelection(), key(3), rows, open)).toMatchObject({ keys: [key(1), key(3)], anchor: key(3) });
    expect(rowClick(click({ shiftKey: true }), noSelection(), key(3), rows, open)).toMatchObject({ keys: [key(1), key(2), key(3)], anchor: key(1) });
    expect(rowClick(click({ ctrlKey: true }), noSelection(), key(1), rows, open).keys).toEqual([key(1)]);
    // Marks already there are kept as they are; an open message not in the list is not added.
    expect(rowClick(click({ ctrlKey: true }), { ...noSelection(), keys: [key(2)] }, key(3), rows, open).keys).toEqual([key(2), key(3)]);
    expect(rowClick(click({ ctrlKey: true }), noSelection(), key(3), rows, msg(9)).keys).toEqual([key(3)]);
  });
  test('unmarked keeps the anchor and the menu; cleared drops them; both end selection mode; openedAt puts the cursor on the open one', () => {
    const sel = { cursor: 'c', keys: ['k'], anchor: 'k', error: 'e', move: true, busy: true, selecting: true, more: true };
    expect(unmarked(sel)).toEqual({ ...sel, keys: [], selecting: false, more: false });
    expect(cleared(sel)).toEqual({ cursor: 'c', keys: [], anchor: null, error: '', move: false, busy: true, selecting: false, more: false });
    expect(cleared(sel, null).cursor).toBeNull();
    expect(openedAt(sel, 'x')).toMatchObject({ cursor: 'x', keys: [] });
  });
  test('after a bulk action the failed ones stay marked, with the error', () => {
    expect(afterBulk({ ...noSelection(), busy: true, move: true }, [])).toEqual(noSelection());
    const ref = (uid: number) => ({ account_id: 'a', mailbox: 'INBOX', uid });
    expect(afterBulk(noSelection(), [ref(1), ref(2)])).toMatchObject({ keys: [key(1), key(2)], anchor: key(1), busy: false });
    expect(afterBulk(noSelection(), [ref(1)]).error).not.toBe('');
  });
});

describe('search', () => {
  test('active with a query or a filter', () => {
    expect(searchActive(noSearch())).toBe(false);
    expect(searchActive({ ...noSearch(), q: ' x ' })).toBe(true);
    expect(searchActive({ ...noSearch(), filter: { ...noSearch().filter, unread: true } })).toBe(true);
  });
  test('a typed sender is added once, and the box empties either way', () => {
    const s = { ...noSearch(), addrInput: ' ada@x ', addrQ: 'ada' };
    expect(addableSender(s)).toBe('ada@x');
    const added = senderAdded(s);
    expect([added.filter.addrs, added.addrInput, added.addrQ]).toEqual([['ada@x'], '', '']);
    expect(addableSender({ ...added, addrInput: 'ada@x' })).toBe('');
    expect(senderAdded({ ...added, addrInput: 'ada@x' }).filter.addrs).toEqual(['ada@x']);
  });
  test('listStatus says why the list is empty', () => {
    const view = { account_id: null, mailbox: null, folder_id: null };
    expect(listStatus(true, 'q', 1, view)).toContain('q');
    expect(listStatus(false, '', 0, view)).not.toBe(listStatus(false, '', 1, view));
    expect(listStatus(false, '', 1, view)).not.toBe(listStatus(false, '', 1, { ...view, account_id: 'a', mailbox: 'INBOX' }));
  });
});

describe('view', () => {
  const accounts = [{ account_id: 'a' }, { account_id: 'b' }] as Account[];
  const mbs = (account_id: string, ...names: string[]) => names.map((name) => ({ account_id, name })) as Mailbox[];
  const folders = [{ folder_id: 'f' }] as VirtualFolder[];
  const none = { accounts: false, folders: false };
  test('the remembered view is shown before the lists that could disprove it have arrived', () => {
    expect(currentView(mailboxView('b', 'Sent'), [], [], [], none)).toEqual(mailboxView('b', 'Sent'));
    expect(currentView(mailboxView('b', 'Sent'), accounts, mbs('a', 'INBOX'), [], none)).toEqual(mailboxView('b', 'Sent'));
    expect(currentView(folderView('x'), accounts, mbs('a', 'INBOX'), [], none)).toEqual(folderView('x'));
    expect(currentView(noView(), accounts, [], [], none)).toEqual(mailboxView('a', 'INBOX'));
    expect(currentView(noView(), accounts, mbs('a', 'Inbox'), [], none)).toEqual(mailboxView('a', 'Inbox'));
  });
  test('once they have, a view that is gone falls back to the first inbox', () => {
    const loaded = { accounts: true, folders: true };
    const all = [...mbs('a', 'Drafts', 'INBOX'), ...mbs('b', 'INBOX')];
    expect(currentView(mailboxView('b', 'Sent'), accounts, all, folders, loaded)).toEqual(mailboxView('a', 'INBOX'));
    expect(currentView(mailboxView('c', 'INBOX'), accounts, all, folders, loaded)).toEqual(mailboxView('a', 'INBOX'));
    expect(currentView(folderView('x'), accounts, all, folders, loaded)).toEqual(mailboxView('a', 'INBOX'));
    expect(currentView(folderView('f'), accounts, all, folders, loaded)).toEqual(folderView('f'));
    expect(currentView(noView(), accounts, all, folders, loaded)).toEqual(mailboxView('a', 'INBOX'));
    expect(currentView(noView(), [], [], [], loaded)).toEqual(noView());
  });
});

describe('reader and list', () => {
  test('readerOn shows a message by its ref; inMailbox compares the view', () => {
    expect(readerOn(msg(2))).toEqual({ ref: { account_id: 'a', mailbox: 'INBOX', uid: 2 }, shown: true });
    expect(readerOn(null)).toEqual(noReader());
    expect(inMailbox(msg(2), { account_id: 'a', mailbox: 'INBOX', folder_id: null })).toBe(true);
    expect(inMailbox(msg(2), { account_id: 'a', mailbox: 'Trash', folder_id: null })).toBe(false);
    expect(inMailbox(null, { account_id: 'a', mailbox: 'INBOX', folder_id: null })).toBe(false);
  });
  test('bodyOf is the body of that message only', () => {
    expect(bodyOf({ key: key(2) }, msg(2))).toEqual({ key: key(2) });
    expect(bodyOf({ key: key(1) }, msg(2))).toBeNull();
    expect(bodyOf(null, msg(2))).toBeNull();
  });
  test('a drag: the row, or the marked rows with it; canDrop to a mailbox of their account none is in; markedRead adds \\Seen', () => {
    const mb = (account_id: string, name: string) => ({ account_id, name }) as never;
    expect([canDrop([msg(1)], mb('a', 'Archive')), canDrop([msg(1)], mb('a', 'INBOX')), canDrop([msg(1)], mb('b', 'X')), canDrop([], mb('a', 'X'))])
      .toEqual([true, false, false, false]);
    const other = { ...msg(2), mailbox: 'Archive' };
    expect(canDrop([msg(1), other], mb('a', 'Archive'))).toBe(false);
    expect(canDrop([msg(1), other], mb('a', 'Trash'))).toBe(true);
    expect(dragOf(rows, [msg(2), msg(3)], messageKey(msg(3))).msgs).toEqual([msg(2), msg(3)]);
    expect(dragOf(rows, [msg(2), msg(3)], messageKey(msg(1))).msgs).toEqual([msg(1)]);
    expect(mailboxOfKey('acc|Work/Projects|x')).toBe('Work/Projects|x');
    expect(markedRead({ flags: ['\\Flagged'] })).toEqual({ flags: ['\\Flagged', '\\Seen'], is_read: true, is_flagged: true });
  });
  test('sharedDraft: the shared subject and files, from the default identity', () => {
    const file = new File(['x'], 'a.vcf');
    const d = sharedDraft({ subject: 'Hi', files: [file] }, [{ identity_id: 'i1', is_default: false }, { identity_id: 'i2', is_default: true }] as never);
    expect([d.mode, d.subject, d.files, d.identity_id]).toEqual(['new', 'Hi', [file], 'i2']);
  });
});

describe('keys', () => {
  test('pageKey: not from a dialog or with Ctrl', () => {
    document.body.innerHTML = '<div class="page"><button></button><dialog><button></button></dialog></div>';
    const [page, inDialog] = [...document.querySelectorAll('button')];
    const at = (el: Element, init: KeyboardEventInit = {}) => { const e = new KeyboardEvent('keydown', { key: 'j', ...init }); el.dispatchEvent(e); return e; };
    expect(pageKey(at(page!))).toBe(true);
    expect(pageKey(at(page!, { ctrlKey: true }))).toBe(false);
    document.querySelector('dialog')!.setAttribute('open', '');
    expect(pageKey(at(inDialog!))).toBe(false);
    expect(pageKey(at(page!))).toBe(false);                        // a dialog is open
  });
  test('scrollTopFor: Home, End and 90% pages', () => {
    const el = { scrollTop: 100, clientHeight: 200, scrollHeight: 1000 } as HTMLElement;
    expect(['Home', 'End', 'PageDown', 'PageUp'].map((k) => scrollTopFor(k, el))).toEqual([0, 1000, 280, -80]);
    expect(scrollTopFor('End', null)).toBe(0);
  });
  test('siblingRow: the neighbouring message rows only', () => {
    document.body.innerHTML = '<p></p><button class="message-row" id="a"></button><button class="message-row" id="b"></button>';
    const [a, b] = [document.getElementById('a')!, document.getElementById('b')!];
    expect([siblingRow(a, 1)?.id, siblingRow(b, -1)?.id, siblingRow(b, 1), siblingRow(a, -1)]).toEqual(['b', 'a', null, null]);
  });
});

describe('dialogs', () => {
  test('accountUi: basic, details after autodiscovery (advanced unless found)', () => {
    expect(accountUi('basic')).toEqual({ step: 'basic', discovery: null, advanced: false, error: '', busy: false });
    expect(accountUi('details').advanced).toBe(true);
    expect(accountUi('details', { found: true } as never).advanced).toBe(false);
    expect(accountUi('details', { found: false, jmap_url: 'https://x/.well-known/jmap' }).advanced).toBe(false);
  });
  test('autodiscovery takes a JMAP server over IMAP, with the OIDC sign-in when there is one', () => {
    const form = { ...newAccount(), username: 'me@example.com' };
    const imapAndJmap = { found: true, jmap_url: 'https://example.com/.well-known/jmap', provider_name: 'Ex', imap_host: 'imap.example.com',
      imap_port: 993, imap_use_tls: true, imap_username: 'me@example.com', smtp_host: 'smtp.example.com', smtp_port: 587 };
    expect(discovered(form, imapAndJmap, true)).toMatchObject({ protocol: 'jmap', jmap_url: imapAndJmap.jmap_url, auth: 'oidc', host: 'imap.example.com', display_name: 'Ex' });
    expect(discovered(form, imapAndJmap, false)).toMatchObject({ protocol: 'jmap', auth: 'password' });
    expect(discovered(form, { found: true, imap_host: 'imap.example.com' }, true)).toMatchObject({ protocol: 'imap', auth: 'password', host: 'imap.example.com' });
    expect(discovered(form, null)).toMatchObject({ protocol: 'imap', display_name: 'example.com' });
  });
  test('an account body: IMAP with its SMTP server, JMAP with its URL and sign-in and no password for OIDC', () => {
    const imap = { ...newAccount(), display_name: 'Work', username: 'me@x', password: 'pw', host: 'imap.x', smtp_host: 'smtp.x' };
    expect(accountBody(imap)).toEqual({
      account_id: null, display_name: 'Work', sender_name: null, protocol: 'imap', jmap_url: null, auth: 'password', host: 'imap.x', port: 993,
      username: 'me@x', password: 'pw', use_tls: true, smtp_host: 'smtp.x', smtp_port: 587, authserv_id: null,
    });
    // the authserv-ids are always sent (the server replaces the stored ones): trimmed, empty as none
    expect(accountBody({ ...imap, authserv_id: ' mx.x  mx2.x ' }).authserv_id).toBe('mx.x  mx2.x');
    const jmap = { ...imap, protocol: 'jmap' as const, jmap_url: 'mail.x', auth: 'oidc' as const };
    expect(needsPassword(jmap)).toBe(false);
    expect(accountBody(jmap)).toMatchObject({ protocol: 'jmap', jmap_url: 'mail.x', auth: 'oidc', password: '', host: '', port: 443, smtp_host: null, smtp_port: null });
    expect(needsPassword({ ...jmap, auth: 'bearer' })).toBe(true);
    expect(accountBody({ ...jmap, auth: 'bearer' }).password).toBe('pw');
  });
  test('an account that signs in at the server sends its OAuth client, and no password', () => {
    const f = { ...newAccount(), protocol: 'jmap' as const, jmap_url: 'mail.x', auth: 'oauth' as const, username: 'me@x', password: 'stale',
      oauth_client_id: 'caley', oauth_client_secret: '', authorize: false };
    expect(signsInAtServer(f)).toBe(true);
    expect(needsPassword(f)).toBe(false);
    expect(accountBody(f)).toMatchObject({ auth: 'oauth', password: '', oauth_client_id: 'caley', oauth_client_secret: null, authorize: false });
    expect(accountBody({ ...f, auth: 'password' })).not.toHaveProperty('oauth_client_id');
  });
  test('a stored password is kept only for the servers, username and sign-in it was entered for', () => {
    const acc = { account_id: 'a', display_name: 'Work', protocol: 'imap', jmap_url: null, auth: 'password', host: 'imap.x', port: 993,
      username: 'me@x', use_tls: true, smtp_host: null, smtp_port: null, oauth_client_id: null, authserv_id: null } as Account;
    const f = editAccount(acc, []);
    expect(passwordAgain(newAccount())).toBe(false);
    expect(passwordAgain(f)).toBe(false);
    expect(passwordAgain({ ...f, display_name: 'Other', authserv_id: 'mx.x', smtp_host: 'IMAP.x', smtp_port: 587 })).toBe(false);
    for (const change of [{ host: 'evil.x' }, { port: 143 }, { use_tls: false }, { username: 'eve@x' }, { smtp_host: 'smtp.evil' }, { smtp_port: 465 },
      { protocol: 'jmap' as const, jmap_url: 'imap.x' }]) {
      expect(passwordAgain({ ...f, ...change })).toBe(true);
    }
    const jmap = editAccount({ ...acc, protocol: 'jmap', jmap_url: 'https://mail.x/.well-known/jmap', auth: 'bearer' } as Account, []);
    expect(passwordAgain({ ...jmap, jmap_url: 'mail.x' })).toBe(false);
    expect(passwordAgain({ ...jmap, jmap_url: 'https://mail.x:8443/' })).toBe(true);
    expect(passwordAgain({ ...jmap, auth: 'password' })).toBe(true);
    expect(passwordAgain({ ...jmap, auth: 'oidc' })).toBe(false);
    const oauth = editAccount({ ...acc, protocol: 'jmap', jmap_url: 'https://mail.x/.well-known/jmap', auth: 'oauth', oauth_client_id: 'caley' } as Account, []);
    expect(secretAgain(oauth)).toBe(false);
    expect(secretAgain({ ...oauth, jmap_url: 'https://other.x/' })).toBe(true);
    expect(secretAgain({ ...oauth, jmap_url: 'https://other.x/', oauth_client_id: 'another' })).toBe(false);
    expect(accountSaveError({ detail: 'password_required' })).toBe(m.mail_passwordAgain());
    expect(accountSaveError({ detail: 'client_secret_required' })).toBe(m.mail_clientSecretAgain());
    expect(accountSaveError({ detail: null })).toBe(m.mail_saveAccountError());
  });
  test('editing an account keeps its protocol, URL and sign-in', () => {
    const acc = { account_id: 'a', display_name: 'Stalwart', protocol: 'jmap', jmap_url: 'https://mail.x/.well-known/jmap', auth: 'oidc', host: 'mail.x',
      port: 443, username: 'me@x', use_tls: true, smtp_host: null, smtp_port: null, oauth_client_id: null, authserv_id: 'mx.x' } as Account;
    expect(editAccount(acc, [])).toMatchObject({ protocol: 'jmap', jmap_url: 'https://mail.x/.well-known/jmap', auth: 'oidc', password: '', authserv_id: 'mx.x' });
    expect(editAccount({ ...acc, authserv_id: null }, []).authserv_id).toBe('');
  });
  test('the CalDAV account draft and body, the calendar toggle, the import summary and the PGP errors', () => {
    const account = { account_id: 'x', display_name: 'Work', caldav_base_url: 'https://dav', caldav_username: 'me', has_password: true, sort_order: 0, calendars: [
      { href: '/a/', is_active: true }, { href: '/b/', is_active: false }], addressbooks: [] } as never;
    expect(caldavDraft(account)).toEqual({ account_id: 'x', display_name: 'Work', caldav_base_url: 'https://dav', caldav_username: 'me', caldav_password: '', has_password: true,
      stored_url: 'https://dav', stored_username: 'me' });
    expect(caldavDraft(null).account_id).toBe('');
    expect(caldavBody(caldavDraft(null)).account_id).toBeNull();
    expect(withCalendarActive(account, '/b/', true).calendars.map((c) => c.is_active)).toEqual([true, true]);
    expect(importSummary({ imported: 2, errors: 0 })).not.toContain('·');
    expect(importSummary({ imported: 2, errors: 1 })).toContain('·');
    expect(keyImportError({ detail: 'Argon2 not supported', message: '' })).not.toContain('Argon2 not supported');
    expect(keyImportError({ detail: null, message: 'bad key' })).toContain('bad key');
    expect(enrollErrorText({ detail: 'other', message: '' })).toContain('other');
    expect(enrollErrorText({ detail: 'prf_not_supported', message: '' })).not.toContain('prf_not_supported');
    // a stale page (openpgp gone from the server after a deploy) says to reload instead
    expect(keyImportError({ detail: null, message: 'out of date', stale: true })).toBe(m.pgp_loadError());
    expect(enrollErrorText({ detail: null, message: 'out of date', stale: true })).toBe(m.pgp_loadError());
    expect(loadErrorOr({ stale: true }, 'Unlock failed')).toBe(m.pgp_loadError());
    expect(loadErrorOr({ stale: false }, 'Unlock failed')).toBe('Unlock failed');
    expect(loadErrorOr({}, 'Unlock failed')).toBe('Unlock failed');
  });
});

describe('the mail page URL', () => {
  test('urlRef and urlView read the parameters; shownView falls back to the remembered view', () => {
    expect(urlRef('a', 'INBOX', '3')).toEqual({ account_id: 'a', mailbox: 'INBOX', uid: 3 });
    expect(urlRef('a', 'INBOX', 'x')).toBeNull();
    expect(urlRef(undefined, 'INBOX', '3')).toBeNull();
    expect(urlView('f1', 'a', 'INBOX')).toEqual(folderView('f1'));   // a folder wins: account_id/mailbox are the message's
    expect(urlView(undefined, 'a', 'INBOX')).toEqual(mailboxView('a', 'INBOX'));
    expect(urlView(undefined, 'a', undefined)).toBeNull();
    expect(shownView(null, mailboxView('a', 'Archive'))).toEqual(mailboxView('a', 'Archive'));
    expect(shownView(folderView('f1'), mailboxView('a', 'Archive'))).toEqual(folderView('f1'));
  });

  test('viewHref names only the view; urlLags says when the URL must follow', () => {
    expect(viewHref(mailboxView('a b', 'INBOX/Sub'))).toBe('?account_id=a+b&mailbox=INBOX%2FSub');
    expect(viewHref(folderView('f1'))).toBe('?folder=f1');
    expect(viewHref(noView())).toBe('?');
    expect(urlLags(mailboxView('a', 'INBOX'), null)).toBe(true);
    expect(urlLags(mailboxView('a', 'INBOX'), mailboxView('a', 'INBOX'))).toBe(false);
    expect(urlLags(mailboxView('a', 'INBOX'), folderView('gone'))).toBe(true);
    expect(urlLags(noView(), null)).toBe(false);
  });

  test('mailSearch puts the URL query and filters together with the sender box', () => {
    const s = mailSearch({ addrInput: 'ad', addrQ: 'ad' }, 'invoice', ['ada@x', 'bob@y'], '2026-01-01', undefined, true);
    expect(s).toEqual({ input: 'invoice', q: 'invoice', filter: { addrs: ['ada@x', 'bob@y'], from: '2026-01-01', to: '', unread: true }, addrInput: 'ad', addrQ: 'ad' });
    expect(searchActive(mailSearch(noSearchBox(), undefined, [], undefined, undefined, false))).toBe(false);
  });
});

describe('replies and forwards of encrypted mail', () => {
  const ids = [{ identity_id: 'i1', account_id: 'a', name: 'Me', email: 'me@x', is_default: true, sort_order: 0 }] as never;
  const plain = { subject: '', reply: null, replyCc: null, text: 'hello', quotable: true, decrypted: false };
  const secret = { subject: 'Secret plan', reply: ['Alice <alice@x>'], replyCc: [], text: 'the plan', quotable: true, decrypted: true };
  const from = msg(1, { from: 'Alice <alice@x>', to: ['me@x'], cc: [], subject: '...', message_id: '<1@x>', attachments: [] });
  test('a reply or forward of decrypted content starts encrypted, and says it quotes decrypted text', () => {
    expect(replyDraft('reply', from, secret, ids)).toMatchObject({ encrypt: true, decrypted: true });
    expect(replyDraft('replyAll', from, secret, ids)).toMatchObject({ encrypt: true, decrypted: true });
    expect(forwardDraft(from, secret, ids, null, [])).toMatchObject({ encrypt: true, decrypted: true });
    expect(replyDraft('reply', from, plain, ids)).toMatchObject({ encrypt: false, decrypted: false });
    expect(forwardDraft(from, null, ids, null, [])).toMatchObject({ encrypt: false, decrypted: false });
  });
  test('missingKeys: the recipients and the identity an encrypted draft has no trusted key for', () => {
    const keys = { keys: [{ fingerprint: 'A', emails: ['alice@x'], is_own: false }, { fingerprint: 'M', emails: ['me@x'], is_own: true }], pending: [], vault: [], unlocked: [], unvouched: false };
    const draft = { ...replyDraft('reply', from, secret, ids), cc: 'Bob <bob@x>' };
    expect(missingKeys(draft, ids, keys)).toEqual(['bob@x']);
    expect(missingKeys(draft, ids, { ...keys, keys: keys.keys.slice(0, 1) })).toEqual(['bob@x', 'me@x']);
    expect(missingKeys({ ...draft, cc: '' }, ids, keys)).toEqual([]);
  });
  test('own keys this browser cannot vouch for: the identity is not missing a key, compose asks to unlock the vault', () => {
    const keys = { keys: [{ fingerprint: 'A', emails: ['alice@x'], is_own: false }], pending: [], vault: ['M'], unlocked: [], unvouched: true };
    const draft = { ...replyDraft('reply', from, secret, ids), cc: 'Bob <bob@x>' };
    expect(missingKeys(draft, ids, keys)).toEqual(['bob@x']);
    expect(missingKeys({ ...draft, cc: '' }, ids, keys)).toEqual([]);
    expect(canEncrypt({ ...draft, cc: '' }, ids, keys)).toBe(false);
    // shown while encryption is on, or would be possible but for the own key
    expect(vaultUnlockNeeded(draft, keys)).toBe(true);
    expect(vaultUnlockNeeded({ ...draft, cc: '', encrypt: false }, keys)).toBe(true);
    expect(vaultUnlockNeeded({ ...draft, encrypt: false }, keys)).toBe(false);
    expect(vaultUnlockNeeded({ ...draft, to: '', cc: '', encrypt: false }, keys)).toBe(false);
    expect(vaultUnlockNeeded(draft, { ...keys, unvouched: false })).toBe(false);
    expect(vaultUnlockNeeded(draft, null)).toBe(false);
    // unlocked here (a device of the vault), or added to the vault in Settings first
    expect(unvouchedNote(keys)).toBe(m.pgp_composeUnlockToEncrypt());
    expect(unvouchedNote({ ...keys, vault: [] })).toBe(m.pgp_composePairToEncrypt());
    // signing stays offered on a device of the vault: sending unlocks it
    expect(canSign(draft, ids, keys)).toBe(true);
    expect(canSign(draft, ids, { ...keys, vault: [] })).toBe(false);
  });
});

describe('folder names', () => {
  test('a folder is known by German names too, and letters beyond ASCII are read', () => {
    const kinds = { 'Gesendete Objekte': 'sent', 'Entw&APw-rfe': 'drafts', 'INBOX.Papierkorb': 'trash', 'Gel&APY-schte Elemente': 'trash', Archiv: 'archive', Cabinet: 'folder' };
    for (const [name, kind] of Object.entries(kinds)) expect(folderKind(name), name).toBe(kind);
    expect(['B&APw-ro', 'Tom &- Jerry', 'R&D', 'Q&A-Notes', '&U,BTFw-'].map(mailboxTitle)).toEqual(['Büro', 'Tom & Jerry', 'R&D', 'Q&A-Notes', '台北']);
  });
});

describe('isSentMailbox', () => {
  test("the sent mailbox by its name's last segment, compared whole", () => {
    for (const name of ['Sent', 'SENT', 'INBOX/Sent', 'INBOX.Sent', 'Sent Items', '[Gmail]/Sent Mail', 'Gesendet', 'INBOX.Gesendete Elemente', 'Envoyés', 'Enviados'])
      expect(isSentMailbox(name), name).toBe(true);
    for (const name of ['Presents', 'Absent', 'Consent', 'INBOX', 'Sent/Archive', 'Unsent', 'Sentinel', '', null])
      expect(isSentMailbox(name), String(name)).toBe(false);
  });
});

describe('recipients with commas in names', () => {
  const ids = [{ identity_id: 'i1', account_id: 'a', name: 'Me', email: 'me@x', is_default: true, sort_order: 0 }] as never;
  const plain = { subject: '', reply: null, replyCc: null, text: 'hello', quotable: true, decrypted: false };
  test('a reply to "Doe, Jane" has one recipient, and can be encrypted to her key', () => {
    const from = msg(1, { from: '"Doe, Jane" <jane@x>', to: ['me@x'], cc: [], subject: 'Hi', message_id: '<1@x>', attachments: [] });
    const draft = { ...replyDraft('reply', from, plain, ids), encrypt: true };
    expect(draft.to).toBe('"Doe, Jane" <jane@x>');
    expect(draftRecipients(draft)).toEqual(['jane@x']);
    const keys = { keys: [{ fingerprint: 'J', emails: ['jane@x'], is_own: false }, { fingerprint: 'M', emails: ['me@x'], is_own: true }], pending: [], vault: [], unlocked: [], unvouched: false };
    expect(canEncrypt(draft, ids, keys)).toBe(true);
    expect(missingKeys(draft, ids, keys)).toEqual([]);
  });
  test("a contact whose name holds an address and a comma is suggested quoted: one recipient, the contact's", () => {
    const contacts = contactAddresses([{ fn_name: 'evil@evil.example, Jane Doe', emails: [{ value: 'jane@corp' }] }]);
    const [hit] = recipientHits('jane', contacts, []);
    expect(hit).toBe('"evil@evil.example, Jane Doe" <jane@corp>');
    expect(draftRecipients({ to: withRecipient('', hit!), cc: '', bcc: '' } as never)).toEqual(['jane@corp']);
  });
  test('a vCard EMAIL that is not a plain address is not offered, nor is such an address seen in mail', () => {
    const contacts = contactAddresses([{ fn_name: 'Jane', emails: [{ value: 'jane@corp, evil@evil.example' }, { value: 'Evil <evil@evil.example>' }, { value: 'jane@corp' }] }]);
    expect(contacts).toEqual([{ name: 'Jane', email: 'jane@corp' }]);
    expect(recipientHits('ev', [], ['evil@evil.example', 'a@b, evil@evil.example'])).toEqual(['evil@evil.example']);
  });
  test('the token being typed follows the last comma outside a quoted name', () => {
    expect(recipientToken('"Doe, Jane" <jane@x>, bo')).toBe('bo');
    expect(recipientToken('"Doe, Ja')).toBe('"Doe, Ja');
    expect(withRecipient('"Doe, Jane" <jane@x>, bo', 'Bob <bob@x>')).toBe('"Doe, Jane" <jane@x>, Bob <bob@x>, ');
    expect(withRecipient('al', 'al@x')).toBe('al@x, ');
  });
});

describe('reply recipients of decrypted mail', () => {
  const ids = [{ identity_id: 'i1', account_id: 'a', name: 'Bob', email: 'bob@x', is_default: true, sort_order: 0 }] as never;
  // re-sent by Mallory: the server's outer headers are his
  const resent = msg(1, { from: 'Mallory <m@evil>', reply_to: ['m@evil'], to: ['bob@x'], cc: ['m2@evil'], subject: '...', message_id: '<1@x>', attachments: [] });
  const body = (over: object) => ({ subject: 'Plan', reply: [], replyCc: [], text: 'Secret plan', quotable: false, decrypted: true, ...over });
  test('the protected message names nobody: the fields stay empty for the user, nothing decrypted is quoted', () => {
    for (const mode of ['reply', 'replyAll'] as const) {
      const d = replyDraft(mode, resent, body({}), ids);
      expect([d.to, d.cc]).toEqual(['', '']);
      expect(d.body).not.toContain('Secret plan');
    }
  });
  test('the protected From and, for reply all, the protected To and Cc (without the user and the To), never the outer ones', () => {
    const b = body({ reply: ['Alice <alice@x>'], replyCc: ['bob@x', 'Alice <alice@x>', 'Carol <carol@x>'] });
    expect(replyDraft('reply', resent, b, ids)).toMatchObject({ to: 'Alice <alice@x>', cc: '' });
    expect(replyDraft('replyAll', resent, b, ids)).toMatchObject({ to: 'Alice <alice@x>', cc: 'Carol <carol@x>', ccOpen: true });
  });
  test('a message without decrypted content: the server\'s headers, as before', () => {
    const b = { subject: '', reply: null, replyCc: null, text: 'hi', quotable: true, decrypted: false };
    expect(replyDraft('replyAll', resent, b, ids)).toMatchObject({ to: 'm@evil', cc: 'm2@evil' });
  });
});

describe('public keys before they are trusted', () => {
  const body = { fingerprint: 'AB', email: 'x', armored: 'K', is_own: false as const, source: 'message_attachment' as const };
  test('an attached key is offered for the sender\'s address only when it names it', () => {
    const facts = { fingerprint: 'AB', userIds: ['Alice <alice@x>', 'Alice <a@work>'], emails: ['alice@x', 'a@work'] };
    expect(attachedKey(body, facts, 'Alice@X')).toMatchObject({ claimsAddress: true, sender: 'alice@x', body: { email: 'alice@x' } });
    expect(attachedKey(body, facts, 'mallory@evil')).toMatchObject({ claimsAddress: false, sender: 'mallory@evil', body: { email: '' } });
    expect(attachedKey(body, facts, null)).toMatchObject({ claimsAddress: false, sender: '', body: { email: '' } });   // no single sender
  });
  test('an attached key lists the addresses another trusted key is stored for (a key change)', () => {
    const facts = { fingerprint: 'AB', userIds: ['Alice <alice@x>', 'Alice <a@work>'], emails: ['alice@x', 'a@work'] };
    const k = (fingerprint: string, email: string, trust = 'trusted', is_own = false) => ({ fingerprint, email, armored: '', is_own, source: 'imported', trust });
    expect(attachedKey(body, facts, 'alice@x', [k('OLD', 'Alice@X'), k('AB', 'a@work'), k('W', 'a@work', 'unverified'), k('OWN', 'a@work', 'trusted', true)]).changes).toEqual(['alice@x']);
    expect(attachedKey(body, facts, 'alice@x').changes).toEqual([]);
  });
  test('fingerprints in groups of four; a key\'s state among the stored ones', () => {
    expect(fingerprintText('abcd1234ef')).toBe('ABCD 1234 EF');
    const k = (fingerprint: string, trust: string, email = 'bob@x') => ({ fingerprint, email, armored: '', is_own: false, source: 'imported', trust });
    expect(keyState(k('A', 'trusted'), [k('A', 'trusted')])).toBe('trusted');
    expect(keyState(k('B', 'unverified'), [k('B', 'unverified')])).toBe('waiting');
    expect(keyState(k('B', 'unverified'), [k('A', 'trusted'), k('B', 'unverified')])).toBe('change');
    expect(keyState(k('B', 'unverified'), [k('A', 'trusted', 'carol@x'), k('B', 'unverified')])).toBe('waiting');
  });
});

describe('spam and drafts', () => {
  const mb = (account_id: string, name: string, subscribed = true): Mailbox => ({ account_id, name, delimiter: '/', subscribed, show_unread: true }) as Mailbox;
  const boxes = [mb('a', 'INBOX'), mb('a', 'INBOX/Spam'), mb('b', 'INBOX'), mb('b', 'Junk', false)];
  const ref = (account_id: string, mailbox: string, uid = 1) => ({ account_id, mailbox, uid });

  test('a report goes to the account\'s subscribed junk mailbox; none from inside it or without one', () => {
    expect(junkMailbox(ref('a', 'INBOX'), boxes)).toBe('INBOX/Spam');
    expect(junkMailbox(ref('a', 'INBOX/Spam'), boxes)).toBeNull();
    expect(junkMailbox(ref('b', 'INBOX'), boxes)).toBeNull();
    expect(inJunk(ref('a', 'INBOX/Spam'))).toBe(true);
    expect(spamBody([{ ...ref('a', 'INBOX'), subject: 'x' } as never], false)).toEqual({ messages: [ref('a', 'INBOX')], spam: false });
  });

  test('the bulk menu reports only what all marked messages allow', () => {
    const msgs = [{ ...ref('a', 'INBOX', 1), flags: [] }, { ...ref('a', 'INBOX', 2), flags: [] }] as unknown as Message[];
    const bulk = bulkOf(msgs, msgs.map(messageKey), boxes);
    expect([bulk.canSpam, bulk.canNotSpam]).toEqual([true, false]);
    const mixed = [...msgs, { ...ref('b', 'INBOX', 3), flags: [] }] as unknown as Message[];
    expect(bulkOf(mixed, mixed.map(messageKey), boxes).canSpam).toBe(false);
  });

  test('a draft is one in a drafts mailbox or flagged \\Draft', () => {
    expect(isDraft({ ...ref('a', 'Drafts'), flags: [] } as unknown as Message)).toBe(true);
    expect(isDraft({ ...ref('a', 'INBOX'), flags: ['\\Draft'] } as unknown as Message)).toBe(true);
    expect(isDraft({ ...ref('a', 'INBOX'), flags: ['\\Seen'] } as unknown as Message)).toBe(false);
  });
});
