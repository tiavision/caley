// Settings page helpers (settings/index.html, src/components/pgp-settings.html): pure, exported to templates through
// src/sinter.helpers.ts.
import { dateFormat } from './date-format.ts';
import { m } from '@tiaforge-ui/sinter/messages';
import type { CalDavAccountJson } from '../types/calendar.ts';
import { loadErrorOr } from './errors.ts';

/** The CalDAV account dialog (POST /api/caldav/account); account_id '' adds one. */
export interface AccountDraft {
  account_id: string;
  display_name: string;
  caldav_base_url: string;
  caldav_username: string;
  caldav_password: string;
  has_password: boolean;
  /** the URL and username the dialog was opened with: the stored password is kept only for those (`caldavPasswordAgain`) */
  stored_url: string;
  stored_username: string;
}

/** The dialog for `account`, or for a new account; the password stays empty (kept when left so). */
export function caldavDraft(account: CalDavAccountJson | null): AccountDraft {
  return {
    account_id: account?.account_id ?? '', display_name: account?.display_name || '', caldav_base_url: account?.caldav_base_url || '',
    caldav_username: account?.caldav_username || '', caldav_password: '', has_password: !!account?.has_password,
    stored_url: account?.caldav_base_url || '', stored_username: account?.caldav_username || '',
  };
}

/** A URL's origin (scheme, host, port), or null when it is no URL. */
function origin(url: string): string | null {
  try {
    return new URL(url.trim()).origin;
  } catch {
    return null;
  }
}

/**
 * Whether the stored password has to be entered again: the server keeps it only while the URL's origin (another path
 * is fine) and the username are the ones it was entered for.
 */
export function caldavPasswordAgain(d: AccountDraft): boolean {
  if (!d.has_password) return false;
  const now = origin(d.caldav_base_url);
  return !now || now !== origin(d.stored_url) || d.caldav_username !== d.stored_username;
}

/** The account dialog's error: the server's refusal to reuse the stored password as the hint's sentence, else its words. */
export function caldavSaveError(error: { status?: number | null; detail?: string | null }): string {
  if (error.detail === 'password_required') return m.settings_passwordAgain();
  return error.status ? (error.detail ?? m.event_error()) : m.event_error();
}

/** POST /api/caldav/account (form encoded). */
export function caldavBody(d: AccountDraft) {
  return { account_id: d.account_id || null, display_name: d.display_name, caldav_base_url: d.caldav_base_url, caldav_username: d.caldav_username, caldav_password: d.caldav_password };
}

/** The account's calendars with `href` switched on or off (the toggle's optimistic change). */
export function withCalendarActive(account: CalDavAccountJson, href: string, active: boolean): Pick<CalDavAccountJson, 'calendars'> {
  return { calendars: account.calendars.map((c) => (c.href === href ? { ...c, is_active: active } : c)) };
}

/** The account with its calendar `href` read-only in Caley or not (the settings' optimistic switch); a calendar the
 * server makes read-only stays so. */
export function withCalendarReadOnly(account: CalDavAccountJson, href: string, readOnly: boolean): Pick<CalDavAccountJson, 'calendars'> {
  return { calendars: account.calendars.map((c) => (c.href === href ? { ...c, read_only: readOnly || c.server_read_only } : c)) };
}

type ActionError = { detail?: string | null; message: string; stale?: boolean };

/** The private key import's error: a hint for Argon2-protected keys, else the server's or the library's message. */
export function keyImportError(error: ActionError): string {
  return loadErrorOr(error, (error.detail ?? '').toLowerCase().includes('argon2') ? m.pgp_importArgon2Error() : `${m.pgp_importError()}: ${error.detail ?? error.message}`);
}

/** The passkey enrollment's error: a hint when the authenticator has no PRF, else the message. */
export function enrollErrorText(error: ActionError): string {
  return loadErrorOr(error, error.detail === 'prf_not_supported' ? m.pgp_enrollNoPrf() : `${m.pgp_enrollError()}: ${error.detail ?? error.message}`);
}

/** The day the vault's recovery key was made. */
export function recoveryDate(made: string, locale: string): string {
  return dateFormat(locale, { dateStyle: 'long' }).format(new Date(made));
}
