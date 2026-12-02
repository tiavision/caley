// Files the app is opened with (the File Handling API's `launchQueue`: the Android app supplies it,
// native/…/shell_bridge.js; a browser with an installed web app may too): each is read and handed to the page
// shown, as a `launch-file` event ({ file, text }, src/lib/launch.ts) on its element marked `data-launch-files`
// (the calendar: an .ics to import; contacts: a .vcf as a new contact). A file that arrives before the page is
// in waits for its `sn-page`.
import type { LaunchedFile } from '../lib/launch.ts';

interface LaunchParams {
  files: readonly { getFile(): Promise<File> }[];
}

const waiting: LaunchedFile[] = [];

function deliver(): void {
  const target = document.querySelector('[data-launch-files]');
  if (!target) return;
  for (const detail of waiting.splice(0)) target.dispatchEvent(new CustomEvent('launch-file', { detail, bubbles: true }));
}

const queue = (window as { launchQueue?: { setConsumer(consumer: (params: LaunchParams) => void): void } }).launchQueue;
queue?.setConsumer(async (params) => {
  for (const handle of params.files ?? []) {
    try {
      const file = await handle.getFile();
      waiting.push({ file, text: await file.text() });
    } catch {
      // not readable: nothing to open
    }
  }
  if (document.readyState !== 'loading') deliver();
});

document.addEventListener('sn-page', deliver);
