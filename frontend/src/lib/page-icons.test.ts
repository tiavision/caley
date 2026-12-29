import { expect, test } from 'vitest';
import cases from './page-icons.cases.json';
import { pageMark } from './page-icons.ts';

// (the same cases run against the Android app's rule: android/core, PageMarkTest)
test.each(cases)('%s: %s', (title, mark, rest) => {
  const m = pageMark(title);
  expect(m.emoji ?? m.icon ?? m.letter).toBe(mark);
  expect(m.title).toBe(rest ?? title);
});
