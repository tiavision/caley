// The `files` actions: files on the user's storages (WebDAV, backend/src/storage.rs) as attachments, and links to files in
// the mail being written (src/lib/storage.ts).
import { insertMarkdown } from '@tiavision/sinter-richtext';
import type { CallContext } from '@tiaforge-ui/sinter';
import { apiFetch } from '../lib/api.ts';
import { linkMarkdown, type SharedFile, type StorageEntry } from '../lib/storage.ts';

/** What a file is by its name: a storage's answer never says it (always a download), and a mail's reader wants to know. */
const TYPES: Record<string, string> = {
  pdf: 'application/pdf', txt: 'text/plain', csv: 'text/csv', md: 'text/markdown', ics: 'text/calendar', vcf: 'text/vcard', zip: 'application/zip',
  png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp', svg: 'image/svg+xml',
  mp3: 'audio/mpeg', m4a: 'audio/mp4', mp4: 'video/mp4',
  doc: 'application/msword', xls: 'application/vnd.ms-excel', ppt: 'application/vnd.ms-powerpoint',
  docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  xlsx: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  pptx: 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
  odt: 'application/vnd.oasis.opendocument.text', ods: 'application/vnd.oasis.opendocument.spreadsheet',
};

/** Reads files from a storage, to attach them. */
export async function fetchFiles(storageId: string, entries: StorageEntry[]): Promise<File[]> {
  const files: File[] = [];
  for (const { name, path } of entries) {
    const query = new URLSearchParams({ storage_id: storageId, path });
    const response = await apiFetch(`/api/storage/file?${query}`);
    // (the server's code, which the page has words for: storageError)
    if (!response.ok) throw new Error(((await response.json().catch(() => null)) as { error?: string } | null)?.error ?? 'storage_failed');
    const blob = await response.blob();
    files.push(new File([blob], name, { type: TYPES[name.split('.').pop()!.toLowerCase()] ?? 'application/octet-stream' }));
  }
  return files;
}

/** Puts a file's link into the mail being written, at the cursor. */
export async function insertLink(file: SharedFile): Promise<boolean> {
  return await insertMarkdown(document.getElementById('email-text'), linkMarkdown(file), { block: true });
}

/** Withdraws links and deletes their files; one that is gone already is fine. */
export async function withdraw(ids: string[], ctx: CallContext): Promise<null> {
  await Promise.allSettled(ids.map((id) => ctx.request(`/api/storage/link?id=${encodeURIComponent(id)}`, { method: 'DELETE' })));
  return null;
}
