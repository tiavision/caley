// Files dragged onto the page from the desktop (compose's attachments, an .ics onto the calendar): what a native
// drag carries, and a file to show. Pure: they read the event or the file, nothing else.

/** Whether a drag carries files (not text or a link): only then does a drop target take it. */
export function hasFiles(e: DragEvent): boolean {
  return !!e.dataTransfer && [...e.dataTransfer.types].includes('Files');
}

/** Whether a paste or drop goes to an editor that takes files itself (sinter-richtext): a handler around it, which the page runs
 *  before the editor's own, leaves it alone. */
export function inEditor(e: Event): boolean {
  return !!(e.target as Element | null)?.closest?.('[contenteditable="true"]');
}

/** The files a drop brought. */
export function droppedFiles(e: DragEvent): File[] {
  return [...(e.dataTransfer?.files ?? [])];
}

/** The files of a paste; none when it is a text too (a spreadsheet's cells come with a picture of them). */
export function pastedFiles(e: ClipboardEvent): File[] {
  const data = e.clipboardData;
  return !data || e.defaultPrevented || data.getData('text/plain').trim() ? [] : [...data.files];
}

/** The first calendar file a drop brought (`.ics`, `.ical`, or typed text/calendar), else null. */
export function droppedIcs(e: DragEvent): File | null {
  return droppedFiles(e).find((f) => /\.ic(s|al)$/i.test(f.name) || f.type === 'text/calendar') ?? null;
}

/** A file as a `data:` URL (the CSP takes no `blob:` image). */
export function dataUrlOf(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error ?? new Error('unreadable'));
    reader.readAsDataURL(file);
  });
}
