import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import type { Plugin } from 'vite';

/** Writes `licences.json` beside a page built for the Android app: the packages whose code is in the page, each with its
 *  licence's name and text. The app's settings show them (android's `Licences.kt`), and CI finds them stale with the page. */
export function licences(): Plugin {
  return {
    name: 'licences',
    generateBundle(_, bundle) {
      const roots = new Set<string>();
      for (const file of Object.values(bundle)) {
        if (file.type !== 'chunk') continue;
        for (const [id, module] of Object.entries(file.modules)) if (module.renderedLength > 0) { const root = packageOf(id); if (root) roots.add(root); }
      }
      const seen = new Map<string, { name: string; licence: string; text: string }>();
      for (const root of roots) {
        const about = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8')) as { name: string; license?: string | { type: string }; author?: string | { name: string } };
        const files = readdirSync(root, { withFileTypes: true }).filter((f) => /^(licen[cs]e|copying|notice)/i.test(f.name) && !/\.(js|ts|json)$/.test(f.name))
          .flatMap((f) => (f.isDirectory() ? readdirSync(resolve(root, f.name)).map((name) => `${f.name}/${name}`) : [f.name])).sort();
        const author = typeof about.author === 'string' ? about.author : about.author?.name;
        seen.set(about.name, {
          name: about.name,
          licence: typeof about.license === 'string' ? about.license : (about.license?.type ?? ''),
          // (a package without the text names its author at least)
          text: files.map((name) => readFileSync(resolve(root, name), 'utf8').trim()).join('\n\n') || (author ? `Copyright ${author}` : ''),
        });
      }
      const all = [...seen.values()].sort((a, b) => (a.name < b.name ? -1 : 1));
      this.emitFile({ type: 'asset', fileName: 'licences.json', source: JSON.stringify(all, null, 1) + '\n' });
    },
  };
}

/** The folder of the package the module `id` is from; none for the app's own. */
function packageOf(id: string): string | null {
  const path = id.replace(/^\0+/, '').split('?')[0]!;
  if (!path.includes('/node_modules/')) return null;
  for (let at = dirname(path); at.includes('/node_modules/'); at = dirname(at)) {
    const about = resolve(at, 'package.json');
    if (existsSync(about) && (JSON.parse(readFileSync(about, 'utf8')) as { name?: string; version?: string }).version) return at;
  }
  return null;
}
