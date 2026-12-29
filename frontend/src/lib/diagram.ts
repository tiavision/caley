// Mermaid diagrams (```mermaid blocks of a wiki page), drawn by <wiki-diagram>. mermaid is large, so it is imported
// when the first diagram is drawn; it loads each kind of diagram by itself.
// Whoever may write a page (or made it public) writes its diagrams, so they are drawn as pictures only: `stricter` (no
// callbacks, no links out), links and images taken off the drawing altogether, and the theme fixed by the app (a diagram that
// sets its own could not be read in the other scheme). Not mermaid's `auto`, which follows light and dark by itself:
// in 13.0 it keeps the light colours of actors, classes and subgraphs in the dark, under light text.
import type { Mermaid } from 'mermaid';

export type Drawing = { svg: SVGSVGElement } | { mistake: string; line: number };

let mermaid: Promise<Mermaid> | null = null;

function load(): Promise<Mermaid> {
  mermaid ??= import('mermaid').then(({ createMermaid }) => {
    const own = createMermaid();
    own.initialize({
      startOnLoad: false, securityLevel: 'stricter',
      secure: ['theme', 'themeVariables', 'themeCSS', 'darkMode', 'fontFamily'],
    });
    return own;
  });
  // (a failed load is tried again with the next diagram)
  mermaid.catch(() => { mermaid = null; });
  return mermaid;
}

/** The diagram drawn, to fit `width` where its kind can (a wide flowchart on a phone runs downwards), or what is wrong
 *  with its text, in mermaid's words (`line` 0: no one line of it). Rejects when mermaid cannot be loaded. `id`: unique in the page. */
export async function drawDiagram(text: string, { id, dark = false, width, fontFamily }: { id: string; dark?: boolean; width?: number; fontFamily?: string }): Promise<Drawing> {
  const own = await load();
  let markup: string;
  try {
    ({ svg: markup } = await own.render(id, text, { availableWidth: width || undefined, config: { theme: dark ? 'dark' : 'default', ...(fontFamily ? { fontFamily } : {}) } }));
  } catch (error) {
    const { code, line, shortMessage } = error as { code?: string; line?: number; shortMessage?: string };
    // (an error of another kind: a chunk of mermaid's that did not load)
    if (!shortMessage || code === 'INTERNAL') throw error;
    return { mistake: shortMessage, line: code === 'SYNTAX' || code === 'SEMANTIC' ? (line ?? 0) : 0 };
  }
  const svg = document.importNode(new DOMParser().parseFromString(markup, 'image/svg+xml').documentElement, true) as unknown as SVGSVGElement;
  if (svg.localName !== 'svg') throw new Error('mermaid: not an SVG');
  // (a flowchart's `img:` shape: any address of Caley's, asked for as the reader)
  for (const image of svg.querySelectorAll('image, img, feImage, use')) image.remove();
  for (const link of svg.querySelectorAll('a')) link.replaceWith(...link.childNodes);
  return { svg };
}
