import { build } from 'esbuild';
import { copyFileSync } from 'node:fs';
await build({ entryPoints: ['src/worker.js', 'src/page.js'], outdir: 'site', bundle: true, format: 'esm', minify: true, external: ['module', 'node:*'], logLevel: 'warning' });
copyFileSync('node_modules/@journeyapps/wa-sqlite/dist/mc-wa-sqlite.wasm', 'site/mc-wa-sqlite.wasm');
