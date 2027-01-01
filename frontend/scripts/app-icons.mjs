// The wiki pages' icons for the Android app (android/ builds without Node): the words of src/lib/page-icons.json with
// each icon drawn as one path, and the cases both rules are tested with. `npm run build:app-icons`; commit the result.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';

const here = (p) => new URL(p, import.meta.url);
const read = (p) => JSON.parse(readFileSync(here(p), 'utf8'));
const nodes = read('../node_modules/lucide-static/icon-nodes.json');
const n = (v) => String(Math.round(v * 1000) / 1000);

function shape([tag, a]) {
  const v = (k) => Number(a[k] ?? 0);
  // (a path may begin with a relative move, which counts from the one before it)
  if (tag === 'path') return a.d.startsWith('m') ? `M0 0${a.d}` : a.d;
  if (tag === 'line') return `M${a.x1} ${a.y1}L${a.x2} ${a.y2}`;
  if (tag === 'polyline' || tag === 'polygon') return `M${a.points}${tag === 'polygon' ? 'z' : ''}`;
  if (tag === 'circle' || tag === 'ellipse') {
    const rx = v('r') || v('rx'), ry = v('r') || v('ry');
    return `M${n(v('cx') - rx)} ${n(v('cy'))}a${n(rx)} ${n(ry)} 0 1 0 ${n(2 * rx)} 0a${n(rx)} ${n(ry)} 0 1 0 ${n(-2 * rx)} 0`;
  }
  if (tag === 'rect') {
    const r = v('rx') || v('ry'), w = v('width') - 2 * r, h = v('height') - 2 * r;
    const turn = (x, y) => (r ? `a${n(r)} ${n(r)} 0 0 1 ${n(x)} ${n(y)}` : '');
    return `M${n(v('x') + r)} ${n(v('y'))}h${n(w)}${turn(r, r)}v${n(h)}${turn(-r, r)}h${n(-w)}${turn(-r, -r)}v${n(-h)}${turn(r, -r)}z`;
  }
  throw new Error(`a shape this script does not know: ${tag}`);
}

const subjects = read('../src/lib/page-icons.json').map(({ icon, words }) => {
  if (!nodes[icon]) throw new Error(`lucide has no icon "${icon}"`);
  return { icon, words, path: nodes[icon].map(shape).join(' ') };
});
const lines = (list) => `[\n${list.map((x) => `  ${JSON.stringify(x)}`).join(',\n')}\n]\n`;
const core = '../../android/core/src/';
for (const dir of ['main', 'test']) mkdirSync(here(`${core}${dir}/resources/`), { recursive: true });
writeFileSync(here(`${core}main/resources/page-icons.json`), lines(subjects));
writeFileSync(here(`${core}test/resources/page-icons.cases.json`), lines(read('../src/lib/page-icons.cases.json')));
// (and the cases of another rule both have: src/lib/mail-forgotten.ts)
writeFileSync(here(`${core}test/resources/mail-forgotten.cases.json`), lines(read('../src/lib/mail-forgotten.cases.json')));
