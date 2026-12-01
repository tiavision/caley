// The script of <dialog-shown>: opens and closes the dialog it names as its `open` prop says (a dialog's modal state
// is no attribute sinter can bind), and turns a close by the user into Back.
import { DialogShownComponent } from './dialog-shown.html';

/** The Navigation API's part used here (Chromium, Firefox, Safari 26; elsewhere a close replaces the entry). */
interface Nav { currentEntry: { index: number; url: string | null } | null; entries(): { url: string | null }[] }

export class DialogShown extends DialogShownComponent {
  #dialog: HTMLDialogElement | null = null;
  #onClose = () => this.#closed();

  connected() { queueMicrotask(() => this.propsChanged()); }

  propsChanged() {
    const d = this.#find();
    if (!d) return;
    if (this.props.open && !d.open) d.showModal();
    else if (!this.props.open && d.open) d.close();
  }

  disconnected() {
    this.#dialog?.removeEventListener('close', this.#onClose);
    this.#dialog = null;
  }

  /** The dialog (it may come after this element in the page, so it is looked up when needed). */
  #find(): HTMLDialogElement | null {
    if (this.#dialog?.isConnected) return this.#dialog;
    const d = this.root.ownerDocument.getElementById(this.props.dialog);
    this.#dialog = d instanceof HTMLDialogElement ? d : null;
    this.#dialog?.addEventListener('close', this.#onClose);
    return this.#dialog;
  }

  /** Closed while the page still has it open: by the user, or a handler's closeDialog(). */
  #closed() {
    if (!this.props.open) return;
    if (this.#openedHere()) history.back();
    else this.emit('dialog-dismiss');
  }

  /** Whether the history entry before this one is this page without the dialog's parameters (it was opened there). */
  #openedHere(): boolean {
    const nav = (globalThis as { navigation?: Nav }).navigation, cur = nav?.currentEntry;
    if (!nav || !cur?.url || cur.index < 1) return false;
    const prev = nav.entries()[cur.index - 1]?.url;
    if (!prev) return false;
    const a = new URL(cur.url), b = new URL(prev);
    if (a.origin !== b.origin || a.pathname !== b.pathname) return false;
    // what differs is only parameters this one has and the previous lacks
    for (const [k, v] of b.searchParams) if (a.searchParams.get(k) !== v) return false;
    return [...a.searchParams.keys()].some((k) => !b.searchParams.has(k));
  }
}
