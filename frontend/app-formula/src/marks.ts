// A formula as the app draws it (Formula in android/core): Typlet's HTML (src/lib/formula.ts) read into where each run of
// glyphs, line and box stands. Lengths are in em, y counts downwards from the baseline.
import { faces } from 'app:fonts';

/** Text in one of the fonts' files; without `font` characters none has, which the phone draws with its own; without `x`
 *  it goes on where the one before ended. */
interface Glyphs { text: string; x?: number; y: number; size: number; font?: string; bold?: true; color?: string }
/** A line, a filled rectangle: turned by `angle` (radians) about the middle of its left edge; dashed by the lengths drawn
 *  and left out in turn, `phase` into them. */
interface Line { x: number; y: number; w: number; h: number; angle?: number; dash?: number[]; phase?: number; color?: string }
interface Box { x: number; y: number; w: number; h: number; radii?: number[]; stroke?: number; dashed?: true; color?: string; fill?: string }
/** Lines break between a formula's pieces; `space` follows one where they do not. */
export interface Piece { w: number; up: number; down: number; space?: number; glyphs: Glyphs[]; lines?: Line[]; boxes?: Box[] }

/** No formula is as large (`maxSize` is 200): what is wider or higher than that is not drawn. */
const LARGEST = 1000;

const em = (value: string) => parseFloat(value) || 0;
const round = (n: number) => Math.round(n * 1e4) / 1e4;
/** `#rrggbb` or `#rrggbbaa`; undefined: the colour of the text around it. (Browsers give a style's colours as `rgb(…)`.) */
function color(css: string): string | undefined {
  const n = /^rgba?\(([^)]*)\)$/.exec(css)?.[1]?.split(/[\s,/]+/).filter(Boolean).map(Number);
  if (!n) return /^#[\da-f]{6}([\da-f]{2})?$/i.test(css) ? css : undefined;
  return '#' + [n[0]!, n[1]!, n[2]!, ...(n.length > 3 ? [Math.round(n[3]! * 255)] : [])].map((c) => c.toString(16).padStart(2, '0')).join('');
}

function fontOf(char: string, bold: boolean): string | undefined {
  const code = char.codePointAt(0)!;
  return faces.find((f) => f.bold === bold && f.ranges.some(([from, to]) => from <= code && code <= to))?.file;
}

/** A span of glyphs, by the files they are in. */
function glyphs(el: HTMLElement, baseline: number): Glyphs[] {
  const size = em(el.style.fontSize) || 1;
  const own = el.classList.contains('c');
  const bold = el.classList.contains('b');
  const runs: Glyphs[] = [];
  for (const char of el.textContent ?? '') {
    const font = own ? undefined : fontOf(char, bold);
    const last = runs.at(-1);
    if (last && last.font === font) last.text += char;
    else runs.push({ text: char, x: runs.length ? undefined : round(em(el.style.left) * size), y: round((em(el.style.top) + 1) * size - baseline), size, font, bold: (bold && !font) || undefined, color: color(el.style.color) });
  }
  return runs;
}

function line(el: HTMLElement, baseline: number): Line {
  const s = el.style;
  const stops = [...s.backgroundImage.matchAll(/(transparent|rgba?\([^)]*\)|#[\da-f]+|currentcolor) (-?[\d.]+)em (-?[\d.]+)em/gi)];
  return {
    x: em(s.left), y: round(em(s.top) - baseline), w: em(s.width), h: em(s.height),
    angle: parseFloat(/rotate\((-?[\d.e-]+)rad\)/.exec(s.transform)?.[1] ?? '') || undefined,
    dash: stops.length ? stops.map(([, , from, to]) => round(em(to!) - em(from!))) : undefined,
    phase: stops.length ? -em(stops[0]![2]!) || undefined : undefined,
    color: color(stops.find(([, c]) => c !== 'transparent')?.[1] ?? s.backgroundColor),
  };
}

function box(el: HTMLElement, baseline: number): { boxes: Box[]; lines: Line[] } {
  const s = el.style;
  const at = { x: em(s.left), y: round(em(s.top) - baseline), w: em(s.width), h: em(s.height) };
  const radii = [s.borderTopLeftRadius, s.borderTopRightRadius, s.borderBottomRightRadius, s.borderBottomLeftRadius].map(em);
  const side = (name: 'Top' | 'Right' | 'Bottom' | 'Left') => ({ w: s[`border${name}Style`] === 'none' ? 0 : em(s[`border${name}Width`]), style: s[`border${name}Style`], color: s[`border${name}Color`] });
  const [top, right, bottom, left] = [side('Top'), side('Right'), side('Bottom'), side('Left')];
  const fill = s.backgroundColor ? color(s.backgroundColor) ?? 'text' : undefined;
  const alike = [right, bottom, left].every((b) => b.w === top.w && b.style === top.style && b.color === top.color);
  const boxes: Box[] = fill || (alike && top.w) ? [{ ...at, radii: radii.some(Boolean) ? radii : undefined, fill, ...(alike && top.w ? { stroke: top.w, dashed: top.style === 'dashed' || undefined, color: color(top.color) } : {}) }] : [];
  // (sides that differ are lines of their own)
  const lines: Line[] = alike ? [] : [
    { ...at, h: top.w, color: color(top.color) }, { ...at, y: round(at.y + at.h - bottom.w), h: bottom.w, color: color(bottom.color) },
    { ...at, w: left.w, color: color(left.color) }, { ...at, x: round(at.x + at.w - right.w), w: right.w, color: color(right.color) },
  ].filter((l) => l.w && l.h);
  return { boxes, lines };
}

/** The pieces of a drawn formula; null when Typlet left it to the browser (MathML). */
export function pieces(formula: ParentNode): Piece[] | null {
  const frames = [...formula.querySelectorAll<HTMLElement>('.typlet-html > .f')];
  if (!frames.length) return null;
  return frames.map((frame) => {
    const s = frame.style;
    const under = em(s.marginBottom);
    const depth = -em(s.verticalAlign) - under;
    const baseline = em(s.height) - depth;
    const piece: Piece = { w: em(s.width), up: round(baseline + em(s.marginTop)), down: round(depth + under), space: em(s.marginRight) || undefined, glyphs: [] };
    if (![piece.w, piece.up + piece.down].every((n) => n >= 0 && n < LARGEST)) throw new RangeError('too large');
    const lines: Line[] = [];
    const boxes: Box[] = [];
    for (const el of frame.querySelectorAll<HTMLElement>(':scope > span')) {
      if (el.className.startsWith('g')) piece.glyphs.push(...glyphs(el, baseline));
      else if (el.className === 'r') lines.push(line(el, baseline));
      else if (el.className === 'x') { const b = box(el, baseline); lines.push(...b.lines); boxes.push(...b.boxes); }
    }
    if (lines.length) piece.lines = lines;
    if (boxes.length) piece.boxes = boxes;
    return piece;
  });
}
