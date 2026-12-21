// temper draws `data-tm-icon` on a button, a link or a summary as a ::before in front of its content; on any other
// element the element itself becomes the icon (1.125em wide, masked to the icon's shape), so whatever it holds is cut
// away. The compose dialog's attachment chips were an <li data-tm-icon>: only a paperclip showed, no name, no size, no
// remove button. An icon beside the text of such an element is an empty <span data-tm-icon> of its own.
import { expect, test } from 'vitest';
import { globSync, readFileSync } from 'node:fs';
import { dirname } from 'node:path';

const root = dirname(import.meta.dirname);   // frontend/
const pages = globSync(['*.html', '*/**/*.html'], { cwd: root, exclude: (f) => /^(node_modules|dist)\b/.test(f) });

/** Elements of a page or component (inside templates too) that temper would draw as an icon while they hold content. */
function iconsWithContent(html: string): string[] {
  const found: string[] = [];
  const walk = (node: ParentNode) => {
    for (const el of node.querySelectorAll('[data-tm-icon]')) {
      if (['BUTTON', 'A', 'SUMMARY'].includes(el.tagName) || el.getAttribute('data-tm-icon') === '') continue;
      if (el.children.length > 0 || el.textContent!.trim() !== '' || el.hasAttribute('data-sn-text') || el.hasAttribute('data-sn-html')) {
        found.push(el.outerHTML.slice(0, 120));
      }
    }
    for (const t of node.querySelectorAll('template')) walk(t.content);
  };
  walk(new DOMParser().parseFromString(html, 'text/html'));
  return found;
}

test('the pages are found', () => {
  expect(pages).toContain('src/components/email-compose.html');
});

test.each(pages)('%s: no element but a button, link or summary carries data-tm-icon around content', (file) => {
  expect(iconsWithContent(readFileSync(`${root}/${file}`, 'utf8'))).toEqual([]);
});

test('the check finds the attachment chip as it was', () => {
  expect(iconsWithContent('<template><li class="mail-attachment-chip" data-tm-icon="paperclip"><span>a.txt</span></li></template>')).toHaveLength(1);
  expect(iconsWithContent('<li class="mail-attachment-chip"><span data-tm-icon="paperclip" aria-hidden="true"></span><span>a.txt</span></li>')).toEqual([]);
});
