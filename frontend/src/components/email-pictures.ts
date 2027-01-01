// The script of <email-pictures>.
import { dataUrlOf } from '../lib/dropped-files.ts';
import { EmailPicturesComponent } from './email-pictures.html';

export class EmailPictures extends EmailPicturesComponent {
  #drawn = new MutationObserver(() => this.#show());
  #urls = new Map<string, Promise<string>>();

  connected() {
    this.#drawn.observe(this.root, { subtree: true, childList: true, attributeFilter: ['src'] });
    this.#show();
  }

  // (`body` too: a pasted picture may be drawn before the page has the text it is in)
  propsChanged() {
    this.#show();
  }

  disconnected() {
    this.#drawn.disconnect();
  }

  #show() {
    for (const img of this.root.querySelectorAll<HTMLImageElement>('[contenteditable] img[src]:not(.ProseMirror-separator)')) {
      const src = img.getAttribute('src')!;
      if (src.startsWith('data:')) continue;
      const picture = this.props.pictures.find((p) => src === `cid:${p.cid}`);
      if (picture) void this.#draw(img, src, picture.file); else this.emit('picture-foreign', src);
    }
  }

  async #draw(img: HTMLImageElement, src: string, file: File) {
    let url = this.#urls.get(src);
    if (!url) this.#urls.set(src, url = dataUrlOf(file));
    try {
      const data = await url;
      if (img.getAttribute('src') === src) img.src = data;
    } catch (e) {
      console.error('[mail] a picture cannot be read', e);
    }
  }
}
