// App styles: temper modules, the Lucide icons the markup uses, and app-specific rules.
import '@tiaforge-ui/temper/core.css';
import '@tiaforge-ui/temper/app.css';
import '@tiaforge-ui/temper/menu.css';
import '@tiaforge-ui/temper/feedback.css';
import '@tiaforge-ui/temper/forms.css';
// drag.css: the states <alloy-drop> sets on the page's own elements (data-tm-lifted, data-tm-drop: an event chip
// dragged onto a calendar day; the mailboxes add their own fill in mail.scss).
import '@tiaforge-ui/temper/drag.css';
// expressive.css: the login page's front door (wash, display line) and the contacts page (wash, seeded avatars).
import '@tiaforge-ui/temper/expressive.css';
import 'virtual:temper-icons.css';
// The UI font (--tm-font-sans in app.scss), from npm: Vite bundles its files into the hashed assets.
import '@fontsource-variable/figtree';
import './app.scss';
