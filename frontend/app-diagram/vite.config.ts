import { defineConfig } from 'vite';
import { resolve } from 'path';
import { licences } from '../scripts/licences.ts';

// The Android app's Mermaid page: `npm run build:app-diagram` writes it into the app's assets, committed, so the app
// builds without Node. Rebuild it after a change here or a new mermaid (CI compares).
export default defineConfig({
  root: import.meta.dirname,
  plugins: [licences()],
  build: {
    outDir: resolve(import.meta.dirname, '../../android/app/src/main/assets/diagram'), emptyOutDir: true, modulePreload: false, target: 'es2022',
    // (one file: mermaid's own hundreds of small ones are for a network)
    chunkSizeWarningLimit: 5000, rolldownOptions: { output: { codeSplitting: false, entryFileNames: 'assets/[name].js' } },
  },
});
