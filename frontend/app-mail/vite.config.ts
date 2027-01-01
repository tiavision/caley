import { defineConfig } from 'vite';
import { resolve } from 'path';
import sinter from '@tiaforge-ui/sinter/vite';
import { licences } from '../scripts/licences.ts';

process.env.SN_CROSS_LATE ??= '0';   // (as in ../vite.config.ts)

// The Android app's mail page: `npm run build:app-mail` writes it into the app's assets, committed, so the app builds
// without Node. Rebuild it after a change here or a new sinter-mail (CI compares).
export default defineConfig({
  root: import.meta.dirname,
  plugins: [sinter({ typecheck: true, strict: true, prefetch: false, libraries: ['@tiavision/sinter-mail'] }), licences()],
  resolve: { dedupe: ['@tiaforge-ui/sinter'] },
  build: { outDir: resolve(import.meta.dirname, '../../android/app/src/main/assets/mail'), emptyOutDir: true, modulePreload: false },
});
