// node bench.mjs '<runs as JSON>' [port]: the test in Chromium without a window; prints the page's text and results.json's path.
import { chromium } from 'playwright-core';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
const runs = JSON.parse(process.argv[2] ?? '[{"kind":"words","cipher":true,"single":true}]'), port = process.argv[3] ?? 8090;
const profile = mkdtempSync(`${tmpdir()}/search-test-`);
const context = await chromium.launchPersistentContext(profile, { executablePath: process.env.CHROMIUM ?? '/opt/pw-browsers/chromium', headless: true, args: ['--no-sandbox'] });
const page = await context.newPage();
page.on('pageerror', (e) => console.error('page:', e.message));
await page.goto(`http://localhost:${port}/`);
await page.evaluate((r) => window.all(r), runs);
console.log(await page.textContent('#out'), await page.textContent('#now'));
if (process.env.OUT) writeFileSync(process.env.OUT, JSON.stringify(await page.evaluate(() => window.finished), null, 1));
await context.close();
rmSync(profile, { recursive: true, force: true });
