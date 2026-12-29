// Takes the place where a photo was taken out of its file, and nothing else, before it is encrypted: hazel-cms does that for
// the files it can read (its hazel-cms-images/src/location.rs, which this follows; change both). The position is in the EXIF
// data (a TIFF structure with a directory of its own for GPS) and may be again in the XMP data (XML). Both are blanked where
// they are, so the picture and all else in the file stay as they were. In a PNG text may be compressed: XMP and EXIF kept that way are left out.

const GPS = 0x8825;
const SIZES: Record<number, number> = { 1: 1, 2: 1, 6: 1, 7: 1, 3: 2, 8: 2, 4: 4, 9: 4, 11: 4, 13: 4, 5: 8, 10: 8, 12: 8 };

const ascii = (text: string) => [...text].map((c) => c.charCodeAt(0));
const begins = (bytes: Uint8Array, at: number, what: readonly number[]) => what.every((b, i) => bytes[at + i] === b);
const PNG = [0x89, ...ascii('PNG\r\n\x1a\n')];
const LITTLE = ascii('II*\0'), BIG = ascii('MM\0*');
const NAMES = ['GPS', 'Gps', 'Latitude', 'Longitude'].map(ascii);
const RAW_PROFILE = ascii('Raw profile type '), PACKED_XMP = ascii('XML:com.adobe.xmp\0\x01');

/** The file without its position; the same bytes when it has none. */
export function withoutLocation(file: Uint8Array): Uint8Array {
  if (begins(file, 0, PNG)) return png(file);
  const out = file.slice();
  return blank(out) ? out : file;
}

function blank(bytes: Uint8Array): boolean {
  let found = false;
  // (a file may hold several pictures, each with its own data: a preview, or the brightness map of an HDR photo)
  for (let at = 0; at + 8 < bytes.length; at++) {
    const b = bytes[at];
    if (b === 0x49 && begins(bytes, at, LITTLE)) found = exif(bytes.subarray(at), true) || found;
    else if (b === 0x4d && begins(bytes, at, BIG)) found = exif(bytes.subarray(at), false) || found;
    else if (b === 0x3a) found = xmp(bytes, at) || found;
  }
  return found;
}

/** Blanks the GPS directory of the TIFF structure that `t` begins with; false when there is no sound one, or no position in it. */
function exif(t: Uint8Array, little: boolean): boolean {
  const view = new DataView(t.buffer, t.byteOffset, t.byteLength);
  // the entries of a directory: where each stands, its tag and the size of its value
  const entries = (at: number): { at: number; tag: number; size: number }[] => {
    const count = view.getUint16(at, little);
    if (count < 1 || count > 1000) throw new RangeError('no directory');
    return Array.from({ length: count }, (_, i) => {
      const entry = at + 2 + i * 12, size = SIZES[view.getUint16(entry + 2, little)];
      if (!size) throw new RangeError('no directory');
      return { at: entry, tag: view.getUint16(entry, little), size: view.getUint32(entry + 4, little) * size };
    });
  };
  try {
    const link = entries(view.getUint32(4, little)).find((e) => e.tag === GPS);
    if (!link) return false;
    const gps = view.getUint32(link.at + 8, little), all = entries(gps);
    // (the last entry whole, before anything is changed)
    view.getUint32(all.at(-1)!.at + 8, little);
    for (const e of all) {
      const from = e.size > 4 ? view.getUint32(e.at + 8, little) : t.length;
      if (from + e.size <= t.length) t.fill(0, from, from + e.size);
    }
    t.fill(0, gps, gps + 2 + all.length * 12);
    return true;
  } catch (e) {
    // (past the end: four bytes that look like such a structure's start are nothing rare in a large file)
    if (e instanceof RangeError) return false;
    throw e;
  }
}

const isName = (b: number | undefined) => b !== undefined && ((b >= 48 && b <= 57) || (b >= 65 && b <= 90) || (b >= 97 && b <= 122) || b === 45 || b === 95);
const isSpace = (b: number) => b === 32 || (b >= 9 && b <= 13);

/** Blanks `exif:GPSLatitude="…"` or `<exif:GPSLatitude>…</exif:GPSLatitude>` around the colon at `at`, also as drones write it. */
function xmp(bytes: Uint8Array, at: number): boolean {
  const LONGEST = 500;
  if (!NAMES.some((n) => begins(bytes, at + 1, n))) return false;
  let from = at, after = at + 1;
  while (at - from < LONGEST && isName(bytes[from - 1])) from--;
  while (after - at <= LONGEST && isName(bytes[after])) after++;
  if (from === at || from === 0) return false;
  const text = bytes.subarray(after, after + LONGEST);
  let to: number;
  if (bytes[from - 1] === 0x3c) {
    const end = [0x3c, 0x2f, ...bytes.subarray(from, after), 0x3e];
    const i = text.findIndex((_, j) => begins(text, j, end));
    if (i < 0) return false;
    from--;
    to = after + i + end.length;
  } else {
    const open = text.findIndex((b) => !isSpace(b) && b !== 0x3d), quote = text[open];
    if (open < 0 || (quote !== 0x22 && quote !== 0x27) || !text.subarray(0, open).includes(0x3d)) return false;
    const close = text.indexOf(quote, open + 1);
    if (close < 0) return false;
    to = after + close + 1;
  }
  // (text has no such bytes: this is no XMP)
  if (bytes.subarray(from, to).some((b) => b < 9)) return false;
  bytes.fill(32, from, to);
  return true;
}

/** A PNG is a row of chunks (length, name, data, checksum). */
function png(file: Uint8Array): Uint8Array {
  const parts: Uint8Array[] = [file.subarray(0, PNG.length)];
  const view = new DataView(file.buffer, file.byteOffset, file.byteLength);
  let at = PNG.length, found = false;
  while (at + 12 <= file.length) {
    const size = view.getUint32(at) + 12;
    // (cut off, or no chunk: the rest stays as it is)
    if (at + size > file.length) break;
    const kind = String.fromCharCode(...file.subarray(at + 4, at + 8)), data = file.subarray(at + 8, at + size - 4);
    // (such a raw profile can also be the colours')
    const packed = kind === 'zTXt' || kind === 'tEXt' ? begins(data, 0, RAW_PROFILE) && !begins(data, RAW_PROFILE.length, ascii('ic')) : kind === 'iTXt' && begins(data, 0, PACKED_XMP);
    if (packed) found = true;
    else {
      const chunk = file.slice(at, at + size);
      if (['eXIf', 'iTXt', 'tEXt'].includes(kind) && blank(chunk.subarray(8, size - 4))) {
        found = true;
        new DataView(chunk.buffer).setUint32(size - 4, checksum(chunk.subarray(4, size - 4)));
      }
      parts.push(chunk);
    }
    at += size;
  }
  if (!found) return file;
  parts.push(file.subarray(at));
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let to = 0;
  for (const p of parts) {
    out.set(p, to);
    to += p.length;
  }
  return out;
}

/** PNG's checksum (CRC-32), over a chunk's name and data. */
function checksum(bytes: Uint8Array): number {
  let sum = ~0;
  for (const b of bytes) {
    sum ^= b;
    for (let i = 0; i < 8; i++) sum = sum & 1 ? (sum >>> 1) ^ 0xedb88320 : sum >>> 1;
  }
  return ~sum >>> 0;
}
