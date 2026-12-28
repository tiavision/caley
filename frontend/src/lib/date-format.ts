// Date formatters, built once. `toLocaleDateString(locale, options)` and `new Intl.DateTimeFormat(…)` construct a
// formatter on every call, which costs more than the formatting itself: a list row or a day cell that formats a
// date did so on every render. Pure and light: the helpers (and through them the pages' early scripts) import this.

import { getLocale } from '@tiaforge-ui/sinter/messages';

const formatters = new Map<string, Intl.DateTimeFormat>();

/** The browser's preferred languages, most wanted first. */
function browserLanguages(): readonly string[] {
  if (typeof navigator === 'undefined') return [];
  return navigator.languages?.length ? navigator.languages : navigator.language ? [navigator.language] : [];
}

const regional = new Map<string, string>();

/**
 * The locale dates are formatted in: the page's language (`$locale`: its month and day names), in the reader's region
 * (its order of day and month, its 24-hour clock). A bare language (`de`, `en`) takes the region of the browser's own
 * tag for that language (`en-GB`), else of the browser's first tag with one (`en` for a browser in `de-DE` is `en-DE`:
 * English words, 05.12.2026-style dates and a 24-hour clock); `en` alone would be the United States' formats for
 * everyone. A tag with a region is kept as given. `undefined` is the page's language.
 */
export function formatLocale(locale?: string): string {
  const lang = (locale ?? pageLanguage()).trim() || 'en';
  if (lang.includes('-')) return lang;
  let found = regional.get(lang);
  if (found === undefined) {
    const browser = browserLanguages();
    const same = browser.find((tag) => tag.toLowerCase().split('-')[0] === lang.toLowerCase() && tag.includes('-'));
    let region: string | undefined;
    for (const tag of browser) {
      try { region = new Intl.Locale(tag).maximize().region; } catch { region = undefined; }
      if (region) break;
    }
    found = same ?? lang;
    if (!same && region) {
      try { found = Intl.DateTimeFormat.supportedLocalesOf(`${lang}-${region}`)[0] ?? lang; } catch { found = lang; }
    }
    regional.set(lang, found);
  }
  return found;
}

/** The page's language (`$locale`). */
export function pageLanguage(): string {
  try { return getLocale(); } catch { return ''; }
}

/**
 * The formatter for `locale` and `options`, kept for the page's life. `locale` is the page's language (`$locale`), or
 * undefined for it; either way the reader's region is added (`formatLocale`). A formatter without a `timeZone` option
 * keeps the zone the browser had when it was made (see `browserTimeZone`).
 */
export function dateFormat(locale: string | undefined, options: Intl.DateTimeFormatOptions = {}): Intl.DateTimeFormat {
  const tag = formatLocale(locale);
  const key = `${tag}\0${JSON.stringify(options)}`;
  let format = formatters.get(key);
  if (!format) formatters.set(key, format = new Intl.DateTimeFormat(tag, options));
  return format;
}

let zone: string | undefined;

/**
 * The browser's IANA time zone ('' when it cannot say), read once: asking builds a formatter each time. It stays
 * what it was when the page first asked: a device that changes zone while a page is open shows the new zone after
 * the next page load (a navigation inside the app keeps the document, and the zone with it).
 */
export function browserTimeZone(): string {
  if (zone === undefined) {
    try { zone = Intl.DateTimeFormat().resolvedOptions().timeZone || ''; } catch { zone = ''; }
  }
  return zone;
}

/** The viewer's time zone for the `tz` parameter of /api/events, /api/calendar and /api/tasks ('' when unknown). */
export function userTz(): string {
  return browserTimeZone();
}
