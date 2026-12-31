// The script of <wiki-size>: asks how large the file is (a HEAD request, once per page load: a file never changes).
import { apiFetch } from '../lib/api.ts';
import { WikiSizeComponent } from './wiki-size.html';

const sizes = new Map<string, Promise<number | null>>();

function sizeOf(url: string): Promise<number | null> {
  let size = sizes.get(url);
  if (!size) {
    size = apiFetch(url, { method: 'HEAD' }).then((r) => (r.ok && Number(r.headers.get('content-length'))) || null);
    sizes.set(url, size);
    size.catch(() => sizes.delete(url));
  }
  return size;
}

export class WikiSize extends WikiSizeComponent {
  #url = '';

  connected() {
    void this.#look();
  }

  propsChanged() {
    if (this.props.url !== this.#url) void this.#look();
  }

  async #look(): Promise<void> {
    const url = (this.#url = this.props.url);
    const size = await sizeOf(url).catch(() => null);
    if (this.#url === url) this.state.size = size;
  }
}
