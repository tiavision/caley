// Dialogs that close faster than the history goes Back, and two that a reload opened at one entry: the URL must end
// without their parameters, or <dialog-shown> takes them for open and nothing opens them again.
import '../test-dom.ts';
import { afterEach, beforeEach, expect, test } from 'vitest';
import { forgetUrlDialog, installDialogHistory, urlDialog } from './dialog-history.ts';

const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));

/** The Navigation API as far as the module uses it; Back arrives some ms later. */
class FakeNavigation extends EventTarget {
  list: { key: string; id: string; index: number; url: string }[] = [];
  at = -1;
  #n = 0;
  get currentEntry() { return this.list[this.at] ?? null; }
  get canGoBack() { return this.at > 0; }
  entries() { return this.list; }
  push(url: string) {
    this.list = [...this.list.slice(0, this.at + 1), { key: `k${++this.#n}`, id: `i${this.#n}`, index: this.at + 1, url: new URL(url, location.href).href }];
    this.at++;
    this.dispatchEvent(new Event('currententrychange'));
  }
  replace(url: string) {
    this.list[this.at] = { ...this.list[this.at]!, id: `i${++this.#n}`, url: new URL(url, location.href).href };
    this.dispatchEvent(new Event('currententrychange'));
  }
  back() {
    const arrived = tick(5).then(() => { this.at--; this.dispatchEvent(new Event('currententrychange')); });
    return { committed: arrived, finished: arrived };
  }
}

// (jsdom knows no `:modal`: every dialog open here is one)
const matches = Element.prototype.matches;
Element.prototype.matches = function (selector: string) { return selector === ':modal' ? this.hasAttribute('open') : matches.call(this, selector); };

const nav = new FakeNavigation();
Object.defineProperty(globalThis, 'navigation', { value: nav, configurable: true });
const push = history.pushState;
installDialogHistory();

let day: HTMLDialogElement, event: HTMLDialogElement, form: HTMLDialogElement;
const query = () => new URL(nav.currentEntry!.url).search;
const without = (param: string) => () => {
  const u = new URL(nav.currentEntry!.url);
  u.searchParams.delete(param);
  nav.replace(u.href);
};

beforeEach(() => {
  history.pushState = (_s, _t, url) => nav.push(String(url ?? ''));
  document.body.innerHTML = '<dialog id="day"></dialog><dialog id="event"></dialog><dialog id="form"></dialog>';
  [day, event, form] = ['day', 'event', 'form'].map((id) => document.getElementById(id) as HTMLDialogElement) as [HTMLDialogElement, HTMLDialogElement, HTMLDialogElement];
  nav.list = [];
  nav.at = -1;
  nav.push('/calendar/');
  urlDialog(day, 'day', without('day'));
  urlDialog(event, 'event', without('event'));
});
afterEach(() => {
  history.pushState = push;
  forgetUrlDialog(day);
  forgetUrlDialog(event);
});

/** the day's list, then an event from it, as the page opens them */
async function openBoth(): Promise<void> {
  nav.push('/calendar/?day=1');
  day.showModal();
  await tick();
  nav.push('/calendar/?day=1&event=a');
  event.showModal();
  await tick();
}

test('one after the other', async () => {
  await openBoth();
  event.close();
  await tick(20);
  expect(query()).toBe('?day=1');
  day.close();
  await tick(20);
  expect([query(), nav.at]).toEqual(['', 0]);
});

test('both in one task (one Back of a phone may close several)', async () => {
  await openBoth();
  event.close();
  day.close();
  await tick(40);
  expect([query(), nav.at]).toEqual(['', 0]);
});

test('the second while the first goes Back', async () => {
  await openBoth();
  event.close();
  await tick(2);
  day.close();
  await tick(40);
  expect([query(), nav.at]).toEqual(['', 0]);
});

for (const [how, wait] of [['one after the other', 20], ['both at once', 0]] as const) {
  test(`opened by a reload, both at one entry, closed ${how}`, async () => {
    nav.push('/calendar/?day=1');
    nav.push('/calendar/?day=1&event=a');
    day.showModal();
    event.showModal();
    await tick();
    event.close();
    if (wait) await tick(wait);
    day.close();
    await tick(40);
    expect([query(), nav.at]).toEqual(['', 0]);
  });
}

test('opened by a link, nothing to go back to: the parameters go in place', async () => {
  nav.list = [];
  nav.at = -1;
  nav.push('/calendar/?day=1&event=a');
  day.showModal();
  event.showModal();
  await tick();
  event.close();
  day.close();
  await tick(40);
  expect([query(), nav.at]).toEqual(['', 0]);
});

test('a form over the day, both closed at once', async () => {
  nav.push('/calendar/?day=1');
  day.showModal();
  await tick();
  form.showModal();
  await tick();
  expect(nav.at).toBe(2);
  form.close();
  day.close();
  await tick(40);
  expect([query(), nav.at]).toEqual(['', 0]);
});
