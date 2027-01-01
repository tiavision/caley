const $ = (id) => document.getElementById(id), results = { browser: navigator.userAgent, cores: navigator.hardwareConcurrency };
const s = (ms) => ms >= 1000 ? `${(ms / 1000).toFixed(1)} s` : `${ms.toFixed(ms < 10 ? 1 : 0)} ms`, mb = (n) => `${(n / 1e6).toFixed(0)} MB`;
const line = (t) => { $('out').textContent += `${t}\n`; };
const names = { words: 'Words and their forms', trigram: 'Any part of a word' };
function run(options) {
  return new Promise((done, failed) => {
    const w = new Worker('worker.js', { type: 'module' });
    const r = results[options.name ?? options.kind] = {};
    w.onerror = (e) => failed(new Error(e.message));
    w.onmessage = ({ data: m }) => {
      if (m.type === 'info') { if (!results.mailbox) { results.mailbox = m.info; line(`${m.info.count} mails, ${mb(m.info.chars)} of text, ${mb(m.info.sealed)} to download\n`); } }
      if (m.type === 'progress') $('now').textContent = `${names[m.kind]}: ${m.mails} mails`;
      if (m.type === 'single') { results.single = m.result; line(`Opening mails sealed one by one: ${s(m.result.each)} each\n`); }
      if (m.type === 'built') {
        const b = r.build = m.result;
        line(`== ${names[m.kind]}${options.cipher ? '' : ' (not encrypted)'} ==\nIndexed ${b.mails} mails in ${s(b.total)} (the newest 5,000 after ${s(b.usable)})\n  ${Object.entries(b.spent).map(([k, v]) => `${k} ${s(v)}`).join(', ')}\n  on the device ${mb(b.disk)}, memory ${mb(b.memory)}${b.readable ? ', READABLE in the files' : ', nothing readable in the files'}`);
      }
      if (m.type === 'searched') {
        r.search = m.result;
        line(`Opening the index: ${s(m.result.opened)}`);
        if (m.result.vocabulary) line(`Reading its ${m.result.vocabulary.words} words: ${s(m.result.vocabulary.read)}`);
        for (const q of m.result.searches) line(`  "${q.q}" ${q.what}: ` + (q.none ? 'nothing' : `${s(q.usual)} (first ${s(q.first)}, counting all ${s(q.counted)}), ${q.found} found${q.should === null || q.should === undefined ? '' : q.should === q.found ? ', right' : `, SHOULD BE ${q.should}`}`));
      }
      if (m.type === 'kept') { r.upkeep = m.result; line(`A new mail: ${s(m.result.add)}, a deleted one: ${s(m.result.remove)}\n`); }
      if (m.type === 'done') { w.terminate(); done(); }
      if (m.type === 'failed') { w.terminate(); failed(new Error(m.error)); }
    };
    w.postMessage(options);
  });
}
async function all(runs) {
  $('start').disabled = true; $('out').textContent = '';
  let awake; try { awake = await navigator.wakeLock.request('screen'); } catch { /* not there */ }
  try { for (const o of runs) await run(o); $('now').textContent = 'Done.'; } catch (e) { results.error = e.message; $('now').textContent = `Failed: ${e.message}`; }
  awake?.release(); $('start').disabled = false; $('copy').hidden = false;
  window.finished = results;
}
window.all = all;
$('start').onclick = () => all([{ kind: 'words', cipher: true, single: true }, ...($('parts').checked ? [{ kind: 'trigram', cipher: true }] : [])]);
$('copy').onclick = () => navigator.clipboard.writeText($('out').textContent + '\n' + navigator.userAgent);
