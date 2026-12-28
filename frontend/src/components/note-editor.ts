// The script of <note-editor>: between the note as it is stored and the editor's Markdown (src/lib/note-text.ts).
import { NoteEditorComponent } from './note-editor.html';

export class NoteEditor extends NoteEditorComponent {
  #lib: typeof import('../lib/note-text.ts') | null = null;
  /** the note as the editor has it: any other value is another text */
  #note: string | null = null;

  connected() {
    this.root.addEventListener('change', this.#edited);
    this.state.ready = 'wait';
    void this.#load();
  }

  propsChanged() {
    if (this.#lib && this.props.value !== this.#note) this.#show();
  }

  async #load(): Promise<void> {
    try {
      this.#lib = await import('../lib/note-text.ts');
    } catch {
      this.state.ready = 'no';
      return;
    }
    this.#show();
    this.state.ready = 'yes';
  }

  #show() {
    this.#note = this.props.value;
    this.state.shown = this.#lib!.noteForEditor(this.#note);
    this.state.round++;
  }

  // (a `change` without a text is a native one, from a field in the editor)
  #edited = (event: Event) => {
    const text = (event as CustomEvent<unknown>).detail;
    if (!this.#lib || typeof text !== 'string') return;
    this.state.shown = text;
    this.#note = this.#lib.noteFromEditor(text);
    this.emit('note', this.#note);
  };
}
