// Formulas in Typst's notation (a wiki page's ```math blocks and $`…`$), drawn by <wiki-formula> with Typlet, which is
// imported with its styles when the first formula is drawn; the browser then loads those of its fonts the formula uses.
// Typlet is young (0.2): only this module knows it, and the pages hold plain Typst, so another library can take its place.
// Whoever may write a page (or made it public) writes its formulas: `trust: false` draws no links, Typlet has no loops,
// files or HTML elements, and sizes and the work a formula makes are bounded.
type Typlet = typeof import('typlet');

export type DrawnFormula = { formula: DocumentFragment } | { mistake: string };

let typlet: Promise<Typlet> | null = null;

function load(): Promise<Typlet> {
  typlet ??= Promise.all([import('typlet'), import('typlet/fonts/typlet.css')]).then(([t]) => t);
  // (a failed load is tried again with the next formula)
  typlet.catch(() => { typlet = null; });
  return typlet;
}

const em = (value: string) => parseFloat(value) || 0;

/** Gives the frames of a formula in a line the height and depth it has on its own (`apart`). Typst counts one in a line as
 *  no higher than the text around it, so a fraction would reach into the lines above and below. Every frame gets them, as
 *  each may come to stand in a line of its own. (`vertical-align` places a frame's lower margin edge.) */
function keepApart(into: Element, apart: Element): void {
  const whole = apart.querySelector<HTMLElement>('.typlet-html > .f')?.style;
  if (!whole) return;
  const depth = -em(whole.verticalAlign);
  const height = em(whole.height) - depth;
  for (const { style } of into.querySelectorAll<HTMLElement>('.typlet-html > .f')) {
    const ownDepth = -em(style.verticalAlign);
    const ownHeight = em(style.height) - ownDepth;
    const below = Math.max(0, depth - ownDepth);
    style.marginTop = `${Math.max(0, height - ownHeight)}em`;
    style.marginBottom = `${below}em`;
    style.verticalAlign = `${-ownDepth - below}em`;
  }
}

/** The formula drawn, on a line of its own (`block`) or in one, or what is wrong with it, in Typst's words. Rejects when
 *  Typlet cannot be loaded. */
export async function drawFormula(text: string, block: boolean): Promise<DrawnFormula> {
  const { render, TypletError } = await load();
  const into = document.createElement('span');
  const options = { displayMode: block, throwOnError: true, trust: false, strict: 'ignore', maxSize: 200 } as const;
  const draw = (source: string) => render(source, into, options);
  try {
    if (block) draw(text);
    else {
      // In a line Typst sets fractions in the size of an index, too small to read on a screen: `display` draws them as on
      // a line of their own (the line gets higher). The line break ends a comment in the text.
      try {
        draw(`#math.display($${text}\n$)`);
        const apart = document.createElement('span');
        render(text, apart, { ...options, displayMode: true });
        keepApart(into, apart);
      } catch (error) {
        if (!(error instanceof TypletError)) throw error;
        // (the text by itself, for what is wrong with it in its own words)
        draw(text);
      }
    }
  } catch (error) {
    if (!(error instanceof TypletError)) throw error;
    return { mistake: error.message };
  }
  const formula = document.createDocumentFragment();
  formula.append(...into.childNodes);
  return { formula };
}
