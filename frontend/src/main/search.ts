// Search page (search/index.html, sinter): styles; helpers, actions and types come through sinter.
import '../styles/temper.ts';
import '../styles/events.scss';
import '../styles/notes.scss';
import '../styles/search.scss';
import { loadNotesSoon } from '../lib/note-load.ts';

// (an event's description)
loadNotesSoon();
