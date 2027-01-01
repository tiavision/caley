/** The bytes of the open message's decrypted attachments, by file name (key import, calendar import, the wiki): the
 *  server has only the ciphertext. Kept and dropped with what the reader shows (src/actions/mail.ts). */
export const decryptedFiles = new Map<string, Uint8Array>();

/** The name for another file of that name (`image-2.png`), as the server tells a mail's attachments apart. */
export function nameApart(name: string, taken: { has(name: string): boolean }): string {
  const dot = name.lastIndexOf('.');
  const [stem, ext] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ''];
  let free = name;
  for (let n = 2; taken.has(free); n++) free = `${stem}-${n}${ext}`;
  return free;
}
