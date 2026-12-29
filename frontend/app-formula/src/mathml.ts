// A formula Typlet leaves to the browser (MathML: text in a script its font lacks, such as Cyrillic) as a picture of what
// the browser makes of it, for the app to draw in the colour of the text around.
import { styles } from 'app:fonts';

/** `w`, `up` and `down` in em, as a piece's (marks.ts). Of a `png` that is not `colored` only the shape counts. */
export interface Picture { w: number; up: number; down: number; png: string; colored?: true }

const PX = 100; // an em in the page (index.html)
const FAMILY = 'Typlet NewCM Math';
/** what a glyph may reach out of the formula's own box */
const MARGIN = 0.25;

let font: Promise<string> | null = null;
function load(): Promise<string> {
  font ??= (async () => {
    const bytes = new Uint8Array(await (await fetch('fonts/main.ttf')).arrayBuffer());
    let binary = '';
    for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    document.fonts.add(await new FontFace(FAMILY, bytes).load());
    const sheet = document.head.appendChild(document.createElement('style'));
    sheet.textContent = styles;
    return `data:font/ttf;base64,${btoa(binary)}`;
  })();
  font.catch(() => { font = null; });
  return font;
}

export async function picture(formula: DocumentFragment, scale: number): Promise<Picture> {
  const url = await load();
  const place = document.body.appendChild(document.createElement('div'));
  try {
    place.style.cssText = 'position: absolute; width: max-content; white-space: nowrap';
    // (an empty inline block stands on the baseline)
    const foot = document.createElement('span');
    foot.style.cssText = 'display: inline-block; width: 0; height: 0';
    place.append(formula, foot);
    // (the HTML parser takes a box of a formula out of its <math>, so there may be more than that)
    const typlet = place.querySelector<HTMLElement>('.typlet')!;
    for (const a of typlet.querySelectorAll('annotation')) a.remove();
    // (in the line, for its baseline: the app centers it)
    for (const math of typlet.querySelectorAll('math')) math.style.display = 'inline math';
    typlet.style.display = 'inline-block';
    place.replaceChildren(typlet, foot);
    const at = typlet.getBoundingClientRect();
    const base = foot.getBoundingClientRect().bottom;
    const [w, up, down] = [at.width / PX + 2 * MARGIN, (base - at.top) / PX + MARGIN, (at.bottom - base) / PX + MARGIN];
    if (!(at.width > 0 && at.height > 0 && w < 200 && up + down < 200)) throw new RangeError('too large');

    const colored = !!typlet.querySelector('[style*="color"], [style*="border"], [style*="background"]') || undefined;
    // `scale`: the pixels of an em on the phone; a picture no larger than a canvas may be
    const size = Math.min(scale, 4000 / w, 4000 / (up + down));
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${w * size}" height="${(up + down) * size}"><foreignObject width="100%" height="100%">` +
      `<div xmlns="http://www.w3.org/1999/xhtml" style="font-size:${size}px;padding:${MARGIN}em;white-space:nowrap;line-height:0"><style>@font-face{font-family:"${FAMILY}";src:url(${url})}${styles.replaceAll('&', '&amp;').replaceAll('<', '&lt;')}</style>` +
      `${new XMLSerializer().serializeToString(typlet)}</div></foreignObject></svg>`;
    const image = new Image();
    image.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;
    await image.decode();
    const canvas = document.createElement('canvas');
    [canvas.width, canvas.height] = [Math.ceil(w * size), Math.ceil((up + down) * size)];
    canvas.getContext('2d')!.drawImage(image, 0, 0);
    return { w: w - 2 * MARGIN, up: up - MARGIN, down: down - MARGIN, colored, png: canvas.toDataURL('image/png').slice('data:image/png;base64,'.length) };
  } finally {
    place.remove();
  }
}
