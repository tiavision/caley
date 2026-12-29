// The script of <wiki-formula>: draws the formula, and again when its text changes (the editor's preview).
import { drawFormula } from '../lib/formula.ts';
import { WikiFormulaComponent } from './wiki-formula.html';

export class WikiFormula extends WikiFormulaComponent {
  #text: string | null = null;
  /** The latest drawing asked for: an earlier one that ends after it is dropped. */
  #latest = 0;

  connected() {
    void this.#draw();
  }

  propsChanged() {
    if (this.props.text !== this.#text) void this.#draw();
  }

  disconnected() {
    this.#latest++;
  }

  async #draw(): Promise<void> {
    const turn = ++this.#latest;
    this.#text = this.props.text;
    try {
      const drawn = await drawFormula(this.#text, !!this.props.block);
      if (turn !== this.#latest) return;
      if ('formula' in drawn) {
        this.root.querySelector('.wiki-formula-drawing')!.replaceChildren(drawn.formula);
        this.state.shown = 'drawing';
      } else {
        this.state.mistake = drawn.mistake;
        this.state.shown = 'mistake';
      }
    } catch {
      if (turn === this.#latest) this.state.shown = 'failed';
    }
  }
}
