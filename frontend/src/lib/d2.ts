// D2 diagrams (```d2 blocks of a wiki page), drawn by <wiki-diagram>. The server draws them (backend/src/diagrams.rs):
// D2 in the browser would be a download of 5 MB. Whoever may write a page writes its diagrams, so a drawing is shown as
// an image: in an <img> nothing of an SVG runs, leads anywhere or loads anything, and its styles stay its own.
export type D2Drawing = { image: HTMLImageElement } | { mistake: string; line: number };

/** The diagram drawn, or what is wrong with its text, in D2's words (`line` 0: no one line of it). Rejects when the
 *  server cannot draw. `page`: the public page it stands in, for a visitor who may not be signed in. */
export async function drawD2(text: string, { dark = false, page }: { dark?: boolean; page?: string } = {}): Promise<D2Drawing> {
  const response = await fetch(page ? '/api/public/diagram' : '/api/diagram', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text, dark, ...(page ? { page } : {}) }),
  });
  if (!response.ok) throw new Error(`D2: ${response.status}`);
  const { svg, mistake, line } = await response.json() as { svg?: string; mistake?: string; line: number };
  if (!svg) return { mistake: mistake ?? '', line };
  const image = new Image();
  const drawing = new DOMParser().parseFromString(svg, 'image/svg+xml').documentElement;
  // the room it takes, before it is decoded; what it says, for who cannot see it
  image.width = parseFloat(drawing.getAttribute('width') ?? '') || 0;
  image.height = parseFloat(drawing.getAttribute('height') ?? '') || 0;
  image.alt = [...drawing.querySelectorAll('text')].map((t) => t.textContent.trim()).filter(Boolean).join(', ');
  // (an icon from elsewhere is not loaded: a gap, not a broken picture)
  for (const icon of drawing.querySelectorAll('image')) if (!icon.getAttribute('href')?.startsWith('data:')) icon.remove();
  image.src = `data:image/svg+xml,${encodeURIComponent(new XMLSerializer().serializeToString(drawing))}`;
  await image.decode();
  return { image };
}
