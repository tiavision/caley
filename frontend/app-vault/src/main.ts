// The vault, encrypted mail, signatures and encrypted wikis for the Android app: the web's steps (src/lib/pgp,
// src/actions/mail.ts, src/lib/sealed-wiki.ts), each asked for by name (`run`) with JSON in and out. Nothing here is shown and nothing decrypted is kept past lock().
import { give } from './bridge.ts';
import * as live from './live.ts';
import type { CallContext } from '@tiaforge-ui/sinter';
import * as mail from '../../src/actions/mail.ts';
import type { ReaderBody } from '../../src/actions/mail.ts';
import { decryptedFiles } from '../../src/lib/decrypted-files.ts';
import {
  attachmentUrl, canEncrypt, canSign, forwardDraft, missingKeys, pgpBadgeLabel, replyDraft, shownAttachments, signs, unvouchedNote, vaultUnlockNeeded, waitingKeys,
  type ComposeDraft, type ComposeMode, type Identity, type MessageRef,
} from '../../src/lib/mail.ts';
import * as steps from '../../src/lib/pgp/vault-steps.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import { b64uDecode, b64uEncode, randomBytes } from '../../src/lib/pgp/kek.ts';
import * as files from '../../src/lib/sealed-files.ts';
import { beforePieces } from '../../src/lib/sealed-pieces.ts';
import { newSlug, sealPiecesHead, unsealPiecesHead } from '../../src/lib/sealed.ts';
import { withKeys } from '../../src/lib/sealed-wiki.ts';
import { post } from '../../src/lib/wiki-upload.ts';
import * as wiki from '../../src/lib/sealed-wiki.ts';
import { sealedFileUrl, wikiLockText, wikiSpaceId } from '../../src/lib/wiki.ts';

const ctx = (): CallContext => ({
  signal: new AbortController().signal,
  request: async (url: string, init?: { method?: string; body?: unknown; headers?: Record<string, string> }) => {
    const form = init?.body instanceof FormData;
    const res = await fetch(url, {
      method: init?.method ?? 'GET',
      headers: { ...init?.headers, ...(init?.body === undefined || form ? {} : { 'Content-Type': 'application/json' }) },
      ...(init?.body === undefined ? {} : { body: form ? init.body as FormData : JSON.stringify(init.body) }),
    });
    const text = await res.text();
    if (!res.ok) throw Object.assign(new Error(`${res.status} ${text.slice(0, 200)}`), { status: res.status, body: parsed(text) });
    return text ? JSON.parse(text) : null;
  },
}) as unknown as CallContext;

function parsed(text: string): unknown {
  try { return JSON.parse(text); } catch { return null; }
}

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
  // (one that failed, or waits for the vault to say whose key it is, is read again the next time)
  if (!body.error && !body.ownKey) last = { key, body };
  return body;
}

const badges = (all: string[]) => all.map((id) => ({ id, text: pgpBadgeLabel(id) }));

function shown(b: ReaderBody) {
  return {
    parts: (b.mode === 'html' ? b.parts : b.textParts).map((p) => ({ ...p, mark: p.mark && pgpBadgeLabel(p.mark), cids: b.cids?.[p.id] ?? {} })),
    encrypted: b.encrypted, decrypted: b.decrypted, signed: b.signed, locked: b.locked, badges: badges(b.badges), ownKey: b.ownKey ?? '', sender: b.sender, subject: b.subject,
    text: b.text, error: b.error, pending: b.pending, wholeSize: b.wholeSize,
    files: b.files.map((f) => ({ name: f.filename, type: f.content_type, size: f.size, risky: !!f.risk })),
    /** the server's list without what only carries the encryption */
    attachments: shownAttachments(b.message, b.encrypted).map((a) => a.filename),
  };
}

type Draft = Omit<ComposeDraft, 'files' | 'pictures'>;
const full = (d: Partial<Draft>): ComposeDraft => ({
  mode: 'new', identity_id: '', to: '', cc: '', bcc: '', subject: '', body: '', signature: null, ccOpen: false, in_reply_to: null, references: null,
  originalHtml: null, originalText: null, originalRef: null, files: [], pictures: [], encrypt: false, decrypted: false, sign: false, signOptOut: false, message_id: null, forwards: null, ...d,
});

const local = (v: steps.VaultView) => v.active.find((d) => d.local);

async function status() {
  const v = await steps.status();
  return { exists: v.exists, unlocked: v.unlocked, member: !!local(v), waiting: v.pairingSas, keys: v.keys.map((k) => k.identities[0]?.userID ?? k.fingerprint), devices: v.active.length };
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
  async lock() { last = null; live.locked(); mail.wipe(); await steps.lock(); return null; },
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
  async send({ draft, files, identities }: { draft: Draft; files: { name: string; type: string; url: string; /** a picture in the text */ cid?: string }[]; identities: Identity[] }) {
    const sent = await Promise.all(files.map(async ({ cid, ...f }) => ({ cid, file: new File([await (await fetch(f.url)).blob()], f.name, { type: f.type }) })));
    const pictures = sent.flatMap(({ cid, file }) => (cid ? [{ cid, file }] : []));
    // the vault as it is now; signing or a key not known yet may need it open
    if (!mail.unlocked() && (draft.sign || draft.encrypt)) await calls.unlock().catch((e: unknown) => { if (draft.sign) throw e; });
    return mail.send({ ...full(draft), files: sent.filter((f) => !f.cid).map((f) => f.file), pictures }, identities, draft.sign, ctx());
  },
  /** whether an encrypted wiki opens with the open vault, or why not; `confirmed`: the fingerprint of the key the user accepted */
  async wikiLock({ space, confirmed }: { space: string; confirmed?: string }) {
    const { lock, asked } = await wiki.lockOf(space, ctx(), confirmed);
    return {
      lock, text: wikiLockText(lock),
      asked: asked && { name: asked.name, email: asked.email, fingerprint: asked.fingerprint, users: asked.userIds, change: asked.change ? m.sealed_keyChange({ name: asked.name }) : '', compare: m.sealed_compare(), accept: m.sealed_trustAndOpen() },
    };
  },
  async wikiTree({ space }: { space: string }) { return { items: await wiki.tree(space, ctx()) }; },
  /** a page as it is stored: the app reads its Markdown itself */
  async wikiPage({ space, id }: { space: string; id: string }) {
    const { md: _, published_at, ...page } = await wiki.read(id, space, ctx());
    return { ...page, updated_at: published_at };
  },
  async wikiSearch({ space, q }: { space: string; q: string }) { return { items: await wiki.search(q, space, ctx()) }; },
  async wikiAdd({ space, parent, title, body }: { space: string; parent: string; title: string; body: string }) { return wiki.add(parent, { title, body }, space, ctx()); },
  /** only what changed is given; a 409 when the page is not at `rev` any more */
  async wikiSave({ space, id, rev, title, body, stage }: { space: string; id: string; rev: number; title?: string; body?: string; /** '' takes it away */ stage?: string }) {
    return wiki.change(id, rev, { title, body, stage: stage === undefined ? undefined : stage || null }, space, ctx());
  },
  async wikiLinks({ space, id }: { space: string; id: string }) { return { items: await wiki.linkedFrom(id, space, ctx()) }; },
  /** `parent`, `after`: '' the wiki's top, the first place */
  async wikiMove({ space, id, parent, after }: { space: string; id: string; parent: string; after: string }) { await wiki.move(id, parent, after, space, ctx()); },
  async wikiDelete({ space, ids }: { space: string; ids: string[] }) { await wiki.remove(ids, space, ctx()); },
  async wikiVersions({ space, id }: { space: string; id: string }) { return { items: await wiki.versions(id, space, ctx()) }; },
  async wikiVersion({ space, id, rev }: { space: string; id: string; rev: number }) { return wiki.version(id, rev, space, ctx()); },
  async wikiRestore({ space, id, old, rev }: { space: string; id: string; old: number; rev: number }) { return wiki.restore(id, old, rev, space, ctx()); },
  async wikiTrash({ space }: { space: string }) { return { items: await wiki.trash(space, ctx()) }; },
  async wikiUntrash({ space, item }: { space: string; item: string }) { return wiki.untrash(item, space, ctx()); },
  async wikiErase({ space, item }: { space: string; item: string }) { await wiki.erase(item, space, ctx()); },
  /** encrypts and uploads a file of at most 20 MB, which the app lends at `from` (`/file/<n>`) */
  async wikiUpload({ space, name, type, from }: { space: string; name: string; type: string; from: string }) {
    const { url, mime_type } = await files.upload(new File([await (await fetch(from)).blob()], name, { type }), space, ctx(), post);
    return { url, mime_type };
  },
  /** what stands before a larger file, whose pieces the app encrypts itself (SealedPieces.kt); `again`: the server said the wiki has a newer key */
  async wikiPiecesHead({ space, name, size, again }: { space: string; name: string; size: number; again: boolean }) {
    const slug = newSlug(), key = randomBytes(32);
    let changed = again;
    return withKeys(space, ctx(), async (ring) => {
      if (changed) {
        changed = false;
        throw Object.assign(new Error('409'), { status: 409, body: { code: 'wiki_key_changed' } });
      }
      const head = await sealPiecesHead(ring.keys, wikiSpaceId(space)!, slug, { name, size, key });
      return { name: `${slug}.sealed`, before: b64uEncode(beforePieces(head)), key: b64uEncode(key), generation: ring.generation };
    });
  },
  /** what the head of such a file says */
  async wikiPiecesOpen({ space, url, head }: { space: string; url: string; head: string }) {
    const slug = sealedFileUrl(url)!.name;
    const { name, size, key } = await withKeys(space, ctx(), ({ keys }) => unsealPiecesHead(keys, wikiSpaceId(space)!, slug, b64uDecode(head)));
    return { name, size, key: b64uEncode(key) };
  },
  /** a file that is not in pieces: its bytes as chunk()s under the call's id */
  async wikiFile({ space, url }: { space: string; url: string }, id: string) {
    const { name, type, data } = await files.open(url, space);
    give(id, new Uint8Array(await data.arrayBuffer()));
    return { name, type };
  },
  /** a page written together with others (live.ts): what happens comes as app.live() */
  async wikiLiveOpen(what: live.Opening) { live.open(what, ctx()); },
  async wikiLiveEdit(edit: live.Edit) { live.edit(edit); },
  async wikiLivePoint(at: { no: number; seen: number; at: live.Place }) { live.point(at); },
  /** somebody may have saved the page: it comes as an event */
  async wikiLivePage() { await live.look(ctx()); },
  async wikiLiveSave(edit: live.Edit) { return live.save(edit, ctx()); },
  async wikiLiveDiscard(edit: live.Edit & { all: boolean }) { return live.discard(edit, ctx()); },
  async wikiLiveClose({ live: id }: { live: string }) { live.close(id); },
};

/** What went wrong, for the app: a wiki's refused request by its status, the rest in words. */
function trouble(call: string, e: unknown): string {
  const { status } = e as { status?: unknown };
  if (call.startsWith('wiki') && typeof status === 'number') return `http ${status}`;
  return e instanceof Error ? (e.name === 'NotAllowedError' ? 'refused' : e.message) : String(e);
}

declare global { interface Window { run: (id: string, name: keyof typeof calls, args: string) => void } }

window.run = (id, name, args) => {
  const call = calls[name] as (args: unknown, id: string) => Promise<unknown>;
  call(JSON.parse(args), id).then(
    (result) => window.app.done(id, null, JSON.stringify(result ?? null)),
    (e: unknown) => window.app.done(id, trouble(name, e), 'null'),
  );
};

window.app.ready();
