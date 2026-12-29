import { readFileSync, readdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { defineConfig, type Plugin } from 'vite';
import woff2 from 'wawoff2';
import { licences } from '../scripts/licences.ts';

const typletFonts = resolve(import.meta.dirname, '../node_modules/typlet/fonts');

/** Typlet's fonts for the app, which draws the glyphs itself: as TrueType, since Android reads no WOFF2, and in
 *  `app:fonts` which of the files has which characters (typlet.css's ranges). The page itself draws nothing with them but
 *  what `mathml.ts` makes a picture of. */
function fonts(): Plugin {
  const css = readFileSync(resolve(typletFonts, 'typlet.css'), 'utf8');
  const faces = [...css.matchAll(/@font-face \{([^}]*)\}/g)].map(([, face]) => ({
    file: /typlet-newcm-math-([\w-]+)\.woff2/.exec(face!)![1]!,
    bold: /font-weight: bold/.test(face!),
    ranges: /unicode-range: ([^;]*)/.exec(face!)![1]!.split(',').map((r) => r.trim().slice(2).split('-').map((n) => parseInt(n, 16))).map(([from, to]) => [from, to ?? from]),
  }));
  const styles = css.replace(/@font-face \{[^}]*\}/g, '').replace(/\/\*[\s\S]*?\*\//g, '').trim();
  return {
    name: 'app-fonts',
    enforce: 'pre',
    resolveId(id) {
      if (id === 'typlet/fonts/typlet.css') return '\0no-styles';
      if (id === 'app:fonts') return '\0app-fonts';
    },
    load(id) {
      if (id === '\0no-styles') return 'export {};';
      // (of two files that have a character, a browser takes the one declared last)
      if (id === '\0app-fonts') return `export const faces = ${JSON.stringify(faces.reverse())}; export const styles = ${JSON.stringify(styles)};`;
    },
    async generateBundle() {
      for (const { file } of faces) this.emitFile({ type: 'asset', fileName: `fonts/${file}.ttf`, source: await woff2.decompress(readFileSync(resolve(typletFonts, `typlet-newcm-math-${file}.woff2`))) });
      for (const name of readdirSync(typletFonts).filter((f) => f.endsWith('.txt'))) this.emitFile({ type: 'asset', fileName: `fonts/${name}`, source: readFileSync(resolve(typletFonts, name)) });
    },
  };
}

// The Android app's formula page: `npm run build:app-formula` writes it into the app's assets, committed, so the app
// builds without Node. Rebuild it after a change here or a new typlet (CI compares).
export default defineConfig({
  root: import.meta.dirname,
  plugins: [fonts(), licences()],
  build: {
    outDir: resolve(import.meta.dirname, '../../android/app/src/main/assets/formula'), emptyOutDir: true, modulePreload: false, target: 'es2022',
    rolldownOptions: { output: { codeSplitting: false, entryFileNames: 'assets/[name].js' } },
  },
});
