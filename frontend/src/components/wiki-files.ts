// The script of <wiki-files>: <wiki-picture> leaves an encrypted image's address in `data-sealed`, the editor (sinter-richtext)
// in `src`, where it takes no notice of another one put there.
import { sealedFileUrl, wikiSealed } from '../lib/wiki.ts';
import { Stopped } from '../lib/wiki-upload.ts';
import { WikiFilesComponent } from './wiki-files.html';

// (it reaches openpgp, which an ordinary wiki does without)
const files = () => import('../lib/sealed-files.ts');

const IMAGES = 'img[data-sealed], img[src$=".sealed"]';

export class WikiFiles extends WikiFilesComponent {
  #drawn = new MutationObserver(() => this.#show());
  /** The address each image shows, or is about to. */
  #shown = new WeakMap<HTMLImageElement, string>();

  connected() {
    this.#watch();
    this.root.addEventListener('click', this.#opened, true);
    this.root.addEventListener('auxclick', this.#opened, true);
  }

  propsChanged() {
    this.#shown = new WeakMap();
    this.#watch();
  }

  disconnected() {
    this.#drawn.disconnect();
  }

  #watch() {
    this.#drawn.disconnect();
    if (!wikiSealed(this.props.space)) return;
    this.#drawn.observe(this.root, { subtree: true, childList: true, attributeFilter: ['src', 'data-sealed'] });
    this.#show();
  }

  #show() {
    for (const img of this.root.querySelectorAll<HTMLImageElement>(IMAGES)) {
      const src = img.getAttribute('src'), url = src?.endsWith('.sealed') ? src : img.dataset.sealed!;
      if (this.#shown.get(img) !== url && sealedFileUrl(url)) void this.#draw(img, url);
    }
  }

  async #draw(img: HTMLImageElement, url: string) {
    this.#shown.set(img, url);
    delete img.dataset.failed;
    try {
      const { imageUrl, open } = await files();
      const data = await imageUrl(await open(url, this.props.space));
      if (this.#shown.get(img) === url) img.src = data;
    } catch (e) {
      console.error('[wiki] an encrypted image does not open', e);
      // (its description stands there)
      if (this.#shown.get(img) === url) img.dataset.failed = '';
    }
  }

  #opened = async (event: MouseEvent) => {
    const link = (event.target as Element).closest('a'), url = link?.getAttribute('href') ?? '';
    if (event.button > 1 || !wikiSealed(this.props.space) || !sealedFileUrl(url) || link!.closest('[contenteditable="true"]')) return;
    event.preventDefault();
    try {
      const { open, save } = await files();
      save(await open(url, this.props.space));
    } catch (e) {
      if (e instanceof Stopped) return;
      console.error('[wiki] an encrypted file does not open', e);
      this.emit('wiki-file-error', null);
    }
  };
}
