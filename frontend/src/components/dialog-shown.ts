// The script of <dialog-shown>: opens and closes the dialog it names as its `open` prop says (a dialog's modal state
// is no attribute sinter can bind). The history side (a close by the user goes Back) is src/lib/dialog-history.ts.
import { closedByUrl, forgetUrlDialog, urlDialog } from '../lib/dialog-history.ts';
import { DialogShownComponent } from './dialog-shown.html';

export class DialogShown extends DialogShownComponent {
  #dialog: HTMLDialogElement | null = null;

  // the dialog may come after this element in the page: looked up once the page is rendered
  connected() { queueMicrotask(() => this.propsChanged()); }

  propsChanged() {
    const d = this.#find();
    if (!d) return;
    if (this.props.open && !d.open) d.showModal();
    else if (!this.props.open && d.open) {
      closedByUrl(d);
      d.close();
    }
  }

  disconnected() {
    if (this.#dialog) forgetUrlDialog(this.#dialog);
    this.#dialog = null;
  }

  #find(): HTMLDialogElement | null {
    if (this.#dialog?.isConnected) return this.#dialog;
    const d = this.root.ownerDocument.getElementById(this.props.dialog);
    this.#dialog = d instanceof HTMLDialogElement ? d : null;
    if (this.#dialog) urlDialog(this.#dialog, () => this.emit('dialog-dismiss'));
    return this.#dialog;
  }
}
