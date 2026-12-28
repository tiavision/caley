/** The bytes of the open message's decrypted attachments, by file name (key import, calendar import, the wiki): the
 *  server has only the ciphertext. Kept and dropped with what the reader shows (src/actions/mail.ts). */
export const decryptedFiles = new Map<string, Uint8Array>();
