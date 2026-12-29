// Calendar page (calendar/index.html, sinter): styles; helpers, actions and types come through sinter.
import '../styles/temper.ts';
import '../styles/events.scss';
import '../styles/notes.scss';
import '../styles/calendar.scss';
import '../styles/calendar-tasks.scss';
import { loadNotesSoon } from '../lib/note-load.ts';

// (an event's description)
loadNotesSoon();
