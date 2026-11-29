// Files dragged onto the page from the desktop (compose's attachments, an .ics onto the calendar): what a native
// drag carries. Pure: they read the event, nothing else.

/** Whether a drag carries files (not text or a link): only then does a drop target take it. */
export function hasFiles(e: DragEvent): boolean {
  return !!e.dataTransfer && [...e.dataTransfer.types].includes('Files');
}

/** The files a drop brought. */
export function droppedFiles(e: DragEvent): File[] {
  return [...(e.dataTransfer?.files ?? [])];
}

/** The first calendar file a drop brought (`.ics`, `.ical`, or typed text/calendar), else null. */
export function droppedIcs(e: DragEvent): File | null {
  return droppedFiles(e).find((f) => /\.ic(s|al)$/i.test(f.name) || f.type === 'text/calendar') ?? null;
}
