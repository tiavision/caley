/// <reference types="vite/client" />
import { apis } from '../apis.ts';
import spec from '../openapi.json';
import wikiSpec from '../wiki-openapi.json';
import { MailWidthComponent } from '../node_modules/@tiavision/sinter-mail/sinter/components/mail-width.html';
// The app's components and the layout, for page tests: render(page, { ...app, … }).
// Without `scripts` the components render without their scripts (jsdom measures no layout and has no
// ResizeObserver); a test that needs one passes it: render(page, { ...app, scripts: { 'close-after': scripts['close-after'] } }).
const html = import.meta.glob<string>('./components/*.html', { query: '?raw', import: 'default', eager: true });
const ts = import.meta.glob(['./components/*.ts', '!./components/*.test.ts'], { eager: true });
// sinter-mail's components (<mail-body> and its internal ones), which the build takes from sinter({ libraries }):
// render() has no option for a component library, so they are passed as components of the app.
const library = import.meta.glob<string>('../node_modules/@tiavision/sinter-mail/sinter/components/**/*.html', { query: '?raw', import: 'default', eager: true });
// and their scripts: <mail-body> renders a body from data through its script builder (mail-view.ts), without which it
// renders nothing. jsdom lays nothing out and has no ResizeObserver, so <mail-width> reports a wide reader at once
// (`mailWidth('narrow')`: a phone's).
const libraryScripts = import.meta.glob(['../node_modules/@tiavision/sinter-mail/sinter/components/**/*.ts', '!**/mail-width.ts'], { eager: true });
// sinter-alloy's components and the scripts of those the pages use (split, range, month, day, drop, sortable, board, combobox, tabs, the
// calendar grid of the pickers), passed the same way.
const alloy = import.meta.glob<string>('../node_modules/@tiavision/sinter-alloy/sinter/components/**/*.html', { query: '?raw', import: 'default', eager: true });
const alloyScripts = import.meta.glob(['../node_modules/@tiavision/sinter-alloy/sinter/components/{alloy-split,alloy-range,alloy-month,alloy-day,alloy-drop,alloy-sortable,alloy-board,alloy-combobox,alloy-tabs,internal/alloy-calendar}.ts'], { eager: true });
// sinter-markdown's and sinter-richtext's components (the wiki page). <md-doc>'s script draws a page; <rt-visual>'s
// (ProseMirror) needs a browser: a test sends its `change`.
const wiki = import.meta.glob<string>(['../node_modules/@tiaforge-ui/sinter-markdown/sinter/components/**/*.html', '../node_modules/@tiavision/sinter-richtext/sinter/components/**/*.html'], { query: '?raw', import: 'default', eager: true });
const wikiScripts = import.meta.glob(['../node_modules/@tiaforge-ui/sinter-markdown/sinter/components/**/*.ts', '!**/*.early.ts'], { eager: true });
const layouts = import.meta.glob<string>('./layouts/*.html', { query: '?raw', import: 'default', eager: true });

const name = (path: string) => path.replace(/^.*\//, '').replace(/\.(html|ts)$/, '');

export const components: Record<string, string> = Object.fromEntries([...Object.entries(library), ...Object.entries(alloy), ...Object.entries(wiki), ...Object.entries(html)].map(([p, t]) => [name(p), t]));
export const scripts: Record<string, unknown> = Object.fromEntries(Object.entries(ts).map(([p, mod]) => [name(p), mod]));
export const layoutFiles: Record<string, string> = Object.fromEntries(Object.entries(layouts).map(([p, t]) => [name(p), t]));

/** <mail-width>'s script for page tests: it reports `media` once it is in the page. */
export function mailWidth(media: 'wide' | 'narrow') {
  return { MailWidth: class extends MailWidthComponent { connected() { this.emit('media', media); } } };
}

// the build's APIs, with the spec (paths in the markup are relative to /api: mocks still name the full URL)
// sinter-mail is a lazy package (vite.config.ts): its helper namespace `email` (src/sinter.helpers.ts) reaches the pages
// as a helper that waits, which render() takes as `lazyHelpers`; here it loads at once.
const lazyHelpers = {
  email: {
    members: ['parse', 'plain', 'text', 'links', 'unquoted', 'progressive', 'mime', 'bytes', 'imageType', 'forget'],
    load: () => import('@tiavision/sinter-mail'),
  },
};

/** The actions <note-link> names, for the pages whose forms have notes (a task's, an event's): nothing to link to. */
export const noteLinks = {
  notes: { openedLast: async () => [], pagesLast: async () => [], insert: async () => true, webLink: () => {} },
  find: { pages: async () => ({ pages: [], whole: true }) },
};

export const app = {
  components, layouts: layoutFiles, apis: apis(spec, wikiSpec), lazyHelpers,
  scripts: { ...Object.fromEntries([...Object.entries(libraryScripts), ...Object.entries(alloyScripts), ...Object.entries(wikiScripts)].map(([p, mod]) => [name(p), mod])), 'mail-width': mailWidth('wide'),
    // <dialog-shown> only opens and closes a dialog (the event detail kept in the URL), which jsdom does (test-dom.ts)
    'dialog-shown': scripts['dialog-shown'] },
};
