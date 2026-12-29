// @vitest-environment node
// (the same cases as hazel-cms's own, crates/hazel-cms-images/src/location.rs)
import { expect, test } from 'vitest';
import { withoutLocation } from './photo-location.ts';

const text = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0));
const read = (b: Uint8Array) => Array.from(b, (c) => String.fromCharCode(c)).join('');
const join = (...parts: Uint8Array[]) => Uint8Array.from(parts.flatMap((p) => [...p]));

/** EXIF with a camera's name and a position (latitude 52° 31' 12"), which begins at byte 62. */
function tiff(little: boolean): Uint8Array {
  const v = new DataView(new ArrayBuffer(86));
  const s = (at: number, n: number) => v.setUint16(at, n, little), l = (at: number, n: number) => v.setUint32(at, n, little);
  const entry = (at: number, [tag, kind, count, value]: number[]) => { s(at, tag!); s(at + 2, kind!); l(at + 4, count!); l(at + 8, value!); };
  const t = new Uint8Array(v.buffer);
  t.set(text(little ? 'II*\0' : 'MM\0*'));
  l(4, 8);
  s(8, 2);
  entry(10, [0x010f, 2, 6, 38]);
  entry(22, [0x8825, 4, 1, 44]);
  t.set(text('Canon\0'), 38);
  s(44, 1);
  entry(46, [2, 5, 3, 62]);
  [52, 1, 31, 1, 12, 1].forEach((n, i) => l(62 + i * 4, n));
  return t;
}

test.each([true, false])('EXIF loses only the position (little endian: %s)', (little) => {
  const t = tiff(little), file = join(text('\xff\xd8before Exif\0\0'), t, text('II*\0 the picture MM\0*'));
  const out = withoutLocation(file), at = 15;
  expect(read(out)).toContain('Canon');
  expect(read(out.subarray(0, at + 44))).toBe(read(file.subarray(0, at + 44)));
  expect(out.subarray(at + 44, at + 58).every((b) => !b) && out.subarray(at + 62, at + 86).every((b) => !b)).toBe(true);
  expect(read(out.subarray(at + 86))).toBe(read(file.subarray(at + 86)));
  expect(withoutLocation(out)).toBe(out);
});

test('XMP loses only the position', () => {
  const file = `<rdf:Description exif:GPSLatitude="52,31.2N" dc:rights="Me" drone-dji:Longitude = '13.4'>
    <exif:GPSLongitude>13,24.1E</exif:GPSLongitude><dc:title>GPSLatitude: a poem</dc:title></rdf:Description>`;
  const out = read(withoutLocation(text(file)));
  expect(out).toHaveLength(file.length);
  expect(out).not.toMatch(/52,31|13\.4|13,24/);
  expect(out).toContain('dc:rights="Me"');
  expect(out).toContain('<dc:title>GPSLatitude: a poem</dc:title></rdf:Description>');
});

test('a PNG stays sound', () => {
  // (a chunk of no data has the checksum every PNG ends with)
  const end = Uint8Array.from([0, 0, 0, 0, ...text('IEND'), 0xae, 0x42, 0x60, 0x82]);
  const chunk = (kind: string, data: Uint8Array) => join(Uint8Array.from([0, 0, 0, data.length]), text(kind), data, new Uint8Array(4));
  const start = text('\x89PNG\r\n\x1a\n');
  expect(withoutLocation(join(start, end))).toHaveLength(20);
  const file = join(start, chunk('eXIf', tiff(false)), chunk('iTXt', text('XML:com.adobe.xmp\0\x01\0\0\0packed')), chunk('tEXt', text('Raw profile type icc\0colours')), end);
  const out = withoutLocation(file);
  expect(read(out)).toContain('Canon');
  expect(read(out)).toContain('colours');
  expect(read(out)).not.toContain('packed');
  expect(read(out).endsWith(read(end))).toBe(true);
  expect(out.subarray(16 + 62, 16 + 86).every((b) => !b)).toBe(true);
  // (the checksum written anew, as zlib.crc32 gives it)
  expect(new DataView(out.buffer).getUint32(16 + 86)).toBe(crc(out.subarray(12, 16 + 86)));
});

test('broken data is left alone', () => {
  for (const broken of ['II*\0\xff\xff\xff\xff\0\0\0\0', 'II*\0', '', '\x89PNG\r\n\x1a\n\xff\xff\xff\xffeXIf', ':GPS', '<a:GPS']) {
    expect(read(withoutLocation(text(broken)))).toBe(broken);
  }
  for (let n = 0; n < 86; n++) expect(withoutLocation(tiff(true).slice(0, n))).toHaveLength(n);
});

function crc(bytes: Uint8Array): number {
  const table = Array.from({ length: 256 }, (_, n) => { for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1; return n; });
  return (bytes.reduce((c, b) => table[(c ^ b) & 255]! ^ (c >>> 8), 0xffffffff) ^ 0xffffffff) >>> 0;
}
