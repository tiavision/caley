// The colours of code in Markdown (the wiki's pages, their public view, old versions): md.highlight
// with refractor (Prism's grammars). refractor is a lazy package (vite.config.ts), so this module loads with it, the
// first time a text with code in a known language is shown: until then a let that calls `colored` is undefined and the
// page draws the plain text. Whether a text has such code is `wikiHasCode` (src/lib/wiki.ts), which must not import this.
import { highlight, type CodeToken, type Highlighter, type Root } from '@tiaforge-ui/sinter-markdown';
import { refractor } from 'refractor';
import docker from 'refractor/docker';
import nginx from 'refractor/nginx';
import nix from 'refractor/nix';
import powershell from 'refractor/powershell';
import toml from 'refractor/toml';

[docker, nginx, nix, powershell, toml].forEach((language) => refractor.register(language));

// Prism's token types as the kinds sinter-markdown's highlight.css colours; a token not named here is as what it is in.
const KINDS: Record<string, string> = {
  comment: 'comment', prolog: 'comment', cdata: 'comment', shebang: 'comment',
  keyword: 'keyword', atrule: 'keyword', important: 'keyword', deleted: 'keyword',
  string: 'string', char: 'string', regex: 'string', url: 'string', 'attr-value': 'string', inserted: 'string', 'template-string': 'string',
  number: 'number', boolean: 'number', constant: 'number', symbol: 'number',
  'class-name': 'type', builtin: 'type', namespace: 'type',
  function: 'function', 'function-name': 'function', title: 'function',
  decorator: 'meta', annotation: 'meta', attribute: 'meta', directive: 'meta', doctype: 'meta', coord: 'meta', macro: 'meta',
  variable: 'label', label: 'label', parameter: 'label',
  property: 'property', key: 'property',
  tag: 'tag', selector: 'tag',
  'attr-name': 'attribute',
  // code again inside a string (`${…}`)
  interpolation: '',
};

type Node = ReturnType<typeof refractor.highlight>['children'][number];

function pieces(nodes: readonly Node[], kind: string, out: CodeToken[]): CodeToken[] {
  for (const n of nodes) {
    if (n.type === 'text') out.push([kind, n.value]);
    else if (n.type === 'element') {
      const types = (n.properties.className ?? []) as string[];
      const own = types.map((t) => KINDS[t]).find((k) => k !== undefined);
      pieces(n.children as Node[], own ?? kind, out);
    }
  }
  return out;
}

/** Code in pieces with their kinds; null for a language not known, which stays plain. */
export const highlighter: Highlighter = (code, lang) => {
  const name = lang.toLowerCase();
  return refractor.registered(name) ? pieces(refractor.highlight(code, name).children, '', []) : null;
};

/** The text with its code coloured; the same tree for the same text. */
export const colored = (doc: Root | null | undefined): Root | null => highlight(doc, highlighter) ?? null;
