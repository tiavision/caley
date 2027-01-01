// node serve.mjs [port]: the test's files, for this computer only (a phone reaches them with `adb reverse tcp:8090 tcp:8090`).
import { createServer } from 'node:http';
import { readFile } from 'node:fs/promises';
const types = { html: 'text/html', js: 'text/javascript', wasm: 'application/wasm', json: 'application/json', bin: 'application/octet-stream' };
const port = Number(process.argv[2] ?? 8090);
createServer(async (q, a) => {
  const path = new URL(q.url, 'http://x').pathname, file = path === '/' ? 'index.html' : path.slice(1);
  if (!/^(data\/)?[\w-]+\.\w+$/.test(file)) return a.writeHead(404).end();
  try { const b = await readFile(new URL(`site/${file}`, import.meta.url)); a.writeHead(200, { 'Content-Type': types[file.split('.').pop()] ?? 'text/plain', 'Cache-Control': 'no-store' }).end(b); } catch { a.writeHead(404).end(); }
}).listen(port, '127.0.0.1', () => console.log(`http://localhost:${port}/`));
