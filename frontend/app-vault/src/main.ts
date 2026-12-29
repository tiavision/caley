// The vault, encrypted mail and signatures for the Android app: the web's steps (src/lib/pgp, src/actions/mail.ts), each
// asked for by name (`run`) with JSON in and out. Nothing here is shown and nothing decrypted is kept past lock().
import { give } from './bridge.ts';
import type { CallContext } from '@tiaforge-ui/sinter';
import * as mail from '../../src/actions/mail.ts';
import type { ReaderBody } from '../../src/actions/mail.ts';
import { decryptedFiles } from '../../src/lib/decrypted-files.ts';
import {
  attachmentUrl, canEncrypt, canSign, forwardDraft, missingKeys, pgpBadgeLabel, replyDraft, shownAttachments, signs, unvouchedNote, vaultUnlockNeeded, waitingKeys,
  type ComposeDraft, type ComposeMode, type Identity, type MessageRef,
} from '../../src/lib/mail.ts';
import * as steps from '../../src/lib/pgp/vault-steps.ts';

const ctx = (): CallContext => ({
  signal: new AbortController().signal,
  request: async (url: string, init?: { method?: string; body?: unknown }) => {
    const form = init?.body instanceof FormData;
    const res = await fetch(url, { method: init?.method ?? 'GET', ...(init?.body === undefined ? {} : form ? { body: init.body as FormData } : { body: JSON.stringify(init.body), headers: { 'Content-Type': 'application/json' } }) });
    if (!res.ok) throw new Error(`${res.status} ${(await res.text()).slice(0, 200)}`);
    const text = await res.text();
    return text ? JSON.parse(text) : null;
  },
}) as unknown as CallContext;

/** A mail, and what its reader asked for: its signature checked over large attachments, parts in it opened. */
interface Asked extends MessageRef { whole?: boolean; open?: { step: string; id: string }[] }

/** what was read last, so that a file or an answer does not read the mail again */
let last: { key: string; body: ReaderBody } | null = null;

async function read(ref: Asked): Promise<ReaderBody> {
  const key = JSON.stringify([ref.account_id, ref.mailbox, ref.uid, ref.whole, ref.open, mail.unlocked()]);
  if (last?.key === key) return last.body;
  last = null;
  let body = await mail.body(ref, ctx());
  if (ref.open?.length || ref.whole) {
    for (const p of ref.open ?? []) mail.openPart(ref, p.step, p.id);
    if (ref.whole) mail.verify(ref);
    body = await mail.body(ref, ctx());
  }
  // (one that failed is read again the next time)
  if (!body.error) last = { key, body };
  return body;
}

const badges = (all: string[]) => all.map((id) => ({ id, text: pgpBadgeLabel(id) }));

function shown(b: ReaderBody) {
  return {
    parts: (b.mode === 'html' ? b.parts : b.textParts).map((p) => ({ ...p, mark: p.mark && pgpBadgeLabel(p.mark), cids: b.cids?.[p.id] ?? {} })),
    encrypted: b.encrypted, decrypted: b.decrypted, signed: b.signed, locked: b.locked, badges: badges(b.badges), sender: b.sender, subject: b.subject,
    text: b.text, error: b.error, pending: b.pending, wholeSize: b.wholeSize,
    files: b.files.map((f) => ({ name: f.filename, type: f.content_type, size: f.size, risky: !!f.risk })),
    /** the server's list without what only carries the encryption */
    attachments: shownAttachments(b.message, b.encrypted).map((a) => a.filename),
  };
}

type Draft = Omit<ComposeDraft, 'files'>;
const full = (d: Partial<Draft>): ComposeDraft => ({
  mode: 'new', identity_id: '', to: '', cc: '', bcc: '', subject: '', body: '', ccOpen: false, in_reply_to: null, references: null,
  originalHtml: null, originalText: null, originalRef: null, files: [], encrypt: false, decrypted: false, sign: false, signOptOut: false, message_id: null, ...d,
});

const local = (v: steps.VaultView) => v.active.find((d) => d.local);

async function status() {
  const v = await steps.status();
  return { exists: v.exists, unlocked: v.unlocked, member: !!local(v), waiting: v.pairingSas, keys: v.keys.map((k) => k.identities[0] ?? k.fingerprint), devices: v.active.length };
}

const calls = {
  status,
  /** makes the phone's passkey and asks for it to be let into the vault: a browser that has it open approves it */
  async join({ name }: { name: string }) { await steps.register(name); return status(); },
  async unlock() {
    const v = await steps.status();
    const device = local(v);
    // (not let in, or no longer: the app shows how it stands)
    if (device && !v.unlocked) await steps.unlock(device.cred_id);
    return status();
  },
  async lock() { last = null; mail.wipe(); await steps.lock(); return null; },
  async read(ref: Asked) { return shown(await read(ref)); },
  /** a decrypted file's bytes: chunk()s under the call's id */
  async file({ ref, name }: { ref: Asked; name: string }, id: string) {
    await read(ref);
    const data = decryptedFiles.get(name);
    if (!data) throw new Error('no such file');
    give(id, data);
    return null;
  },
  /** a reply or a forward, by the web's rules for what may be quoted and who is answered */
  async answer({ ref, mode, identities }: { ref: Asked; mode: ComposeMode; identities: Identity[] }) {
    const b = await read(ref);
    const html = await mail.original(b, mode !== 'forward');
    const draft = mode === 'forward' ? forwardDraft(b.message, b, identities, html, []) : replyDraft(mode as 'reply' | 'replyAll', b.message, b, identities, html);
    return { ...draft, files: mode === 'forward' ? b.files.map((f) => f.filename) : [] };
  },
  /** what can be done with a draft: `note` says why not */
  async check({ draft, identities }: { draft: Partial<Draft>; identities: Identity[] }) {
    const keys = await mail.composeKeys();
    const d = full(draft);
    const missing = missingKeys(d, identities, keys);
    return {
      encrypt: canEncrypt(d, identities, keys), sign: canSign(d, identities, keys), signs: signs(d, identities, keys), missing,
      waiting: waitingKeys(d, keys).map((k) => k.email), note: vaultUnlockNeeded(d, keys) ? unvouchedNote(keys) : '',
    };
  },
  /** signs and encrypts as the draft says, and sends; `files` are the page's own requests (`/file/<n>`) */
  async send({ draft, files, identities }: { draft: Draft; files: { name: string; type: string; url: string }[]; identities: Identity[] }) {
    const attached = await Promise.all(files.map(async (f) => new File([await (await fetch(f.url)).blob()], f.name, { type: f.type })));
    // the vault as it is now; signing or a key not known yet may need it open
    if (!mail.unlocked() && (draft.sign || draft.encrypt)) await calls.unlock().catch((e: unknown) => { if (draft.sign) throw e; });
    return mail.send({ ...full(draft), files: attached }, identities, draft.sign, ctx());
  },
};

declare global { interface Window { run: (id: string, name: keyof typeof calls, args: string) => void } }

window.run = (id, name, args) => {
  const call = calls[name] as (args: unknown, id: string) => Promise<unknown>;
  call(JSON.parse(args), id).then(
    (result) => window.app.done(id, null, JSON.stringify(result ?? null)),
    (e: unknown) => window.app.done(id, e instanceof Error ? (e.name === 'NotAllowedError' ? 'refused' : e.message) : String(e), 'null'),
  );
};

window.app.ready();
