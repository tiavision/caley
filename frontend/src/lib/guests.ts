// Whom the user's own events are mailed to (the server's side: backend/src/calendar/inviting.rs). Saving an event tells
// nobody; the form asks whether its guests are to be, and as whom. Pure.
import { m } from '@tiaforge-ui/sinter/messages';
import type { AttendeeFields, EventJson } from '../types/calendar.ts';
import type { Identity } from './mail.ts';
import { type EventDraft, type MovingChip, editEventDraft, shiftedDraft } from './events.ts';

type Mine = Pick<Identity, 'identity_id' | 'name' | 'email' | 'is_default'>;
type Organized = Pick<EventJson, 'organizer' | 'server_tells'> & { attendees: readonly Pick<AttendeeFields, 'email'>[] };

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

/** The identity the event was sent out as; undefined for none of the user's. */
function organizerOf(ev: Pick<Organized, 'organizer'>, identities: readonly Mine[]): Mine | undefined {
  return ev.organizer ? identities.find((i) => same(i.email, ev.organizer)) : undefined;
}

/** The identity the guests are written to as: the event's own, else the one chosen, else the default one. */
export function invitesAs(ev: Pick<Organized, 'organizer'>, identities: readonly Mine[], chosen: string): string {
  const as = organizerOf(ev, identities) ?? identities.find((i) => i.identity_id === chosen)
    ?? identities.find((i) => i.is_default) ?? identities[0];
  return as?.identity_id ?? '';
}

function hasGuests(ev: Organized, identities: readonly Mine[]): boolean {
  const me = organizerOf(ev, identities);
  return ev.attendees.some((a) => a.email.trim() && !(me && same(a.email, me.email)));
}

/** Why Caley cannot mail the guests in the form; '' when it can, or when there are none. */
export function guestsNote(d: Organized, identities: readonly Mine[]): string {
  if (!hasGuests(d, identities)) return '';
  if (d.server_tells) return m.event_guestsServer();
  if (d.organizer && !organizerOf(d, identities)) return m.event_guestsNotYours({ who: d.organizer });
  return identities.length ? '' : m.event_guestsNoIdentity();
}

/** Whether saving asks about the guests: there are some, or there were (they may be told that they no longer are). */
export function asksGuests(d: Organized, identities: readonly Mine[]): boolean {
  if (d.server_tells || !identities.length) return false;
  return d.organizer ? !!organizerOf(d, identities) : hasGuests(d, identities);
}

/** Whether to ask which identity invites: only for an event nobody was invited to yet. */
export function asksIdentity(d: Pick<Organized, 'organizer'>, identities: readonly Mine[]): boolean {
  return !d.organizer && identities.length > 1;
}

/** Whether deleting (or moving) the event asks if its guests are to be told: it was sent out by Caley. */
export function knownToGuests(ev: Organized | null, identities: readonly Mine[]): boolean {
  return !!ev && !ev.server_tells && !!organizerOf(ev, identities) && hasGuests(ev, identities);
}

/** POST /event/invite. */
export function inviteBody(d: EventDraft | null, identities: readonly Mine[], chosen: string, lang: string) {
  const [account_id = '', calendar_href = ''] = d?.cal.split('\0') ?? [];
  return { account_id, calendar_href, uid: d?.uid ?? '', identity_id: d ? invitesAs(d, identities, chosen) : '', lang, tz: d?.tz ?? null };
}

/** The draft of a form whose event is saved: from now on it edits that one, so that saving again makes no second. */
export function savedDraft(d: EventDraft, uid: string): EventDraft {
  const [original_account_id = '', original_calendar_href = ''] = d.cal.split('\0');
  return { ...d, mode: 'edit', uid, original_account_id, original_calendar_href };
}

/** The form for an event dropped on another day, whose guests know of it. */
export function movedDraft(chip: MovingChip, date: string): EventDraft {
  return shiftedDraft(editEventDraft(chip.event, chip.event.is_recurring ? 'this_instance' : 'series'), chip.day, date);
}

type RequestError = { body?: unknown; detail?: string | null };
const codeOf = (error: RequestError) => (error.body as { error?: string } | null | undefined)?.error;

/** Saved, but the guests got no mail. */
export function inviteError(error: RequestError): string {
  const detail = (error.body as { detail?: string } | null | undefined)?.detail;
  switch (codeOf(error)) {
    case 'too_many_guests': return m.event_tooManyGuests();
    case 'server_tells': return m.event_guestsServer();
    default: return detail ? `${m.event_notTold()} (${detail})` : m.event_notTold();
  }
}

export function deleteEventError(error: RequestError): string {
  return codeOf(error) === 'not_told' ? m.event_offNotTold() : (error.detail ?? m.event_error());
}

/** The buttons that delete an event, one date of a series or all of it: `told` whether its guests hear of it (null: they
 *  know nothing of it). */
export function deleteLabel(what: 'event' | 'one' | 'series', told: boolean | null): string {
  const label = what === 'one' ? m.event_deleteInstance() : what === 'series' ? m.event_deleteSeries() : m.event_delete();
  return told === null ? label : told ? m.event_deleteTell({ label }) : m.event_deleteQuietly({ label });
}
