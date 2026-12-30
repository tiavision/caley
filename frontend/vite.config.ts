import { defineConfig } from 'vite';
import { existsSync } from 'fs';
import { resolve } from 'path';
import temper from '@tiaforge-ui/temper/vite';
import sinter from '@tiaforge-ui/sinter/vite';
import { apis } from './apis.ts';
import pageIcons from './src/lib/page-icons.json' with { type: 'json' };

const root = import.meta.dirname;

// sinter runs the build's helper calls a second time in a fresh copy of the helpers (SN534), by default in a worker, which
// does not end once the helpers reach an import cycle (sinter-mail's mime modules): in 0.26.0 the build hung there, 0.26.1
// waits for it for minutes. '0' runs the same check on the build's own thread, in a second.
process.env.SN_CROSS_LATE ??= '0';

export default defineConfig({
  appType: 'mpa',
  plugins: [
    // Every HTML entry is compiled by sinter (src/components/, src/layouts/, src/sinter.{config,helpers,actions,types,content}.ts). The
    // languages and messages come from the content module (src/sinter.content.ts): messages/{locale}.json of project.inlang.
    // fonts.preload: the UI font (Figtree, @fontsource-variable/figtree) is preloaded, so a first visit does not paint the fallback font first.
    // apis: the backend's JSON API (apis.ts, described by openapi.json) and the wiki's (wiki-openapi.json).
    // libraries: sinter-mail's <mail-body> (a mail body parsed by its email.parse, src/sinter.helpers.ts) and <mail-width>;
    // sinter-alloy's <alloy-split> (the mail columns), <alloy-range> (the search and mail search dates) and <alloy-month>
    // (the calendar's month picker); sinter-markdown's <md-doc> (a wiki page) and sinter-richtext's <rt-visual> (its editor).
    // lazy: openpgp, and sinter-mail: its parser, its MIME reader and its component scripts (<mail-body>'s builder,
    // <mail-width>, <mail-warm>) load on first use, off the mail pages' bundle; <mail-warm> starts that while the page
    // waits for the message. The actions await every mail.* call.
    // sinter-richtext (ProseMirror) loads when a wiki page is first edited, refractor when a text with code is shown.
    // compileHints: V8 compiles each page module as it loads (the mail pages parse a mail in the browser at once).
    sinter({
      typecheck: true, strict: true, embed: true, localePrefix: true, swap: true, compileHints: true, lazy: ['openpgp', '@tiavision/sinter-mail', '@tiavision/sinter-richtext', 'refractor'], fonts: { preload: ['Figtree Variable'] },
      libraries: ['@tiavision/sinter-mail', '@tiavision/sinter-alloy', '@tiaforge-ui/sinter-markdown', '@tiavision/sinter-richtext'],
      apis: apis('openapi.json', 'wiki-openapi.json'),
    }),
    // temper check on all markup and CSS (errors fail the build); serves the Lucide icons the markup names.
    // sinter-alloy's components are among the paths, so the icons they name are served.
    // Only existing paths: temper stops the build on a missing one (components and layouts are under src/).
    // `include`: the icons <page-mark> gives wiki pages.
    // `inspect`: the dev server also audits the rendered page (overflow, contrast, clipped text, opened dialogs) and
    // prints findings in its terminal; agents check the build with `npm run inspect` instead.
    temper({ paths: ['src', 'index.html', 'calendar', 'tasks', 'wiki', 's', 'connect', 'contacts', 'mail', 'search', 'find', 'settings', 'node_modules/@tiavision/sinter-alloy/sinter/components'].map((p) => resolve(root, p)).filter(existsSync), icons: { lucide: true, include: pageIcons.map((s) => s.icon) }, prune: true, inspect: true }),
  ],
  // one sinter and one temper for the app and its libraries (sinter-alloy's components find the page's app through
  // sinter's instance()), and one Yjs, which knows its own objects only
  resolve: { dedupe: ['@tiaforge-ui/sinter', '@tiaforge-ui/temper', 'yjs'] },
  css: {
    preprocessorOptions: {
      scss: {},
    },
  },
  build: {
    // Typlet's smallest fonts would be data: URLs, which the CSP (default-src 'self') does not load.
    assetsInlineLimit: (file) => (/\.(woff2?|ttf)$/.test(file) ? false : undefined),
    rollupOptions: {
      input: {
        index: resolve(root, 'index.html'),
        calendar: resolve(root, 'calendar/index.html'),
        tasks: resolve(root, 'tasks/index.html'),
        wiki: resolve(root, 'wiki/index.html'),
        wikiPublic: resolve(root, 's/index.html'),
        connect: resolve(root, 'connect/index.html'),
        settings: resolve(root, 'settings/index.html'),
        search: resolve(root, 'search/index.html'),
        find: resolve(root, 'find/index.html'),
        contacts: resolve(root, 'contacts/index.html'),
        mail: resolve(root, 'mail/index.html'),
        mailView: resolve(root, 'mail/view/index.html'),
      },
    },
  },
  server: {
    proxy: {
      '/api': { target: 'http://localhost:3000', changeOrigin: true },
      '/wiki-api': { target: 'http://localhost:3000', ws: true },
      '/auth': 'http://localhost:3000',
      '/logout': 'http://localhost:3000',
    },
  },
});
