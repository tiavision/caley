// The script of <file-upload>: sends the file with XMLHttpRequest, the only request that tells how much has gone.
import { loginUrl } from '../lib/return-url.ts';
import type { SharedFile } from '../lib/storage.ts';
import { FileUploadComponent } from './file-upload.html';

export class FileUpload extends FileUploadComponent {
  #request: XMLHttpRequest | null = null;

  connected() {
    const request = this.#request = new XMLHttpRequest();
    const { file } = this.props;
    request.open('POST', `/api/storage/link?name=${encodeURIComponent(file.name)}`);
    request.setRequestHeader('Content-Type', 'application/octet-stream');
    request.upload.onprogress = (e) => { if (e.lengthComputable && e.total) this.state.share = e.loaded / e.total; };
    // (all of it is with Caley; the storage may still take a while)
    request.upload.onload = () => { this.state.share = 1; };
    request.onload = () => {
      if (request.status === 401) { window.location.href = loginUrl(); return; }
      let answer: SharedFile | { error?: string } | null = null;
      try { answer = JSON.parse(request.responseText) as SharedFile | { error?: string }; } catch { /* a proxy's page */ }
      if (request.status === 200 && answer && 'url' in answer) this.emit('upload-done', answer);
      // (a proxy in front of Caley with a limit of its own)
      else this.emit('upload-failed', request.status === 413 ? 'storage_too_large' : (answer && 'error' in answer && answer.error) || 'storage_failed');
    };
    request.onerror = () => this.emit('upload-failed', 'storage_failed');
    // (sent as bytes: a File's own type would go as the Content-Type otherwise)
    request.send(file);
  }

  disconnected() {
    this.#request?.abort();
  }
}
