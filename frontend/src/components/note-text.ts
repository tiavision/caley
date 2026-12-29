// The script of <note-text>: the text parsed, once the parser is there.
import { loadNotes, noteParser } from '../lib/note-load.ts';
import { noteHasFormat } from '../lib/note-plain.ts';
import { NoteTextComponent } from './note-text.html';

export class NoteText extends NoteTextComponent {
  #text: string | null = null;

  connected() { void this.#read(); }

  propsChanged() { void this.#read(); }

  async #read(): Promise<void> {
    const { text } = this.props;
    if (text === this.#text) return;
    this.#text = text;
    const there = noteHasFormat(text) ? noteParser() : null;
    this.state.doc = there ? there.noteDoc(text) : null;
    if (there || !noteHasFormat(text)) return;
    try {
      const { noteDoc } = await loadNotes();
      if (text === this.#text) this.state.doc = noteDoc(text);
    } catch { /* (the parser could not be loaded: the text stays as it is written) */ }
  }
}
