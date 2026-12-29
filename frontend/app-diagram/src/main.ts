// The web's Mermaid drawing (src/lib/diagram.ts) for the Android app: asked by draw(), answered over `app`
// (Mermaid.kt) as the server answers for D2, `{ svg }` or `{ mistake, line }`.
import { drawDiagram } from '../../src/lib/diagram.ts';

declare global {
  interface Window {
    app: { drawn(id: string, answer: string | null): void; ready(): void };
    draw(id: string, text: string, dark: boolean, width: number): void;
  }
}

let turn: Promise<unknown> = Promise.resolve();

async function draw(id: string, text: string, dark: boolean, width: number): Promise<string> {
  const drawn = await drawDiagram(text, { id: `d${id}`, dark, width, fontFamily: 'sans-serif' });
  if ('mistake' in drawn) return JSON.stringify(drawn);
  const { svg } = drawn;
  // its size, which an image takes from these (mermaid says it as a style of the page)
  const { width: w, height: h } = svg.viewBox.baseVal;
  svg.style.removeProperty('max-width');
  svg.setAttribute('width', String(w));
  svg.setAttribute('height', String(h));
  return JSON.stringify({ svg: new XMLSerializer().serializeToString(svg), line: 0 });
}

window.draw = (id, text, dark, width) => {
  // one after the other: mermaid measures in the page
  turn = turn.then(() => draw(id, text, dark, width)).then(
    (answer) => window.app.drawn(id, answer),
    (e: unknown) => { console.error(e); window.app.drawn(id, null); },
  );
};

window.app.ready();
