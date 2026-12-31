// <wiki-files> with stand-ins for the decryption (src/lib/sealed-files.test.ts has that).
import { expect, test, vi } from 'vitest';
import { render } from '@tiaforge-ui/sinter/testing';
import '../test-dom.ts';
import * as helpers from '../sinter.helpers.ts';
import { app, scripts } from '../test-components.ts';
import { messages } from '../test-messages.ts';

const files = vi.hoisted(() => ({ open: vi.fn(), imageUrl: vi.fn(), save: vi.fn() }));
vi.mock('../lib/sealed-files.ts', () => files);

const at = (n: string) => `/wiki-api/media/${n.repeat(26)}/${n.repeat(32)}.sealed`;
const page = `<div data-sn-state="{ space: 'e.S', url: '${at('1')}', failed: 0 }">
  <button data-sn-on-click="url = '${at('2')}'"></button>
  <wiki-files data-sn-with="{ space }" data-sn-on-wiki-file-error="failed = failed + 1">
    <wiki-picture data-sn-with="{ url, alt: 'Boat', title: null }"></wiki-picture>
    <a href="${at('3')}">contract.pdf</a>
    <div class="editor" contenteditable="true"></div>
  </wiki-files>
  <output data-sn-text="failed"></output>
</div>`;

const shown = async () => {
  files.open.mockReset().mockImplementation(async (url: string) => (url === at('4') ? Promise.reject(new Error('other')) : { name: url }));
  files.imageUrl.mockReset().mockImplementation(async (f: { name: string }) => `data:image/png;base64,${f.name.slice(16, 17)}`);
  files.save.mockReset();
  const t = await render(page, { ...app, helpers, messages, locale: 'en', scripts: { ...app.scripts, 'wiki-files': scripts['wiki-files'] } });
  return { ...t, container: document.body };
};
const image = (t: { container: Element }) => t.container.querySelector('.wiki-picture img') as HTMLImageElement;

test('an encrypted image is asked for only to be decrypted, and again when it is another one', async () => {
  const t = await shown();
  expect(image(t).getAttribute('src')).not.toBe(at('1'));
  await vi.waitFor(() => expect(image(t).src).toBe('data:image/png;base64,1'));
  t.container.querySelector('button')!.click();
  await vi.waitFor(() => expect(image(t).src).toBe('data:image/png;base64,2'));
  expect(files.open.mock.calls).toEqual([[at('1'), 'e.S'], [at('2'), 'e.S']]);
});

test("the editor's images too; one that does not open shows its description", async () => {
  const t = await shown();
  const editor = t.container.querySelector('.editor')!;
  editor.innerHTML = `<img alt="a" src="${at('3')}"><img alt="b" src="${at('4')}"><img alt="c" src="/wiki-api/media/x/y.png">`;
  vi.spyOn(console, 'error').mockImplementation(() => {});
  const [a, b, c] = editor.querySelectorAll('img');
  await vi.waitFor(() => expect(a!.src).toBe('data:image/png;base64,3'));
  await vi.waitFor(() => expect(b!.dataset.failed).toBe(''));
  expect(c!.getAttribute('src')).toBe('/wiki-api/media/x/y.png');
});

test('a link to an encrypted file saves it', async () => {
  const t = await shown();
  const link = t.container.querySelector('a')!, click = () => link.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
  expect(click()).toBe(false);
  await vi.waitFor(() => expect(files.save).toHaveBeenCalledWith({ name: at('3') }));
  vi.spyOn(console, 'error').mockImplementation(() => {});
  files.open.mockRejectedValue(new Error('gone'));
  click();
  await vi.waitFor(() => expect(t.container.querySelector('output')!.textContent).toBe('1'));
});
