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

/** The formula drawn, on a line of its own (`block`) or in one, or what is wrong with it, in Typst's words. Rejects when
 *  Typlet cannot be loaded. */
export async function drawFormula(text: string, block: boolean): Promise<DrawnFormula> {
  const { render, TypletError } = await load();
  const into = document.createElement('span');
  try {
    render(text, into, { displayMode: block, throwOnError: true, trust: false, strict: 'ignore', maxSize: 200 });
  } catch (error) {
    if (!(error instanceof TypletError)) throw error;
    return { mistake: error.message };
  }
  const formula = document.createDocumentFragment();
  formula.append(...into.childNodes);
  return { formula };
}
