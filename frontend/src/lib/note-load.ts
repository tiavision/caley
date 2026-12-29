// The parser of notes (src/lib/note-text.ts), loaded once: apart from the pages' bundles, but there before it is needed
// on pages that ask for it early (the calendar, the search: `loadNotesSoon()`), so an event opens with its description
// as it looks instead of changing from plain text while it is read.
type Parser = typeof import('./note-text.ts');

let parser: Parser | null = null;

/** The parser when it is there already. */
export const noteParser = (): Parser | null => parser;

export async function loadNotes(): Promise<Parser> {
  return (parser = await import('./note-text.ts'));
}

/** Loads it once the browser has nothing else to do. A failure is no matter: the note that needs it tries again. */
export function loadNotesSoon(): void {
  const load = () => void loadNotes().catch(() => {});
  if (typeof requestIdleCallback === 'function') requestIdleCallback(load, { timeout: 5000 });
  else setTimeout(load, 1000);
}
