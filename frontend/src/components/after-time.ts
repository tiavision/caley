// The script of <after-time>: a timer, as an event.
import { AfterTimeComponent } from './after-time.html';

export class AfterTime extends AfterTimeComponent {
  #timer: ReturnType<typeof setTimeout> | undefined;

  connected() {
    this.#timer = setTimeout(() => this.emit('elapsed'), this.props.ms);
  }

  disconnected() {
    clearTimeout(this.#timer);
  }
}
