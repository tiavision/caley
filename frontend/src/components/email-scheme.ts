// The script of <email-scheme>: the system's colour scheme, as an event (light where the browser cannot say).
import { EmailSchemeComponent } from './email-scheme.html';

export class EmailScheme extends EmailSchemeComponent {
  #query: MediaQueryList | null = null;
  #report = () => this.emit('scheme', this.#query?.matches ? 'dark' : 'light');

  connected() {
    this.#query = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)') : null;
    this.#query?.addEventListener('change', this.#report);
    this.#report();
  }

  disconnected() {
    this.#query?.removeEventListener('change', this.#report);
    this.#query = null;
  }
}
