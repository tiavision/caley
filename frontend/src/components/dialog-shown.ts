// The script of <dialog-shown>: opens and closes the dialog it names as its `shown` prop says (a dialog's modal state
// is no attribute sinter can bind). The history side (a close by the user goes Back) is src/lib/dialog-history.ts.
import { closedByUrl, forgetUrlDialog, urlDialog } from '../lib/dialog-history.ts';
import { DialogShownComponent } from './dialog-shown.html';

/** how long opening waits for what the dialog shows (`waiting`), in ms: short enough that a tap still feels answered */
const WAIT = 300;

export class DialogShown extends DialogShownComponent {
  #dialog: HTMLDialogElement | null = null;
  /** the value the dialog was last opened for: closed by the user, it is not opened again for the same one */
  #value: string | null = null;
  #timer: ReturnType<typeof setTimeout> | undefined;

  // the dialog may come after this element in the page: looked up once the page is rendered
  connected() { queueMicrotask(() => this.propsChanged()); }

  propsChanged() {
    const d = this.#find(), { shown } = this.props;
    if (!d) return;
    if (shown) {
      // (after this render: the requests for what it shows have started then, and `waiting` says so)
      if (shown !== this.#value) queueMicrotask(() => this.#open());
      return;
    }
    this.#value = null;
    this.#stop();
    if (d.open) {
      closedByUrl(d);
      d.close();
    }
  }

  disconnected() {
    this.#stop();
    if (this.#dialog) forgetUrlDialog(this.#dialog);
    this.#dialog = null;
  }

  #open(late = false): void {
    const d = this.#dialog, { shown, waiting } = this.props;
    if (!d?.isConnected || !shown || shown === this.#value) return;
    if (waiting && !late && !d.open) {
      this.#timer ??= setTimeout(() => this.#open(true), WAIT);
      return;
    }
    this.#stop();
    this.#value = shown;
    if (d.open) return;
    d.showModal();
    // sinter renders a dialog's contents at its `toggle` event, which the browser sends a task later: a frame could show
    // the dialog as it was last time. Sent now, it is filled before it is painted.
    d.dispatchEvent(new Event('toggle'));
    // (sinter 0.27.0 tells the component scripts in it only after the next change of some state: without one an event's
    // description showed the text of the event opened before. Not needed once sinter does so as a dialog opens.)
    this.state.opened++;
  }

  #stop(): void {
    clearTimeout(this.#timer);
    this.#timer = undefined;
  }

  #find(): HTMLDialogElement | null {
    if (this.#dialog?.isConnected) return this.#dialog;
    const d = this.root.ownerDocument.getElementById(this.props.dialog);
    this.#dialog = d instanceof HTMLDialogElement ? d : null;
    if (this.#dialog) urlDialog(this.#dialog, this.props.param, () => this.emit('dialog-dismiss'));
    return this.#dialog;
  }
}
