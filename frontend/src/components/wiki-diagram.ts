// The script of <wiki-diagram>: draws the diagram, and again when its text changes (the editor's preview), the page
// gets wider or narrower, or the system goes from light to dark. Mermaid draws in the browser, D2 on the server.
import { drawD2 } from '../lib/d2.ts';
import { drawDiagram } from '../lib/diagram.ts';
import { WikiDiagramComponent } from './wiki-diagram.html';

let count = 0;

export class WikiDiagram extends WikiDiagramComponent {
  #id = `wiki-diagram-${++count}`;
  #resized = new ResizeObserver(() => { if (!this.#d2 && this.root.clientWidth !== this.#width) this.#soon(); });
  #dark = matchMedia('(prefers-color-scheme: dark)');
  #width = 0;
  #text: string | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;
  /** The latest drawing asked for: an earlier one that ends after it is dropped. */
  #latest = 0;

  // (the server's drawing is the same at any width)
  get #d2() { return this.props.lang?.toLowerCase() === 'd2'; }

  connected() {
    this.#resized.observe(this.root);
    this.#dark.addEventListener('change', this.#draw);
    void this.#draw();
  }

  propsChanged() {
    if (this.props.text !== this.#text) this.#soon();
  }

  disconnected() {
    this.#resized.disconnect();
    this.#dark.removeEventListener('change', this.#draw);
    clearTimeout(this.#timer);
    this.#latest++;
  }

  // (not at every key or every pixel)
  #soon() {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => void this.#draw(), 200);
  }

  #draw = async (): Promise<void> => {
    const turn = ++this.#latest;
    this.#text = this.props.text;
    this.#width = this.root.clientWidth;
    try {
      const drawn = this.#d2
        ? await drawD2(this.#text, { dark: this.#dark.matches, page: this.props.page ?? undefined })
        : await drawDiagram(this.#text, { id: this.#id, dark: this.#dark.matches, width: this.#width, fontFamily: getComputedStyle(this.root).fontFamily });
      if (turn !== this.#latest) return;
      if (!('mistake' in drawn)) {
        this.root.querySelector('.wiki-diagram-drawing')!.replaceChildren('svg' in drawn ? drawn.svg : drawn.image);
        this.state.shown = 'drawing';
      } else {
        this.state.mistake = drawn.mistake;
        this.state.line = drawn.line;
        this.state.shown = 'mistake';
      }
    } catch {
      if (turn === this.#latest) this.state.shown = 'failed';
    }
  };
}
