// What the app is opened with from outside (pure: sinter helpers and tests): a `mailto:` link (the mail page's
// `?compose=`, the URL `navigator.registerProtocolHandler` and the Android app use), and files: an .ics opens the
// calendar's import, a .vcf a new contact. Files arrive through the File Handling API's `launchQueue`
// (src/islands/launch.ts; the Android app supplies it, native/…/shell_bridge.js), as a `launch-file` event on the
// page's element marked `data-launch-files`.
import type { AddressbookJson } from '../types/calendar.ts';
import { type ContactDraft, entryDraft, newDraft } from './contacts.ts';

/** What a `mailto:` URL (RFC 6068) asks to write; null for anything else. */
export interface MailtoDraft {
  to: string;
  cc: string;
  bcc: string;
  subject: string;
  body: string;
}

const decode = (s: string) => {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
};

export function parseMailto(href: string | null | undefined): MailtoDraft | null {
  if (!href || !/^mailto:/i.test(href)) return null;
  const rest = href.slice('mailto:'.length);
  const q = rest.indexOf('?');
  const path = q < 0 ? rest : rest.slice(0, q);
  const draft: MailtoDraft = { to: '', cc: '', bcc: '', subject: '', body: '' };
  const to = path ? [decode(path)] : [];
  const cc: string[] = [];
  const bcc: string[] = [];
  if (q >= 0) {
    for (const pair of rest.slice(q + 1).split('&')) {
      const eq = pair.indexOf('=');
      if (eq < 0) continue;
      // `+` is a plus in mailto (RFC 6068 6.2), not a space
      const name = decode(pair.slice(0, eq)).toLowerCase();
      const value = decode(pair.slice(eq + 1));
      if (name === 'to') to.push(value);
      else if (name === 'cc') cc.push(value);
      else if (name === 'bcc') bcc.push(value);
      else if (name === 'subject') draft.subject = value;
      else if (name === 'body') draft.body = value.replace(/\r\n/g, '\n');
    }
  }
  const list = (parts: string[]) => parts.flatMap((p) => p.split(',')).map((a) => a.trim()).filter(Boolean).join(', ');
  draft.to = list(to);
  draft.cc = list(cc);
  draft.bcc = list(bcc);
  return draft;
}

/** A file the app was opened with (the `launch-file` event's detail). */
export interface LaunchedFile {
  file: File;
  text: string;
}

function launched(e: Event): LaunchedFile | null {
  const detail = (e as CustomEvent).detail as Partial<LaunchedFile> | null;
  return detail && detail.file instanceof File && typeof detail.text === 'string' ? (detail as LaunchedFile) : null;
}

const isIcs = (f: LaunchedFile) => /\.(ics|ical|ifb|icalendar)$/i.test(f.file.name) || /calendar/i.test(f.file.type) || /^BEGIN:VCALENDAR/i.test(f.text.trimStart());
const isVcf = (f: LaunchedFile) => /\.(vcf|vcard)$/i.test(f.file.name) || /vcard/i.test(f.file.type) || /^BEGIN:VCARD/i.test(f.text.trimStart());

/** The calendar file of a `launch-file` event, for the import; null for another kind. */
export function launchedIcs(e: Event): File | null {
  const f = launched(e);
  return f && isIcs(f) ? f.file : null;
}

/** A vCard's lines, unfolded (RFC 6350 3.2), each as its group, name, parameters and value. */
function vcardLines(text: string) {
  return text.replace(/\r\n/g, '\n').replace(/\n[ \t]/g, '').split('\n').flatMap((line) => {
    const colon = line.indexOf(':');
    if (colon < 0) return [];
    const [name, ...params] = line.slice(0, colon).split(';');
    const group = name.includes('.') ? name.slice(0, name.indexOf('.')).toUpperCase() : '';
    return [{ group, name: name.replace(/^.*\./, '').toUpperCase(), params: params.join(';').toLowerCase(), value: line.slice(colon + 1) }];
  });
}

const unescape = (v: string) => v.replace(/\\n/gi, '\n').replace(/\\([,;\\])/g, '$1');
// a structured value's parts (`;`-separated, `\;` kept)
const parts = (v: string) => v.split(/(?<!\\);/).map(unescape);

function typeLabel(params: string, allowed: string[], fallback: string): string {
  return allowed.find((t) => new RegExp(`type=[^;]*\\b${t}\\b`).test(params)) ?? fallback;
}

// the form's phone types: home, work, mobile (vCard's `cell`), fax, pager, other
function phoneType(params: string): string {
  const t = typeLabel(params, ['cell', 'home', 'work', 'fax', 'pager'], 'other');
  return t === 'cell' ? 'mobile' : t;
}

/** A new contact from the first vCard of a `launch-file` event, in the first address book; null for another kind. */
export function launchedVcard(e: Event, addressbooks: readonly AddressbookJson[]): ContactDraft | null {
  const f = launched(e);
  if (!f || !isVcf(f)) return null;
  const draft = newDraft(addressbooks);
  draft.emails = [];
  draft.phones = [];
  // (the group of each email and number, and the groups' own names: Apple's X-ABLabel)
  const groups = { emails: [] as string[], phones: [] as string[] };
  const names = new Map<string, string>();
  let n = '';
  let inCard = false;
  for (const { group, name, params, value } of vcardLines(f.text)) {
    if (name === 'BEGIN') inCard = true;
    else if (name === 'END') {
      if (inCard) break;
    } else if (!inCard) continue;
    else if (name === 'FN') draft.fn_name = unescape(value);
    else if (name === 'N') n = parts(value).slice(0, 2).reverse().filter(Boolean).join(' ');
    else if (name === 'EMAIL') {
      draft.emails.push(entryDraft({ value: unescape(value), type_label: typeLabel(params, ['home', 'work'], 'other') }));
      groups.emails.push(group);
    } else if (name === 'TEL') {
      draft.phones.push(entryDraft({ value: unescape(value).replace(/^tel:/i, ''), type_label: phoneType(params) }));
      groups.phones.push(group);
    } else if (name === 'X-ABLABEL' && group && !value.startsWith('_$!<')) names.set(group, unescape(value).trim());
    else if (name === 'ORG') draft.org = parts(value).filter(Boolean).join(', ');
    else if ((name === 'X-ABSHOWAS' && /^company$/i.test(value.trim())) || (name === 'KIND' && /^org$/i.test(value.trim()))) draft.company = true;
    else if (name === 'ADR') {
      const [, , street = '', city = '', region = '', postal = '', country = ''] = parts(value);
      draft.addresses.push({ street, city, region, postal, country, type_label: typeLabel(params, ['home', 'work'], 'home') });
    }
  }
  if (!draft.fn_name) draft.fn_name = n;
  for (const list of ['emails', 'phones'] as const) {
    draft[list] = draft[list].map((e, i) => entryDraft({ ...e, name: names.get(groups[list][i]) }));
    if (!draft[list].length) draft[list] = [entryDraft()];
  }
  return draft;
}
