// The script of <dialog-open>: opens the dialog right before it once it is rendered.
import { DialogOpenComponent } from './dialog-open.html';

export class DialogOpen extends DialogOpenComponent {
  connected() {
    queueMicrotask(() => {
      const d = this.root.previousElementSibling;
      if (d instanceof HTMLDialogElement && d.isConnected && !d.open) d.showModal();
    });
  }
}
