// The script of <unsaved-watch>: the browser's own question before it unloads the page.
import { UnsavedWatchComponent } from './unsaved-watch.html';

export class UnsavedWatch extends UnsavedWatchComponent {
  #ask = (event: BeforeUnloadEvent) => { if (this.props.unsaved) event.preventDefault(); };

  connected() {
    window.addEventListener('beforeunload', this.#ask);
  }

  disconnected() {
    window.removeEventListener('beforeunload', this.#ask);
  }
}
