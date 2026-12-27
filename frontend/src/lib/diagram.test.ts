import { expect, test } from 'vitest';
import { drawDiagram } from './diagram.ts';

const drawn = async (text: string) => {
  const d = await drawDiagram(text, { id: 'd' });
  if (!('svg' in d)) throw new Error(d.mistake);
  return d.svg;
};

test('a diagram is drawn with its labels', async () => {
  const svg = await drawn('flowchart LR\n  A[Start] --> B[Done]');
  expect(svg.id).toBe('d');
  expect(svg.textContent).toContain('Start');
});

test('nothing in a drawing runs, leads anywhere or loads anything, whatever its text asks for', async () => {
  const svg = await drawn([
    '%%{init: {"securityLevel": "loose", "theme": "forest", "themeCSS": "* { position: fixed }", "imageLabels": true}}%%',
    'flowchart LR',
    '  A["<img src=https://evil.example/x onerror=alert(1)><script>alert(1)</script>Hi"] --> B --> C',
    '  D@{ img: "/api/agents/request?client_id=x", label: "D", w: 60, h: 60 } --> A',
    '  click A href "https://evil.example/" _blank',
    '  click B href "/logout"',
    '  click C call alert()',
  ].join('\n'));
  expect(svg.querySelector('a, script, image, img, foreignObject, use, iframe')).toBeNull();
  const attributes = [svg, ...svg.querySelectorAll('*')].flatMap((e) => [...e.attributes]);
  expect(attributes.filter((a) => /^on|href$/i.test(a.name))).toEqual([]);
  expect(svg.outerHTML).not.toContain('position');
});

test('the theme is the app\'s, light or dark, not the text\'s', async () => {
  const drawing = async (text: string, dark: boolean) => {
    const d = await drawDiagram(text, { id: 'd', dark });
    return 'svg' in d ? d.svg.outerHTML : d.mistake;
  };
  const plain = 'sequenceDiagram\n  A->>B: Hi';
  const own = `%%{init: {"theme": "forest", "themeVariables": {"mainBkg": "#ff0000"}}}%%\n${plain}`;
  expect(await drawing(own, false)).toBe(await drawing(plain, false));
  expect(await drawing(own, true)).toBe(await drawing(plain, true));
  expect(await drawing(plain, true)).not.toBe(await drawing(plain, false));
});

test('what is wrong with a text, and where', async () => {
  expect(await drawDiagram('flowchart LR\n  A --> B\n  B[[ --> C', { id: 'd' })).toMatchObject({ line: 3, mistake: expect.stringContaining(']]') });
  expect(await drawDiagram('nonsense', { id: 'd' })).toMatchObject({ line: 0 });
});
