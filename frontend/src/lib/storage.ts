// File storages connected by WebDAV and files sent as links (backend/src/storage.rs): for the settings page, compose
// (src/components/email-compose.html), <storage-files> and <file-link>. Pure, exported to templates through
// src/sinter.helpers.ts.
import { m } from '@tiaforge-ui/sinter/messages';
import { dateFormat } from './date-format.ts';
import type { ComposeDraft } from './mail.ts';
import { picturesIn } from './mail-pictures.ts';
import { humanSize } from './mailUtils.ts';

export interface FileStorage {
  storage_id: string;
  display_name: string;
  base_url: string;
  username: string;
  /** the folder for files sent as links; null: this storage takes none */
  link_folder: string | null;
}

export interface StorageEntry {
  name: string;
  path: string;
  folder: boolean;
  size: number | null;
  modified: number | null;
}

export interface SharedFile {
  id: string;
  url: string;
  name: string;
  size: number;
  created_at: number;
  expires_at: number;
  password: string | null;
  storage: string;
}

type RequestError = { status?: number | null; detail?: string | null };

// ── Settings: the dialog of a storage ────────────────────────────────────────

/** The storage dialog (POST /api/storage); storage_id '' adds one. */
export interface StorageDraft {
  storage_id: string;
  display_name: string;
  base_url: string;
  username: string;
  password: string;
  links: boolean;
  link_folder: string;
  /** the URL and username the dialog was opened with: the stored password is kept only for those */
  stored: { base_url: string; username: string } | null;
}

/** `first`: no other storage takes files for links yet, so a new one does. */
export function storageDraft(storage: FileStorage | null, first: boolean): StorageDraft {
  return {
    storage_id: storage?.storage_id ?? '', display_name: storage?.display_name ?? '', base_url: storage?.base_url ?? '',
    username: storage?.username ?? '', password: '', links: storage ? !!storage.link_folder : first,
    link_folder: storage?.link_folder ?? m.storage_folderDefault(),
    stored: storage && { base_url: storage.base_url, username: storage.username },
  };
}

function origin(url: string): string | null {
  try {
    return new URL(url.trim()).origin;
  } catch {
    return null;
  }
}

/** Whether the password has to be entered: for a new storage, and when the server or the username changed. */
export function storagePasswordNeeded(d: StorageDraft): boolean {
  const now = origin(d.base_url);
  return !d.stored || !now || now !== origin(d.stored.base_url) || d.username !== d.stored.username;
}

export function storageBody(d: StorageDraft) {
  return {
    storage_id: d.storage_id || null, display_name: d.display_name, base_url: d.base_url, username: d.username,
    password: d.password, link_folder: d.links ? d.link_folder : null,
  };
}

export function storageSaveError(error: RequestError): string {
  switch (error.detail) {
    case 'password_required': return m.settings_passwordAgain();
    case 'sign_in_refused': return m.storage_signInRefused();
    case 'no_webdav': return m.storage_noWebdav();
    case 'bad_folder': return m.storage_badFolder();
    case 'folder_refused': return m.storage_folderRefused();
    case 'too_many': return m.storage_tooMany();
    default: return error.status === 400 && error.detail ? m.storage_failedWith({ why: error.detail }) : m.event_error();
  }
}

/** Why a storage did not do what was asked (reading it, or putting a file on it). */
export function storageError(error: RequestError): string {
  switch (error.detail) {
    case 'storage_refused': return m.storage_refused();
    case 'storage_full': return m.storage_full();
    case 'storage_too_large': return m.storage_tooLarge();
    case 'no_link_storage': return m.storage_noLinks();
    case 'not_found': return m.storage_notFound();
    default: return m.storage_failed();
  }
}

// ── Choosing files on a storage ──────────────────────────────────────────────

/** What <storage-files> shows, and what was ticked; it starts anew each time it opens. */
export function storagePick(open: boolean) {
  return { open, path: '', q: '', ticked: [] as StorageEntry[], busy: false, error: '' };
}

/** The folders above and including `path`, the storage itself first. */
export function storageCrumbs(name: string, path: string): { name: string; path: string }[] {
  const parts = path.split('/').filter(Boolean);
  return [{ name, path: '' }, ...parts.map((part, i) => ({ name: part, path: parts.slice(0, i + 1).join('/') }))];
}

export function entriesMatching(entries: StorageEntry[], q: string): StorageEntry[] {
  const words = q.trim().toLowerCase();
  return words ? entries.filter((e) => e.name.toLowerCase().includes(words)) : entries;
}

export function toggledEntry(ticked: StorageEntry[], entry: StorageEntry): StorageEntry[] {
  return ticked.some((e) => e.path === entry.path) ? ticked.filter((e) => e.path !== entry.path) : [...ticked, entry];
}

/** A file's size and when it was changed, as a list says it. */
export function entryNote(entry: StorageEntry): string {
  const day = entry.modified === null ? '' : dateFormat(undefined, { dateStyle: 'medium' }).format(entry.modified * 1000);
  return [entry.size === null ? '' : humanSize(entry.size), day].filter(Boolean).join(' · ');
}

// ── What fits in a mail ──────────────────────────────────────────────────────

const MB = 1024 * 1024;

/** What the server takes as one message (backend/src/email/send.rs: 36 MB for the request around it too). */
export const MAX_MESSAGE_BYTES = 36 * MB - 64 * 1024;

/** From how much on attachments are offered as links: many mail servers refuse less than Caley sends. */
const LINKS_FROM = 5 * MB;

/**
 * How much the attachments may have in all: in a mail they are base64 (37 % more with its line breaks), in an encrypted
 * one twice (the message is compressed first, which most large files gain nothing from). The text and the original's pictures need some of it too; what is left is known only when it is sent.
 */
export function filesMax(draft: Pick<ComposeDraft, 'encrypt'>): number {
  return (draft.encrypt ? 18 : 25) * MB;
}

const sum = (files: File[]) => files.reduce((n, f) => n + f.size, 0);

type Carried = Pick<ComposeDraft, 'files' | 'body' | 'pictures'>;

/** What a mail carries: its attachments and the pictures in its text. */
const carried = (draft: Carried) => sum([...draft.files, ...picturesIn(draft).map((p) => p.file)]);

export function filesTooLarge(draft: Carried & Pick<ComposeDraft, 'encrypt'>): boolean {
  return carried(draft) > filesMax(draft);
}

/** Whether to offer links for the attachments instead: well below what a mail holds. */
export function filesLarge(draft: Carried): boolean {
  return draft.files.length > 0 && carried(draft) > LINKS_FROM;
}

export function filesTooLargeText(draft: Carried & Pick<ComposeDraft, 'encrypt'>): string {
  const size = humanSize(carried(draft));
  return filesTooLarge(draft) ? m.mail_filesTooLarge({ size, max: humanSize(filesMax(draft)) }) : m.mail_filesLarge({ size });
}

/** The files to send as links so that what is left is no longer large: the largest first. */
export function filesForLinks(draft: Carried): File[] {
  const links: File[] = [];
  let left = carried(draft);
  for (const file of [...draft.files].sort((a, b) => b.size - a.size)) {
    if (left <= LINKS_FROM) break;
    links.push(file);
    left -= file.size;
  }
  return links;
}

export function withoutFiles(files: File[], gone: File[]): File[] {
  return files.filter((f) => !gone.includes(f));
}

// ── Files of a mail on their way to being links ──────────────────────────────

export interface LinkWork {
  /** wanted as links from an encrypted mail: not before the user has agreed */
  asked: File[];
  linking: File[];
  /** the links made since the mail was opened or saved last: withdrawn when it is discarded */
  uploaded: string[];
}

export function noLinkWork(): LinkWork {
  return { asked: [], linking: [], uploaded: [] };
}

/** `files` are to go as links: at once, or, from an encrypted mail (`draft`; null once the user agreed), asked about first. */
export function linksWanted(work: LinkWork, files: File[], draft: Pick<ComposeDraft, 'encrypt' | 'decrypted'> | null): LinkWork {
  if (draft?.encrypt || draft?.decrypted) return { ...work, asked: files };
  return { ...work, asked: [], linking: [...work.linking, ...files] };
}

export function linkUploaded(work: LinkWork, file: File, link: SharedFile): LinkWork {
  return { ...work, linking: withoutFiles(work.linking, [file]), uploaded: [...work.uploaded, link.id] };
}

// ── Links in a mail's text ───────────────────────────────────────────────────

export function linkDay(file: SharedFile): string {
  return dateFormat(undefined, { dateStyle: 'long' }).format(file.expires_at * 1000);
}

/** What stands behind a link in the mail. */
function linkNote(file: SharedFile): string {
  return ` (${m.mail_linkNote({ size: humanSize(file.size), date: linkDay(file) })})`;
}

/** A file's link as Markdown, for the mail's text: its name, size and until when it is there (never its password). */
export function linkMarkdown(file: SharedFile): string {
  const name = file.name.replace(/[\\`*_{}[\]<>()#+!|~&]/g, '\\$&');
  return `[${name}](${file.url})${linkNote(file)}`;
}

/** The text without a file's link and what stands behind it. */
export function withoutLink(body: string, file: SharedFile): string {
  const url = file.url.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return body
    .replace(new RegExp(`\\[(?:\\\\.|[^\\]\\\\])*\\]\\(<?${url}>?\\)|<?${url}>?`, 'g'), '\0')
    .replaceAll(`\0${linkNote(file)}`, '')
    .replaceAll('\0', '')
    .replace(/\n{3,}/g, '\n\n')
    .replace(/^\n+/, '');
}

/** The text once a link lasts longer or shorter: its date with it. */
export function withLinkChanged(body: string, before: SharedFile | null, now: SharedFile): string {
  return before ? body.replaceAll(`(${now.url})${linkNote(before)}`, `(${now.url})${linkNote(now)}`) : body;
}

// ── A link's dialog (<file-link>) ────────────────────────────────────────────

export interface LinkDraft {
  id: string;
  /** the last day it works, YYYY-MM-DD */
  until: string;
  was: string;
  password: string;
}

const isoDay = (at: number) => {
  const d = new Date(at);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
};

export function linkDraft(file: SharedFile | null): LinkDraft | null {
  if (!file) return null;
  const until = isoDay(file.expires_at * 1000);
  return { id: file.id, until, was: until, password: file.password ?? '' };
}

/** The days a link may last until, from tomorrow to a year ahead. */
export function linkDays(now: Date): { min: string; max: string } {
  return { min: isoDay(+now + 86_400_000), max: isoDay(+now + 364 * 86_400_000) };
}

/** PATCH /api/storage/link: the days from now that reach the day chosen, only when another one was. */
export function linkBody(d: LinkDraft, now: Date) {
  const until = new Date(`${d.until}T23:59:59`).getTime();
  const days = d.until === d.was ? null : Math.min(365, Math.max(1, Math.floor((until - +now) / 86_400_000)));
  return { id: d.id, days, password: d.password.trim() };
}
