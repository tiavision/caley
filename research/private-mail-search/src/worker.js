// The device's side: opens the sealed texts, keeps an encrypted index (SQLite with FTS5 in the browser's private files)
// and searches it. One run per index kind: 'words' (stems, as Caley's index today) or 'trigram' (any part of a word).
import factory from '@journeyapps/wa-sqlite/dist/mc-wa-sqlite.mjs';
import * as SQLite from '@journeyapps/wa-sqlite';
import { AccessHandlePoolVFS } from '@journeyapps/wa-sqlite/src/examples/AccessHandlePoolVFS.js';
import { ml_kem768 } from '@noble/post-quantum/ml-kem.js';
import { stemmer, WORD } from './words.js';

const subtle = crypto.subtle, td = new TextDecoder(), t0 = () => performance.now();
const bytes = (b64) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
const say = (type, data) => postMessage({ type, ...data });

async function opener(info) {
  const ecdh = await subtle.importKey('jwk', info.key.ecdh, { name: 'ECDH', namedCurve: 'P-256' }, false, ['deriveBits']);
  const kem = ml_kem768.keygen(bytes(info.key.kem));
  return async (b) => {
    const from = await subtle.importKey('raw', b.subarray(0, 65), { name: 'ECDH', namedCurve: 'P-256' }, false, []);
    const shared = new Uint8Array(await subtle.deriveBits({ name: 'ECDH', public: from }, ecdh, 256));
    const secret = ml_kem768.decapsulate(b.subarray(65, 65 + 1088), kem.secretKey);
    const both = new Uint8Array(64); both.set(secret); both.set(shared, 32);
    const material = await subtle.importKey('raw', both, 'HKDF', false, ['deriveKey']);
    const key = await subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(32), info: new TextEncoder().encode('search-test') }, material, { name: 'AES-GCM', length: 256 }, false, ['decrypt']);
    const plain = await subtle.decrypt({ name: 'AES-GCM', iv: new Uint8Array(12) }, key, b.subarray(65 + 1088));
    return JSON.parse(await new Response(new Blob([plain]).stream().pipeThrough(new DecompressionStream('deflate-raw'))).text());
  };
}

const DIR = 'mail-search-test', FILE = 'index.db';
// (in Caley: kept in the vault, or encrypted for it)
const DB_KEY = '00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff';

async function open({ cipher = true } = {}) {
  const wasm = await factory({ locateFile: (f) => new URL(f, self.location.href).href }), sqlite3 = SQLite.Factory(wasm);
  const root = await (await navigator.storage.getDirectory()).getDirectoryHandle(DIR, { create: true });
  const vfs = await AccessHandlePoolVFS.create('pool', wasm, { getRoot: () => root });
  await vfs.isReady();
  sqlite3.vfs_register(vfs, true);
  const db = await sqlite3.open_v2(FILE, undefined, cipher ? 'multipleciphers-pool' : 'pool');
  const run = async (sql, params) => {
    const rows = [];
    for await (const st of sqlite3.statements(db, sql)) {
      if (params) sqlite3.bind_collection(st, params);
      while (await sqlite3.step(st) === SQLite.SQLITE_ROW) rows.push(sqlite3.row(st));
    }
    return rows;
  };
  if (cipher) await run(`PRAGMA cipher='chacha20'; PRAGMA key="x'${DB_KEY}'"`);
  await run('PRAGMA journal_mode=TRUNCATE; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-32000');
  return { sqlite3, db, run, wasm, close: async () => { await sqlite3.close(db); await vfs.close(); } };
}
async function wipe() {
  await (await navigator.storage.getDirectory()).removeEntry(DIR, { recursive: true }).catch(() => {});
}
async function kept(dir) {
  dir ??= await (await navigator.storage.getDirectory()).getDirectoryHandle(DIR);
  const files = [];
  for await (const f of dir.values()) files.push(...(f.kind === 'directory' ? await kept(f) : [await f.getFile()]));
  return files;
}
const onDisk = async () => (await kept()).reduce((n, f) => n + f.size, 0);
/** Whether the first bytes of the kept files give away that it is a database, or any of the texts. */
async function readable() {
  for (const file of await kept()) {
    for (let at = 0; at < file.size; at += 8 << 20) {
      const s = td.decode(await file.slice(at, at + (8 << 20) + 64).arrayBuffer());
      if (s.includes('SQLite format 3') || s.includes('@family.example') || s.includes('zaunkonigfederhalt')) return true;
    }
  }
  return false;
}

const quoted = (s) => `"${s.replaceAll('"', '""')}"`;
const LIST = `SELECT m.id, m.date, m.sender, m.subject, m.start FROM (SELECT rowid AS r FROM fts WHERE fts MATCH ? ORDER BY rowid DESC LIMIT 50) JOIN mail m ON m.id = r ORDER BY m.id DESC`;

async function build(info, { kind, cipher, batches }) {
  await wipe();
  const read = await opener(info), d = await open({ cipher }), stem = stemmer(), words = kind === 'words';
  await d.run(`CREATE TABLE mail(id INTEGER PRIMARY KEY, date INTEGER, sender TEXT, subject TEXT, start TEXT);
    CREATE VIRTUAL TABLE fts USING fts5(subject, body, sender, recipients, content='', contentless_delete=1,
      tokenize='${words ? 'unicode61 remove_diacritics 2' : 'trigram remove_diacritics 1'}', detail=${words ? 'column' : 'full'}${words ? ", prefix='1 2 3'" : ''})`);
  const as = words ? (s) => { let out = ''; for (const w of s.match(WORD) ?? []) out += stem(w) + ' '; return out; } : (s) => s;
  const spent = { load: 0, unseal: 0, words: 0, index: 0, tidy: 0 }, start = t0();
  let mails = 0, longest = 0, usable = 0;
  const putMail = [], putText = [];
  for await (const s of d.sqlite3.statements(d.db, 'INSERT INTO mail VALUES(?,?,?,?,?)', { unscoped: true })) putMail.push(s);
  for await (const s of d.sqlite3.statements(d.db, 'INSERT INTO fts(rowid, subject, body, sender, recipients) VALUES(?,?,?,?,?)', { unscoped: true })) putText.push(s);
  const put = async (st, values) => { d.sqlite3.bind_collection(st, values); await d.sqlite3.step(st); await d.sqlite3.reset(st); };
  const fetched = (n) => fetch(`data/${n}.bin`).then((r) => r.arrayBuffer());
  let next = fetched(0);
  for (let n = 0; n < batches; n++) {
    let t = t0();
    const b = new Uint8Array(await next); if (n + 1 < batches) next = fetched(n + 1);
    spent.load += t0() - t; t = t0();
    const list = await read(b);
    spent.unseal += t0() - t; t = t0();
    // (ascending within a batch: FTS5 writes out what it holds whenever a rowid is not above the last one)
    const rows = list.map((m) => [m.id, as(m.subject), as(m.text), as(m.from), as(m.to)]);
    spent.words += t0() - t; t = t0();
    await d.run('BEGIN');
    for (const m of list) await put(putMail[0], [m.id, m.date, m.from, m.subject, m.text.slice(0, 150)]);
    for (const r of rows) await put(putText[0], r);
    await d.run('COMMIT');
    const took = t0() - t;
    spent.index += took; longest = Math.max(longest, took);
    mails += list.length;
    if (!usable && mails >= Math.min(5000, info.count)) usable = t0() - start;
    if (n % 10 === 9 || n === batches - 1) say('progress', { kind, mails });
  }
  const t = t0();
  await d.run(`INSERT INTO fts(fts) VALUES('optimize')`);
  spent.tidy = t0() - t;
  await d.sqlite3.finalize(putMail[0]); await d.sqlite3.finalize(putText[0]);
  const total = t0() - start, memory = d.wasm.HEAPU8.length;
  await d.close();
  return { mails, total, usable, longest, spent, memory, disk: await onDisk(), readable: await readable() };
}

const median = (a) => [...a].sort((x, y) => x - y)[a.length >> 1];
/** Opens the index as a page does after the unlock, then searches: each once cold-ish (first) and then the median of 7. */
async function search(info, { kind, cipher, full }) {
  let t = t0();
  const d = await open({ cipher }), stem = stemmer(), out = [];
  const opened = t0() - t;
  const time = async (what, q, match, should) => {
    const times = [];
    let rows;
    for (let i = 0; i < 8; i++) { const t = t0(); rows = await d.run(LIST, [match]); times.push(t0() - t); }
    const t = t0(), [[found]] = await d.run('SELECT count(*) FROM fts WHERE fts MATCH ?', [match]), counted = t0() - t;
    out.push({ what, q, first: times[0], usual: median(times.slice(1)), counted, found, should: full ? should : null, shown: rows.length });
  };
  if (kind === 'words') {
    for (const [what, q] of info.searches) await time(what, q, q.split(' ').map((w) => `${quoted(stem(w))}*`).join(' '), info.expected[q]);
    // Parts of words without a trigram index: the words of the index that hold the part (read once), then a search for those.
    t = t0();
    await d.run(`CREATE VIRTUAL TABLE temp.terms USING fts5vocab('main', 'fts', 'row')`);
    const terms = (await d.run('SELECT term, doc FROM temp.terms')).filter(([w]) => w.length > 3);
    const vocabulary = { words: terms.length, read: t0() - t };
    for (const p of Object.keys(info.inside)) {
      const t = t0(), low = stem(p), having = terms.filter(([w]) => w.includes(low)).sort((a, b) => b[1] - a[1]), scan = t0() - t;
      if (!having.length) { out.push({ what: 'part of a word', q: p, none: true }); continue; }
      await time(`part of a word (${having.length} words have it, the ${Math.min(having.length, 200)} most used searched, ${scan.toFixed(0)} ms to find them)`, p, having.slice(0, 200).map(([w]) => quoted(w)).join(' OR '), null);
    }
    await d.close();
    return { opened, searches: out, vocabulary };
  }
  for (const [p, n] of Object.entries(info.inside)) await time('part of a word', p, quoted(p), n);
  await time('two words', 'Hotel Buchung', '"Hotel" "Buchung"', null);
  await time('one common word', 'Rechnung', '"Rechnung"', null);
  await d.close();
  return { opened, searches: out };
}

/** A mail that arrives, and one that is deleted, in the finished index. */
async function upkeep(info, { kind, cipher }) {
  const d = await open({ cipher }), stem = stemmer(), times = [], gone = [];
  const as = kind === 'words' ? (s) => (s.match(WORD) ?? []).map(stem).join(' ') : (s) => s;
  for (let i = 1; i <= 20; i++) {
    const t = t0(), id = info.count + i;
    await d.run('BEGIN');
    await d.run('INSERT INTO mail VALUES(?,?,?,?,?)', [id, 0, 'x', 'x', 'x']);
    await d.run('INSERT INTO fts(rowid, subject, body, sender, recipients) VALUES(?,?,?,?,?)', [id, as('Neue Rechnung'), as('Ein kurzer Text mit ein paar Wörtern. '.repeat(40)), 'x', 'y']);
    await d.run('COMMIT');
    times.push(t0() - t);
  }
  for (let i = 1; i <= 20; i++) {
    const t = t0(), id = info.count + i;
    await d.run('BEGIN'); await d.run('DELETE FROM mail WHERE id = ?', [id]); await d.run('DELETE FROM fts WHERE rowid = ?', [id]); await d.run('COMMIT');
    gone.push(t0() - t);
  }
  await d.close();
  return { add: median(times), remove: median(gone) };
}

/** What it costs when every mail is sealed by itself instead of 250 together. */
async function single(info) {
  const read = await opener(info), list = (await (await fetch('data/single.json')).json()).map(bytes);
  await read(list[0]);
  const t = t0();
  for (const b of list) await read(b);
  return { each: (t0() - t) / list.length, size: list.reduce((n, b) => n + b.length, 0) / list.length };
}

onmessage = async ({ data: o }) => {
  try {
    const info = await (await fetch('data/info.json')).json();
    o.batches = Math.min(o.batches ?? info.batches, info.batches);
    o.full = o.batches === info.batches;
    say('info', { info: { ...info, key: undefined } });
    if (o.single) say('single', { result: await single(info) });
    say('built', { kind: o.kind, result: await build(info, o) });
    say('searched', { kind: o.kind, result: await search(info, o) });
    say('kept', { kind: o.kind, result: await upkeep(info, o) });
    await wipe();
    say('done', { kind: o.kind });
  } catch (e) { say('failed', { error: `${e?.stack ?? e}` }); }
};
