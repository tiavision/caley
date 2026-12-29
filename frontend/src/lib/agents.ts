// AI agents connected over MCP (backend/src/agents/): what one may reach, on the page where the user approves it
// (connect/index.html) and in the settings. Pure functions (sinter helpers).
import { m } from '@tiaforge-ui/sinter/messages';
import type { CalendarJson } from '../types/calendar.ts';
import { dateFormat } from './date-format.ts';
import { wikiSpaceName, wikiWritable, type WikiSpace } from './wiki.ts';

/** A calendar or a task list, and whether the agent may add to it (reading is implied). */
export interface CollectionAccess { account_id: string; href: string; add?: boolean }

/** A wiki, and whether the agent may add pages. `on_purpose`: to a shared one although it reads more than wikis, which
 *  the user chose with the warning before them. */
export interface WikiAccess { space: string; add?: boolean; on_purpose?: boolean }

/** A mail account, and whether the agent may also save drafts there. */
export interface MailAccess { account_id: string; add?: boolean }

/** What an agent may reach (the server's `Access`). */
export interface AgentAccess {
  all_wikis?: boolean;
  wikis?: WikiAccess[];
  all_calendars?: boolean;
  calendars?: CollectionAccess[];
  all_task_lists?: boolean;
  task_lists?: CollectionAccess[];
  all_mail?: boolean;
  mail?: MailAccess[];
  /** only the mail of the last so many days; none: all */
  mail_days?: number | null;
  /** only mail from people in the user's contacts */
  mail_contacts_only?: boolean;
  contacts?: boolean;
}

/** What the choice is made in, each by itself; a collection of events and tasks is in two of them. */
export type AgentArea = 'wikis' | 'calendars' | 'task_lists' | 'mail';

/** What the user has, for `accessAreas`. */
export interface AgentReach {
  wikis: readonly WikiSpace[];
  calendars: readonly CalendarJson[];
  mail: readonly { account_id: string; display_name: string }[];
}

/** What an agent did (GET /api/agent/log). */
export interface AgentDid { id: number; at: number; tool: string; url: string | null; times: number }

/** An agent the user has connected (GET /api/agents). */
export interface AgentConnection {
  id: string;
  name: string;
  client_host: string;
  returns_to: string;
  access: AgentAccess;
  created_at: number;
  last_used_at: number | null;
}

/** One wiki, calendar or task list as <agent-access> shows it. */
export interface AccessRow {
  /** names it within its area (`rowKey`) */
  key: string;
  name: string;
  read: boolean;
  add: boolean;
  /** the agent may be allowed to add to it */
  addable: boolean;
  /** why not, or what adding means */
  note: string;
  /** it adds where others see it and reads more than wikis: what that risks */
  warning: string;
}

/** An area with everything the user has there and what `access` says about each. */
export interface AccessArea {
  area: AgentArea;
  name: string;
  all: boolean;
  allLabel: string;
  addLabel: string;
  rows: AccessRow[];
}

const ALL = { wikis: 'all_wikis', calendars: 'all_calendars', task_lists: 'all_task_lists', mail: 'all_mail' } as const;
const AREAS = ['wikis', 'calendars', 'task_lists', 'mail'] as const;
const OWN_WIKI = 'home';
/** How far back an agent reads mail unless the user says otherwise. */
const MAIL_DAYS = 30;

type Chosen = WikiAccess | CollectionAccess | MailAccess;

const rowKey = (c: { space: string } | { account_id: string; href?: string }): string =>
  'space' in c ? c.space : c.href === undefined ? c.account_id : JSON.stringify([c.account_id, c.href]);

function fromKey(area: AgentArea, key: string, add: boolean): Chosen {
  if (area === 'wikis') return { space: key, add };
  if (area === 'mail') return { account_id: key, add };
  const [account_id, href] = JSON.parse(key) as [string, string];
  return { account_id, href, add };
}

const chosenIn = (access: AgentAccess, area: AgentArea): readonly Chosen[] => access[area] ?? [];

const readsArea = (access: AgentAccess, area: AgentArea): boolean => !!access[ALL[area]] || !!chosenIn(access, area).length;

/** Whether it reads more than wikis. */
const readsMore = (access: AgentAccess): boolean => !!access.contacts || AREAS.some((area) => area !== 'wikis' && readsArea(access, area));

/** Nothing: where the choice starts. */
export function noAccess(): AgentAccess {
  return { all_wikis: false, wikis: [], all_calendars: false, calendars: [], all_task_lists: false, task_lists: [],
    all_mail: false, mail: [], mail_days: MAIL_DAYS, mail_contacts_only: false, contacts: false };
}

export function reachesNothing(access: AgentAccess): boolean {
  return !access.contacts && !AREAS.some((area) => readsArea(access, area));
}

/** Everything the user has, by area, with what `access` says about it. An area without anything is left out. */
export function accessAreas(access: AgentAccess, { wikis, calendars, mail }: AgentReach): AccessArea[] {
  const row = (area: AgentArea, key: string, name: string, addable: boolean, note: string, warning = ''): AccessRow => {
    const chosen = chosenIn(access, area).find((c) => rowKey(c) === key);
    return { key, name, read: !!access[ALL[area]] || !!chosen, add: addable && !!chosen?.add, addable, note, warning };
  };
  const shown = calendars.filter((c) => c.is_active);
  const collections = (area: AgentArea, those: readonly CalendarJson[]) => those.map((c) =>
    row(area, rowKey(c), c.name, !c.read_only && !c.shared,
      c.read_only ? m.agents_readOnly() : c.shared ? m.agents_sharedReadOnly() : ''));
  const areas: AccessArea[] = [
    {
      area: 'wikis', name: m.agents_wikis(), all: !!access.all_wikis, allLabel: m.agents_allWikis(), addLabel: m.agents_mayAdd(),
      rows: wikis.map((s) => {
        const writable = s.personal || wikiWritable(wikis, s.id);
        const adds = !!access.wikis?.some((w) => w.space === s.id && w.add);
        // (the server's rule too: tricked by what somebody wrote, it could put what it reads where others see it)
        const risky = !s.personal && readsMore(access);
        const note = !writable ? m.agents_readOnlyWiki() : adds && !s.personal && !risky ? m.agents_shared() : !adds && risky ? m.agents_offUnlessChosen() : '';
        return row('wikis', s.id, wikiSpaceName(s), writable, note, risky && writable && adds ? m.agents_sharedWarning() : '');
      }),
    },
    {
      area: 'calendars', name: m.agents_calendars(), all: !!access.all_calendars, allLabel: m.agents_allCalendars(),
      addLabel: m.agents_mayAddEvents(), rows: collections('calendars', shown.filter((c) => c.has_events)),
    },
    {
      area: 'task_lists', name: m.agents_taskLists(), all: !!access.all_task_lists, allLabel: m.agents_allTaskLists(),
      addLabel: m.agents_mayAddTasks(), rows: collections('task_lists', shown.filter((c) => c.has_tasks)),
    },
    {
      area: 'mail', name: m.agents_mail(), all: !!access.all_mail, allLabel: m.agents_allMail(), addLabel: m.agents_mayDraft(),
      rows: mail.map((a) => row('mail', a.account_id, a.display_name, true, '')),
    },
  ];
  return areas.filter((a) => a.rows.length);
}

/** `access` without adding to shared wikis, once it reads more than wikis, but where that was chosen on purpose. */
function kept(access: AgentAccess): AgentAccess {
  if (!readsMore(access)) return access;
  const wikis = (access.wikis ?? []).map((w) => (w.space === OWN_WIKI || w.on_purpose ? w : { ...w, add: false }));
  return { ...access, wikis: access.all_wikis ? wikis.filter((w) => w.add) : wikis };
}

/** `access` with an area's choices. */
function withChosen(access: AgentAccess, area: AgentArea, chosen: readonly Chosen[], all = !!access[ALL[area]]): AgentAccess {
  return kept({ ...access, [ALL[area]]: all, [area]: chosen } as AgentAccess);
}

export function withContacts(access: AgentAccess, on: boolean): AgentAccess {
  return kept({ ...access, contacts: on });
}

/** All of an area or only those chosen. The ones it may add to stay so; the others are to be chosen again. */
export function withAll(access: AgentAccess, area: AgentArea, on: boolean): AgentAccess {
  return withChosen(access, area, chosenIn(access, area).filter((c) => c.add), on);
}

export function withRead(access: AgentAccess, area: AgentArea, key: string, on: boolean): AgentAccess {
  const others = chosenIn(access, area).filter((c) => rowKey(c) !== key);
  return withChosen(access, area, on ? [...others, fromKey(area, key, false)] : others);
}

/** Adding, which is reading it too. To a shared wiki of one that reads more than wikis, this is the choice on purpose. */
export function withAdd(access: AgentAccess, area: AgentArea, key: string, on: boolean): AgentAccess {
  const others = chosenIn(access, area).filter((c) => rowKey(c) !== key);
  // (no longer adding: it goes on reading)
  if (!on && access[ALL[area]]) return withChosen(access, area, others);
  const chosen = fromKey(area, key, on);
  const onPurpose = on && area === 'wikis' && key !== OWN_WIKI && readsMore(access);
  return withChosen(access, area, [...others, onPurpose ? { ...chosen, on_purpose: true } : chosen]);
}

/** What an agent may do in one wiki. */
export type AgentWikiLevel = 'none' | 'read' | 'add';

export function agentWikiLevel(access: AgentAccess, wiki: string): AgentWikiLevel {
  const chosen = access.wikis?.find((w) => w.space === wiki);
  if (chosen?.add && (wiki === OWN_WIKI || chosen.on_purpose || !readsMore(access))) return 'add';
  return chosen || access.all_wikis ? 'read' : 'none';
}

export function withWikiLevel(access: AgentAccess, wiki: string, level: AgentWikiLevel): AgentAccess {
  return level === 'none' ? withRead(access, 'wikis', wiki, false) : withAdd(access, 'wikis', wiki, level === 'add');
}

/** The levels to choose from: one that reads all wikis reads this one too, and only who may write lets it add. */
export function agentWikiLevels(access: AgentAccess, writable: boolean): { value: AgentWikiLevel; label: string }[] {
  return [
    ...(access.all_wikis ? [] : [{ value: 'none' as const, label: m.agents_levelNone() }]),
    { value: 'read', label: m.agents_levelRead() },
    ...(writable ? [{ value: 'add' as const, label: m.agents_levelAdd() }] : []),
  ];
}

/** What to know before an agent adds to this wiki; nothing for the user's own. */
export function agentWikiWarning(access: AgentAccess, wiki: string, level: AgentWikiLevel): string {
  if (level !== 'add' || wiki === OWN_WIKI) return '';
  return readsMore(access) ? m.agents_sharedWarning() : m.agents_shared();
}

/** Why what an agent may do in a wiki could not be saved. */
export function agentWikiError(error: { body?: unknown }): string {
  return (error.body as { error?: string } | null)?.error === 'nothing' ? m.agents_lastAccess() : m.agents_actionError();
}

/** Whether it reads everything the user has, now and later. */
export function readsEverything(access: AgentAccess): boolean {
  return AREAS.every((area) => access[ALL[area]]) && !!access.contacts && !access.mail_days && !access.mail_contacts_only;
}

/** Reading everything, or nothing again; what it may add to stays as it was, where that still may be. */
export function withEverything(access: AgentAccess, on: boolean): AgentAccess {
  const next = AREAS.reduce((a, area) => withAll(a, area, on), access);
  return { ...next, contacts: on, mail_days: on ? null : MAIL_DAYS, mail_contacts_only: false };
}

export const readsMail = (access: AgentAccess): boolean => readsArea(access, 'mail');

/** The choices of how far back it reads mail, with the one in force. */
export function mailPeriods(days: number | null | undefined): { days: string; name: string; chosen: boolean }[] {
  const offered = [7, 30, 90, 365];
  if (days && !offered.includes(days)) offered.push(days);
  return [
    ...offered.sort((a, b) => a - b).map((d) => ({ days: `${d}`, name: m.agents_lastDays({ days: d }), chosen: d === days })),
    { days: '', name: m.agents_allTime(), chosen: !days },
  ];
}

/** What an agent may do, a line per area. */
export function accessLines(access: AgentAccess, reach: AgentReach): string[] {
  const names = (rows: AccessRow[]) => rows.map((r) => r.name).join(', ');
  const lines = accessAreas(access, reach).flatMap(({ area, name, all, rows }) => {
    const read = rows.filter((r) => r.read);
    const add = rows.filter((r) => r.add);
    if (!read.length) return [];
    const what = [all ? m.agents_readsAll() : m.agents_reads({ names: names(read) })];
    if (area === 'mail' && access.mail_days) what.push(m.agents_onlyDays({ days: access.mail_days }));
    if (area === 'mail' && access.mail_contacts_only) what.push(m.agents_onlyContacts());
    if (add.length) what.push(area === 'mail' ? m.agents_drafts({ names: names(add) }) : m.agents_adds({ names: names(add) }));
    return [m.agents_line({ area: name, what: what.join('; ') })];
  });
  return access.contacts ? [...lines, m.agents_line({ area: m.agents_contacts(), what: m.agents_readsAll() })] : lines;
}

/** An entry of what an agent did, in words. */
export function agentDid(did: AgentDid): string {
  const what = ({
    wiki_pages: m.agents_didWikiPages, wiki_search: m.agents_didWikiSearch, wiki_read: m.agents_didWikiRead,
    wiki_add_page: m.agents_didWikiAdd, calendars_and_lists: m.agents_didCollections, calendar_events: m.agents_didEvents,
    calendar_add_event: m.agents_didAddEvent, tasks_list: m.agents_didTasks, tasks_add: m.agents_didAddTask,
    mail_accounts: m.agents_didMailAccounts, mail_search: m.agents_didMailSearch, mail_read: m.agents_didMailRead,
    mail_draft: m.agents_didDraft, contacts_search: m.agents_didContacts,
  } as Record<string, (() => string) | undefined>)[did.tool]?.() ?? did.tool;
  return did.times > 1 ? m.agents_times({ what, times: did.times }) : what;
}

export function agentDidAt(did: AgentDid): string {
  return dateFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' }).format(did.at * 1000);
}

export function agentUsed(agent: Pick<AgentConnection, 'last_used_at'>): string {
  if (agent.last_used_at === null) return m.agents_neverUsed();
  const when = dateFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' }).format(agent.last_used_at * 1000);
  return m.agents_used({ when });
}

/** The address an agent is given: this server's MCP endpoint. */
export function agentAddress(): string {
  return `${location.origin}/mcp`;
}

/** Why an agent cannot be connected, by the server's code; `client` is the address it gave as its own. */
export function agentAskError(error: { body?: unknown }, client: string | null): string {
  switch ((error.body as { error?: string } | null)?.error) {
    case 'client_unreachable': return m.connect_errorUnreachable({ host: URL.parse(client ?? '')?.host ?? '' });
    case 'client': return m.connect_errorClient();
    case 'redirect': return m.connect_errorRedirect();
    case 'resource': return m.connect_errorResource();
    default: return m.connect_errorRequest();
  }
}
