import { defineConfig } from 'vite';
import { readFileSync } from 'fs';
import { resolve } from 'path';
import { licences } from '../scripts/licences.ts';

const here = import.meta.dirname;

// The Android app's encryption page: `npm run build:app-vault` writes it into the app's assets, committed, so the app
// builds without Node. Rebuild it after a change here or to what it takes from src/ (CI compares). It is no sinter page:
// the web's modules are used as they are, only their messages come from the files directly.
export default defineConfig({
  root: here,
  plugins: [{
    name: 'messages',
    resolveId: (id) => (id === 'virtual:messages' ? '\0messages' : null),
    load(id) {
      if (id !== '\0messages') return null;
      const read = (lang: string) => Object.fromEntries(Object.entries(JSON.parse(readFileSync(resolve(here, `../messages/${lang}.json`), 'utf8')) as Record<string, string>).filter(([key]) => /^(pgp|mail|sealed|wiki)_/.test(key)));
      return `export default ${JSON.stringify({ en: read('en'), de: read('de') })}`;
    },
  }, licences()],
  resolve: { alias: [{ find: /^@tiaforge-ui\/sinter\/messages$/, replacement: resolve(here, 'src/messages.ts') }], dedupe: ['@tiaforge-ui/sinter'] },
  build: { outDir: resolve(here, '../../android/app/src/main/assets/vault'), emptyOutDir: true, modulePreload: false, target: 'es2022', rolldownOptions: { output: { codeSplitting: false } } },
});
