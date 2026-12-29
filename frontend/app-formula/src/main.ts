// The web's formulas (src/lib/formula.ts) for the Android app: asked by draw() for all of a page at once, answered over
// `app` (Formulas.kt) with what the app then draws itself, for each `{ pieces }`, `{ picture }` or `{ mistake }`.
import { drawFormula } from '../../src/lib/formula.ts';
import { pieces, type Piece } from './marks.ts';
import { picture, type Picture } from './mathml.ts';

type Answer = { pieces: Piece[] } | { picture: Picture } | { mistake: string } | { failed: true };

declare global {
  interface Window {
    app: { drawn(id: string, answer: string | null): void; ready(): void };
    draw(id: string, formulas: { text: string; block: boolean }[], scale: number): void;
  }
}

async function layOut(text: string, block: boolean, scale: number): Promise<Answer> {
  try {
    const drawn = await drawFormula(text, block);
    if ('mistake' in drawn) return drawn;
    const own = pieces(drawn.formula);
    return own ? { pieces: own } : { picture: await picture(drawn.formula, scale) };
  } catch (e) {
    console.error(e);
    return { failed: true };
  }
}

window.draw = (id, formulas, scale) => {
  void (async () => {
    const answers: Answer[] = [];
    for (const { text, block } of formulas) answers.push(await layOut(text, block, scale));
    return JSON.stringify(answers);
  })().then((answer) => window.app.drawn(id, answer), (e: unknown) => { console.error(e); window.app.drawn(id, null); });
};

window.app.ready();
