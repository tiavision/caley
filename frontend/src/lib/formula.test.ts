import * as md from '@tiaforge-ui/sinter-markdown';
import { expect, test } from 'vitest';
import { colored } from './code-colors.ts';
import { drawFormula } from './formula.ts';
import { wikiFormulas, wikiHasCode, wikiIsInlineFormula } from './wiki.ts';

const drawn = async (text: string, block = false) => {
  const d = await drawFormula(text, block);
  if (!('formula' in d)) throw new Error(d.mistake);
  const el = document.createElement('div');
  el.append(d.formula);
  return el;
};
const paragraph = (source: string) => {
  const p = wikiFormulas(md.parse(source))!.children[0] as { children: { value: string }[] };
  return p.children.map((c) => (wikiIsInlineFormula(c) ? ['formula', c.value] : c.value));
};

test('a formula is drawn, in a line or on its own, with MathML for screen readers', async () => {
  const line = await drawn('a_1/b^2');
  expect(line.querySelector('math mfrac')).not.toBeNull();
  expect(line.querySelector('[display="block"]')).toBeNull();
  const block = await drawn('mat(a, b; c, d)', true);
  expect(block.querySelector('math[display="block"]')).not.toBeNull();
  expect(block.querySelectorAll('mtr')).toHaveLength(2);
});

test('a fraction in a line is as large as on its own', async () => {
  const width = (el: Element) => parseFloat(el.querySelector<HTMLElement>('.typlet-html > .f')!.style.width);
  for (const text of ['(a+b)/c', '(a+b)/c // a comment', 'frac(a+b, c)']) {
    expect(width(await drawn(text)), text).toBe(width(await drawn(text, true)));
  }
});

test('a high formula in a line keeps the lines around it apart, a low one hardly changes', async () => {
  const frame = async (text: string, block = false) =>
    (await drawn(text, block)).querySelector<HTMLElement>('.typlet-html > .f')!.style;
  const em = (value: string) => parseFloat(value) || 0;
  const line = await frame('(a+b)/c');
  const own = await frame('(a+b)/c', true);
  expect(em(line.marginTop) + em(line.height) + em(line.marginBottom)).toBeCloseTo(em(own.height), 3);
  expect(em(line.verticalAlign)).toBeCloseTo(em(own.verticalAlign), 3);
  const low = await frame('x');
  expect(em(low.marginTop) + em(low.marginBottom)).toBeLessThan(0.1);
});

test('nothing in a formula leads anywhere, loads anything or takes the page over', async () => {
  const link = await drawn('#link("https://evil.example/")[x] "<img src=x onerror=alert(1)>"');
  expect(link.querySelector('a, img, script, [href], [src]')).toBeNull();
  for (const text of ['#image("https://evil.example/x.png")', '#html.elem("script")[x]', '#while true {}', '#{ let f(x) = f(x + 1); f(0) }', '#h(100000em) x']) {
    expect(await drawFormula(text, false), text).toHaveProperty('mistake');
  }
});

test('what is wrong with a formula', async () => {
  expect(await drawFormula('x + foo', false)).toEqual({ mistake: 'unknown variable: foo' });
  expect(await drawFormula('x $ y', false)).toEqual({ mistake: 'unexpected dollar sign' });
});

test('code between dollar signs is a formula, as written, and nothing else is', () => {
  expect(paragraph('Area $`a_1 * b_2 \\ c`$, and $`x`$.')).toEqual(['Area ', ['formula', 'a_1 * b_2 \\ c'], ', and ', ['formula', 'x'], '.']);
  expect(paragraph('$`x`$')).toEqual([['formula', 'x']]);
  expect(paragraph('$5 and $10, `$HOME`, $`x` and `y`$')).toEqual(['$5 and $10, ', '$HOME', ', $', 'x', ' and ', 'y', '$']);
  const plain = md.parse('no `formula`');
  expect(wikiFormulas(plain)).toBe(plain);
  const doc = md.parse('- **b $`x`$**');
  expect(wikiFormulas(doc)).toBe(wikiFormulas(doc));
  expect(JSON.stringify(wikiFormulas(doc))).toContain('"formula":true');
  expect(wikiFormulas(null)).toBeNull();
});

test('formulas load no code colours, and stay beside coloured code', () => {
  expect(wikiHasCode(md.parse('```math\nx\n```'))).toBe(false);
  expect(JSON.stringify(colored(wikiFormulas(md.parse('$`x`$\n\n```js\nconst a\n```'))))).toContain('"formula":true');
});
