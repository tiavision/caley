// Makes the test mailbox as the server would hold it: search texts of invented mails, sealed for the account's key pair.
//   node generate.mjs [mails=50000]
// Writes site/data/: batches of 250 (newest first), a sample sealed one by one, what some searches must find, and the
// account's private key (in Caley it would be in the vault; here the test page just reads it).
import { createRequire } from 'node:module';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { deflateRawSync } from 'node:zlib';
import { webcrypto as crypto } from 'node:crypto';
import { Worker, isMainThread, parentPort, workerData } from 'node:worker_threads';
import { availableParallelism } from 'node:os';
import { ml_kem768 } from '@noble/post-quantum/ml-kem.js';
import { fold, stemmer } from './src/words.js';

const require = createRequire(import.meta.url);
const COUNT = isMainThread ? Number(process.argv[2] ?? 50_000) : workerData.COUNT, BATCH = 250, OUT = new URL('./site/data/', import.meta.url);

// the same mailbox each time
let seed = 20270101;
const rnd = () => { seed = (seed + 0x6d2b79f5) | 0; let t = Math.imul(seed ^ (seed >>> 15), 1 | seed); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
const int = (a, b) => a + Math.floor(rnd() * (b - a + 1)), pick = (a) => a[int(0, a.length - 1)];
const normal = () => Math.sqrt(-2 * Math.log(1 - rnd())) * Math.cos(2 * Math.PI * rnd());

// Words by how often they are used (Zipf): the little words, everyday mail words, then 90,000 from a
// dictionary and compounds of those up to 150,000.
const little = {
  de: 'der die und in den von zu das mit sich des auf für ist im dem nicht ein eine als auch es an werden aus er hat dass sie nach wird bei einer um am sind noch wie einem über einen so zum war haben nur oder aber vor zur bis mehr durch man sein wurde wir ich du Sie Ihre uns unsere bitte vielen Dank hier können wenn'.split(' '),
  en: 'the be to of and a in that have it for not on with he as you do at this but his by from they we say her she or an will my one all would there their what so up out if about who get which go me when make can like time no just him know take your our please thanks here'.split(' '),
};
const common = {
  de: 'Rechnung Termin Bestellung Lieferung Rechnungsnummer Versand Konto Zahlung Kunde Angebot Frage Antwort Grüße Liebe Hallo Woche Montag Freitag Wochenende Urlaub Schule Kinder Familie Geburtstag Arzt Versicherung Vertrag Kündigung Steuer Wohnung Miete Auto Reise Flug Hotel Buchung Ticket Passwort Anmeldung Newsletter abbestellen Datenschutz Impressum Paket Adresse Telefonnummer Besprechung Unterlagen Anhang Foto Garten Fahrrad'.split(' '),
  en: 'invoice meeting order shipping account payment customer offer question answer regards dear hello week monday friday weekend holiday school children family birthday doctor insurance contract tax apartment rent car travel flight hotel booking ticket password login newsletter unsubscribe privacy package address phone document attachment photo garden bicycle report update project release'.split(' '),
};
const dictionary = { de: require('an-array-of-german-words/words.json'), en: require('an-array-of-english-words/index.json') };
const lexicon = {};
for (const l of ['de', 'en']) {
  const all = dictionary[l], words = [...little[l], ...common[l]], seen = new Set(words);
  for (let tries = 0; words.length < 150_000 && tries < 2_000_000; tries++) {
    const w = words.length < 90_000 ? pick(all) : words[int(100, 20_000)] + words[int(100, 20_000)].toLowerCase();
    if (w.length > 2 && w.length < 26 && !seen.has(w)) { seen.add(w); words.push(w); }
  }
  if (words.length < 150_000) throw new Error(`only ${words.length} words (${l})`);
  let sum = 0;
  const upto = new Float64Array(words.length);
  words.forEach((_, i) => { upto[i] = sum += 1 / (i + 8) ** 1.07; });
  lexicon[l] = { words, upto, sum };
}
const word = (l) => {
  const { words, upto, sum } = lexicon[l], at = rnd() * sum;
  let a = 0, b = upto.length - 1;
  while (a < b) { const m = (a + b) >> 1; if (upto[m] < at) a = m + 1; else b = m; }
  return words[a];
};
const sentence = (l) => { const n = int(4, 18), w = Array.from({ length: n }, () => word(l)); return w.join(' ').replace(/^./, (c) => c.toUpperCase()) + pick(['.', '.', '.', '!', '?', ':']); };
const prose = (l, chars) => { let s = ''; while (s.length < chars) s += sentence(l) + (rnd() < 0.25 ? '\n\n' : ' '); return s; };
const token = (n) => Array.from({ length: n }, () => '0123456789ABCDEFGHJKLMNPQRSTUVWXYZ'[int(0, 33)]).join('');

const first = 'Anna Ben Clara David Emma Felix Greta Hannes Ida Jonas Karla Lukas Mia Noah Oskar Paula Quentin Rosa Sophie Tom Ulla Viktor Wanda Yusuf Zoe Jörg Günther Bärbel'.split(' ');
const last = 'Müller Schmidt Schneider Fischer Weber Meyer Wagner Becker Schulz Hoffmann Koch Bauer Richter Klein Wolf Schröder Neumann Schwarz Zimmermann Braun Smith Jones Taylor Brown Wilson Evans'.split(' ');
const people = Array.from({ length: 400 }, () => { const f = pick(first), n = pick(last); return `${f} ${n} <${fold(f)}.${fold(n)}${int(1, 99)}@${pick(['example.org', 'mail.example', 'family.example', 'work.example'])}>`; });
const shops = Array.from({ length: 300 }, () => { const w = fold(word(pick(['de', 'en'])).replace(/[^\p{L}]/gu, '')) + int(1, 99); return `${w[0].toUpperCase()}${w.slice(1)} <noreply@${w}.example>`; });

let last10 = [];
function mail(id, date) {
  const l = rnd() < 0.6 ? 'de' : 'en', kind = rnd();
  let from, subject = Array.from({ length: int(2, 7) }, () => word(l)).join(' '), text;
  // the length of a mail's text: most are short, some very long
  const size = (median, spread, max) => Math.min(max, Math.round(median * Math.exp(spread * normal())));
  if (kind < 0.45) { // newsletters, shops
    from = pick(shops);
    text = prose(l, size(2600, 0.8, 60_000)) + `\n${l === 'de' ? 'Newsletter abbestellen · Datenschutz · Impressum' : 'Unsubscribe · Privacy · Terms'}\nhttps://${fold(pick(shops).split(' ')[0])}.example/u/${token(12)}`;
  } else if (kind < 0.65) { // orders, notices
    from = pick(shops);
    subject += ` ${token(8)}`;
    text = `${l === 'de' ? 'Ihre Bestellung' : 'Your order'} ${token(10)}\n` + prose(l, size(700, 0.6, 20_000)) + `\n${int(1, 900)},${int(10, 99)} EUR\n${int(10000, 99999)} ${token(6)}`;
  } else { // people, often with the mails before below
    from = pick(people);
    text = prose(l, size(450, 1, 40_000));
    for (let d = 0; last10.length && rnd() < 0.5 && d < 4; d++) text += `\n> ${pick(last10)}`;
    if (rnd() < 0.5) subject = `${l === 'de' ? 'AW' : 'Re'}: ${subject}`;
    last10 = [...last10.slice(-9), text.slice(0, 3000)];
  }
  return { id, date, from, to: 'me@family.example', subject, text };
}

const now = Date.UTC(2027, 0, 1) / 1000;
/** The mails of batch `n` (0 the newest), oldest first (see worker.js). Each batch from a seed of its own, so that they can be made at the same time. */
function batch(n) {
  seed = 7_000_003 * (n + 1); last10 = [];
  const end = COUNT - n * BATCH, mails = [];
  for (let id = Math.max(1, end - BATCH + 1); id <= end; id++) mails.push(mail(id, now - Math.round((COUNT - id) * 10 * 365.25 * 86400 / COUNT)));
  // one old mail to be found by a word that is nowhere else
  const old = mails.find((m) => m.id === Math.floor(COUNT / 50));
  if (old) old.text += ' Der Zaunkönigfederhalter liegt im Keller.';
  return mails;
}

// What the searches must find, counted here without any index.
const searches = [
  ['one common word', 'Rechnung'], ['a very common word', 'und'], ['two words', 'Hotel Buchung'], ['three words', 'invoice payment account'],
  ['typing: 1 letter', 'r'], ['typing: 2 letters', 're'], ['typing: 3 letters', 'rec'], ['typing: 5 letters', 'rechn'],
  ['a sender', 'zimmermann'], ['another form', 'Rechnungen'], ['one old mail', 'Zaunkönigfederhalter'], ['not there', 'xqzvwy'],
];
const stem = stemmer(), expected = {}, inside = {};
const wanted = searches.map(([, q]) => q.split(' ').map((w) => stem(w)));
const parts = ['federhalter', 'nummer', 'versicherung', 'ung'];
for (const [, q] of searches) expected[q] = 0;
for (const p of parts) inside[p] = 0;
let chars = 0, longest = 0, sealed = 0;
const vocabulary = new Set();
function count(m) {
  const all = `${m.subject} ${m.text} ${m.from} ${m.to}`;
  chars += all.length; longest = Math.max(longest, m.text.length);
  const stems = new Set((all.match(/[\p{L}\p{N}\p{M}]+/gu) ?? []).map(stem)), list = [...stems];
  for (const s of list) vocabulary.add(s);
  searches.forEach(([, q], i) => { if (wanted[i].every((w) => stems.has(w) || list.some((s) => s.startsWith(w)))) expected[q]++; });
  const low = fold(all);
  for (const p of parts) if (low.includes(p)) inside[p]++;
}

// Sealing: ECDH P-256 and ML-KEM-768 together, as the vault does it (frontend/src/lib/pgp/hybrid.ts, simplified).
const subtle = crypto.subtle, ECDH = { name: 'ECDH', namedCurve: 'P-256' };
const pair = isMainThread ? await subtle.generateKey(ECDH, true, ['deriveBits']) : workerData.pair;
const kemSeed = isMainThread ? crypto.getRandomValues(new Uint8Array(64)) : workerData.kemSeed, kem = ml_kem768.keygen(kemSeed);
async function seal(value) {
  const plain = deflateRawSync(JSON.stringify(value), { level: 6 });
  const mine = await subtle.generateKey(ECDH, true, ['deriveBits']);
  const shared = new Uint8Array(await subtle.deriveBits({ name: 'ECDH', public: pair.publicKey }, mine.privateKey, 256));
  const { cipherText, sharedSecret } = ml_kem768.encapsulate(kem.publicKey);
  const material = await subtle.importKey('raw', Buffer.concat([sharedSecret, shared]), 'HKDF', false, ['deriveKey']);
  const key = await subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(32), info: new TextEncoder().encode('search-test') }, material, { name: 'AES-GCM', length: 256 }, false, ['encrypt']);
  const body = await subtle.encrypt({ name: 'AES-GCM', iv: new Uint8Array(12) }, key, plain); // (a key of its own each time)
  return Buffer.concat([new Uint8Array(await subtle.exportKey('raw', mine.publicKey)), cipherText, new Uint8Array(body)]); // 65 + 1088 + n
}
const batches = Math.ceil(COUNT / BATCH);
if (!isMainThread) {
  for (let n = workerData.from; n < batches; n += workerData.step) {
    const mails = batch(n), b = await seal(mails);
    mails.forEach(count);
    writeFileSync(new URL(`${n}.bin`, OUT), b);
    sealed += b.length;
    if (n === 0) { // the newest once more, each sealed by itself
      const sample = [];
      for (const m of mails) sample.push((await seal(m)).toString('base64'));
      writeFileSync(new URL('single.json', OUT), JSON.stringify(sample));
    }
  }
  parentPort.postMessage({ chars, longest, sealed, expected, inside, vocabulary });
} else {
  rmSync(OUT, { recursive: true, force: true }); // (only what an earlier run made)
  mkdirSync(OUT, { recursive: true });
  const step = Math.min(availableParallelism(), batches);
  await Promise.all(Array.from({ length: step }, (_, from) => new Promise((done, failed) => {
    new Worker(new URL(import.meta.url), { workerData: { COUNT, pair, kemSeed, from, step } }).on('error', failed).on('message', (r) => {
      chars += r.chars; sealed += r.sealed; longest = Math.max(longest, r.longest);
      for (const q in expected) expected[q] += r.expected[q];
      for (const p in inside) inside[p] += r.inside[p];
      for (const v of r.vocabulary) vocabulary.add(v);
      done();
    });
  })));
  const info = { count: COUNT, batches, batch: BATCH, chars, longest, sealed, stems: vocabulary.size, searches, expected, inside,
    key: { ecdh: await subtle.exportKey('jwk', pair.privateKey), kem: Buffer.from(kemSeed).toString('base64') } };
  writeFileSync(new URL('info.json', OUT), JSON.stringify(info));
  console.log({ ...info, key: undefined, searches: undefined, averageChars: Math.round(chars / COUNT) });
}
