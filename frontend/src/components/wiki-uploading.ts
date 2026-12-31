// The script of <wiki-uploading>: follows the uploads and stops them.
import { stopUploads, uploads, watchUploads } from '../lib/wiki-upload.ts';
import { WikiUploadingComponent } from './wiki-uploading.html';

export class WikiUploading extends WikiUploadingComponent {
  #left?: () => void;

  connected() {
    this.#left = watchUploads(this.#show);
    this.#show();
    this.root.addEventListener('click', (e) => {
      const n = (e.target as Element).closest<HTMLElement>('.wiki-upload-stop')?.dataset.n;
      if (n) uploads()[Number(n)]?.stop();
    });
  }

  disconnected() {
    this.#left?.();
    if (this.props.ends) stopUploads();
  }

  #show = () => { this.state.files = uploads().map(({ name, share }) => ({ name, share })); };
}
