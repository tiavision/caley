// AI agents connected over MCP (backend/src/agents/): what one may reach, on the page where the user approves it
// (connect/index.html) and in the settings. Pure functions (sinter helpers).
import { m } from '@tiaforge-ui/sinter/messages';
import type { CalendarJson } from '../types/calendar.ts';
import { dateFormat } from './date-format.ts';
import { wikiSpaceName, wikiWritable, type WikiSpace } from './wiki.ts';

/** A calendar or a task list, and whether the agent may add to it (reading is implied). */
export interface CollectionAccess { account_id: string; href: string; add?: boolean }

/** What an agent may reach (the server's `Access`). */
export interface AgentAccess {
  all_wikis?: boolean;
  wikis?: { space: string; add?: boolean }[];
  all_calendars?: boolean;
  calendars?: CollectionAccess[];
  all_task_lists?: boolean;
  task_lists?: CollectionAccess[];
}

/** What the choice is made in, each by itself; a collection of events and tasks is in two of them. */
export type AgentArea = 'wikis' | 'calendars' | 'task_lists';

/** What the user has, for `accessAreas`. */
export interface AgentReach {
  wikis: readonly WikiSpace[];
  calendars: readonly CalendarJson[];
}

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

const ALL = { wikis: 'all_wikis', calendars: 'all_calendars', task_lists: 'all_task_lists' } as const;
const OWN_WIKI = 'home';

type Chosen = { space: string; add?: boolean } | CollectionAccess;

const rowKey = (c: { space: string } | { account_id: string; href: string }): string =>
  'space' in c ? c.space : JSON.stringify([c.account_id, c.href]);

function fromKey(area: AgentArea, key: string, add: boolean): Chosen {
  if (area === 'wikis') return { space: key, add };
  const [account_id, href] = JSON.parse(key) as [string, string];
  return { account_id, href, add };
}

const chosenIn = (access: AgentAccess, area: AgentArea): readonly Chosen[] => access[area] ?? [];

const readsCalendars = (access: AgentAccess): boolean => !!access.all_calendars || !!access.calendars?.length;

/** Nothing: where the choice starts. */
export function noAccess(): AgentAccess {
  return { all_wikis: false, wikis: [], all_calendars: false, calendars: [], all_task_lists: false, task_lists: [] };
}

export function reachesNothing(access: AgentAccess): boolean {
  return (['wikis', 'calendars', 'task_lists'] as const).every((area) => !access[ALL[area]] && !chosenIn(access, area).length);
}

/** Everything the user has, by area, with what `access` says about it. An area without anything is left out. */
export function accessAreas(access: AgentAccess, { wikis, calendars }: AgentReach): AccessArea[] {
  const row = (area: AgentArea, key: string, name: string, addable: boolean, note: string): AccessRow => {
    const chosen = chosenIn(access, area).find((c) => rowKey(c) === key);
    return { key, name, read: !!access[ALL[area]] || !!chosen, add: addable && !!chosen?.add, addable, note };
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
        // (the server's rule too: what comes in with an invitation must not get it to write where others read)
        const kept = !s.personal && readsCalendars(access);
        return row('wikis', s.id, wikiSpaceName(s), writable && !kept,
          !writable ? m.agents_readOnlyWiki() : kept ? m.agents_ownWikiOnly() : s.personal ? '' : m.agents_shared());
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
  ];
  return areas.filter((a) => a.rows.length);
}

/** `access` with an area's choices, and without adding to shared wikis once it reads calendars. */
function withChosen(access: AgentAccess, area: AgentArea, chosen: readonly Chosen[], all = !!access[ALL[area]]): AgentAccess {
  const next = { ...access, [ALL[area]]: all, [area]: chosen } as AgentAccess;
  if (!readsCalendars(next)) return next;
  const wikis = (next.wikis ?? []).map((w) => (w.space === OWN_WIKI ? w : { ...w, add: false }));
  return { ...next, wikis: next.all_wikis ? wikis.filter((w) => w.add) : wikis };
}

/** All of an area or only those chosen. The ones it may add to stay so; the others are to be chosen again. */
export function withAll(access: AgentAccess, area: AgentArea, on: boolean): AgentAccess {
  return withChosen(access, area, chosenIn(access, area).filter((c) => c.add), on);
}

export function withRead(access: AgentAccess, area: AgentArea, key: string, on: boolean): AgentAccess {
  const others = chosenIn(access, area).filter((c) => rowKey(c) !== key);
  return withChosen(access, area, on ? [...others, fromKey(area, key, false)] : others);
}

/** Adding, which is reading it too. */
export function withAdd(access: AgentAccess, area: AgentArea, key: string, on: boolean): AgentAccess {
  const others = chosenIn(access, area).filter((c) => rowKey(c) !== key);
  // (no longer adding: it goes on reading)
  return withChosen(access, area, !on && access[ALL[area]] ? others : [...others, fromKey(area, key, on)]);
}

/** What an agent may do, a line per area. */
export function accessLines(access: AgentAccess, reach: AgentReach): string[] {
  const names = (rows: AccessRow[]) => rows.map((r) => r.name).join(', ');
  return accessAreas(access, reach).flatMap(({ name, all, rows }) => {
    const read = rows.filter((r) => r.read);
    const add = rows.filter((r) => r.add);
    if (!read.length) return [];
    const what = [all ? m.agents_readsAll() : m.agents_reads({ names: names(read) })];
    if (add.length) what.push(m.agents_adds({ names: names(add) }));
    return [m.agents_line({ area: name, what: what.join('; ') })];
  });
}

export function agentUsed(agent: AgentConnection): string {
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
