// AI agents connected over MCP (backend/src/agents/): what one may reach, on the page where the user approves it
// (connect/index.html) and in the settings. Pure functions (sinter helpers).
import { m } from '@tiaforge-ui/sinter/messages';
import { dateFormat } from './date-format.ts';
import { wikiSpaceName, wikiWritable, type WikiSpace } from './wiki.ts';

/** What an agent may reach (the server's `Access`). */
export interface AgentAccess {
  all_wikis?: boolean;
  wikis?: { space: string; add?: boolean }[];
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

/** A wiki as <agent-access> lists it. */
export interface WikiAccessRow {
  space: string;
  name: string;
  shared: boolean;
  read: boolean;
  add: boolean;
  /** the user may write there, so the agent may be allowed to */
  writable: boolean;
}

/** Nothing: where the choice starts. */
export function noAccess(): AgentAccess {
  return { all_wikis: false, wikis: [] };
}

export function reachesNothing(access: AgentAccess): boolean {
  return !access.all_wikis && !access.wikis?.length;
}

/** The user's wikis with what `access` says about each. */
export function wikiAccess(access: AgentAccess, spaces: readonly WikiSpace[]): WikiAccessRow[] {
  return spaces.map((s) => {
    const chosen = access.wikis?.find((w) => w.space === s.id);
    return {
      space: s.id, name: wikiSpaceName(s), shared: !s.personal,
      read: !!access.all_wikis || !!chosen, add: !!chosen?.add, writable: s.personal || wikiWritable(spaces, s.id),
    };
  });
}

/** Every wiki or only those chosen. The ones it may add to stay so; the others are to be chosen again. */
export function withAllWikis(access: AgentAccess, on: boolean): AgentAccess {
  return { ...access, all_wikis: on, wikis: (access.wikis ?? []).filter((w) => w.add) };
}

export function withWikiRead(access: AgentAccess, space: string, on: boolean): AgentAccess {
  const others = (access.wikis ?? []).filter((w) => w.space !== space);
  return { ...access, wikis: on ? [...others, { space, add: false }] : others };
}

/** Adding to a wiki, which is reading it too. */
export function withWikiAdd(access: AgentAccess, space: string, on: boolean): AgentAccess {
  const others = (access.wikis ?? []).filter((w) => w.space !== space);
  // (no longer adding: it goes on reading)
  return { ...access, wikis: !on && access.all_wikis ? others : [...others, { space, add: on }] };
}

/** What an agent may do, in sentences. */
export function accessLines(access: AgentAccess, spaces: readonly WikiSpace[]): string[] {
  const rows = wikiAccess(access, spaces);
  const names = (chosen: WikiAccessRow[]) => chosen.map((r) => r.name).join(', ');
  const read = rows.filter((r) => r.read);
  const add = rows.filter((r) => r.add);
  const lines: string[] = [];
  if (access.all_wikis) lines.push(m.agents_readsAll());
  else if (read.length) lines.push(m.agents_reads({ names: names(read) }));
  if (add.length) lines.push(m.agents_adds({ names: names(add) }));
  return lines;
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
