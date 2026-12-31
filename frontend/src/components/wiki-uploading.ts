// The script of <wiki-uploading>: follows the uploads and stops them.
import { transfers, watchUploads } from '../lib/wiki-upload.ts';
import { WikiUploadingComponent } from './wiki-uploading.html';

export class WikiUploading extends WikiUploadingComponent {
  #left?: () => void;
  #all = () => transfers(!!this.props.saving);

  connected() {
    this.#left = watchUploads(this.#show);
    this.#show();
    this.root.addEventListener('click', (e) => {
      const n = (e.target as Element).closest<HTMLElement>('.wiki-upload-stop')?.dataset.n;
      if (n) this.#all()[Number(n)]?.stop();
    });
  }

  disconnected() {
    this.#left?.();
    if (this.props.ends) this.#all().forEach((t) => t.stop());
  }

  #show = () => { this.state.files = this.#all().map(({ name, share }) => ({ name, share })); };
}
