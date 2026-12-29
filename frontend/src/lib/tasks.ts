// Pure helpers for the Tasks page (tasks/index.html) and its components (task-row, task-form, task-list-dialog):
// the lists, the URL's list and view, rows and groups, the due chip, the form's draft and the body it posts.
// Exported to templates through src/sinter.helpers.ts.
import { m } from '@tiaforge-ui/sinter/messages';
import type { BoardText } from '@tiavision/sinter-alloy';
import type { CalendarJson, CalDavAccountJson } from '../types/calendar.ts';
import { dateFormat } from './date-format.ts';
import { localDateIso } from './format.ts';
import { pagePath } from './locale-path.ts';

// ── Types (GET /api/tasks's Task, POST /api/task's TaskBody: frontend/openapi.json) ───────────────────────────

export type TaskStatus = 'needs-action' | 'in-process' | 'completed' | 'cancelled';
export type Repeats = 'daily' | 'weekly' | 'monthly' | 'yearly' | 'other';

/** A DUE or DTSTART: a date, or a date and time (`tz` the viewer's zone, null for floating times and dates). */
export interface TaskTime {
  date: string;
  time: string | null;
  tz: string | null;
}

export interface Task {
  key: string;
  uid: string;
  account_id: string;
  calendar_href: string;
  href: string;
  summary: string;
  description: string;
  location: string;
  status: TaskStatus;
  priority: number;
  percent: number;
  due: TaskTime | null;
  dtstart: TaskTime | null;
  completed: string | null;
  parent_uid: string | null;
  sort_order: number | null;
  categories: string[];
  rrule: string | null;
  repeats: Repeats | null;
  has_alarm: boolean;
  hide_subtasks: boolean;
  color: string;
  list_name: string;
  /** its list is read-only (CalendarJson.read_only): shown, not changed */
  read_only: boolean;
  days_late: number;
  /** the URL property (a task made from a mail: `{origin}/mail/?mid=<Message-ID>`) */
  url: string | null;
  /** the Message-ID of the mail `url` links to, else null */
  mail_mid: string | null;
}

/** POST /api/task: fields left out stay as they are, null removes one. */
export interface TaskBody {
  account_id: string;
  calendar_href?: string | null;
  href?: string | null;
  summary?: string | null;
  description?: string | null;
  location?: string | null;
  priority?: number | null;
  percent?: number | null;
  due?: TaskTime | null;
  dtstart?: TaskTime | null;
  parent_uid?: string | null;
  categories?: string[] | null;
  rrule?: string | null;
  hide_subtasks?: boolean | null;
  url?: string | null;
}

export type SmartList = 'today' | 'scheduled' | 'important' | 'mail' | 'completed';
export type TaskView = 'list' | 'board';
const SMART: readonly SmartList[] = ['today', 'scheduled', 'important', 'mail', 'completed'];

// ── Lists and the URL (?list=<smart name or account_id|href>&view=list|board) ─────────────────────────────────

/** A task list's key: `account_id|href`, as `GET /api/tasks?list=` takes it. */
export function listKey(c: Pick<CalendarJson, 'account_id' | 'href'>): string {
  return `${c.account_id}|${c.href}`;
}

/** The task lists shown: collections that take tasks and are switched on (Settings → Calendars). */
export function taskLists(calendars: readonly CalendarJson[]): CalendarJson[] {
  return calendars.filter((c) => c.has_tasks && c.is_active);
}

/** The lists a task may be made in or moved to: the task lists that are not read-only (the form's, quick add's and
 * New task's choices). */
export function writableLists(calendars: readonly CalendarJson[]): CalendarJson[] {
  return taskLists(calendars).filter((c) => !c.read_only);
}

/** The URL's list: a smart list's name or a list's key; none is the list shown last (`last`), else Today. */
export function shownList(param: string | null | undefined, last?: string | null): string {
  return param || last || 'today';
}


/** The smart list the URL names, or null for a task list. */
export function smartOf(param: string | null | undefined): SmartList | null {
  const p = shownList(param);
  return (SMART as readonly string[]).includes(p) ? (p as SmartList) : null;
}

/** The task list the URL names (its key), or null for a smart list. */
export function realListOf(param: string | null | undefined): string | null {
  return smartOf(param) ? null : shownList(param);
}

/** The list a key names, among the lists shown. */
export function listByKey(lists: readonly CalendarJson[], key: string | null | undefined): CalendarJson | undefined {
  return key ? lists.find((c) => listKey(c) === key) : undefined;
}

/** The view shown: the URL's, else the one last used for this list, else the list. */
export function taskView(param: string | null | undefined, views: Readonly<Record<string, string>>, list: string): TaskView {
  const v = param || views[list];
  return v === 'board' ? 'board' : 'list';
}

/** The remembered views with `list`'s set to `view`. */
export function withView(views: Readonly<Record<string, string>>, list: string, view: TaskView): Record<string, string> {
  return { ...views, [list]: view };
}

/** The page's URL for a list (and a view; none: the one remembered), in this page's language. */
export function tasksHref(list: string, view?: TaskView): string {
  const q = new URLSearchParams({ list });
  if (view) q.set('view', view);
  return pagePath(`/tasks/?${q}`);
}

/** Whether `GET /api/tasks` should include the done tasks: a task list's board (its Done column) or "Show completed". */
export function withCompleted(param: string | null | undefined, view: TaskView, showDone: boolean): boolean | null {
  return smartOf(param) ? null : view === 'board' || showDone ? true : null;
}

/** The heading: a smart list's name or the list's. */
export function listTitle(param: string | null | undefined, lists: readonly CalendarJson[]): string {
  switch (smartOf(param)) {
    case 'today': return m.tasks_today();
    case 'scheduled': return m.tasks_scheduled();
    case 'important': return m.tasks_important();
    case 'mail': return m.tasks_fromMail();
    case 'completed': return m.tasks_completed();
    default: return listByKey(lists, realListOf(param))?.name ?? m.tasks_title();
  }
}

/** Open tasks per list key and per smart list (today, scheduled, important, mail), from every open task. */
export function listCounts(open: readonly Task[], today: string): Record<string, number> {
  const out: Record<string, number> = { today: 0, scheduled: 0, important: 0, mail: 0 };
  for (const t of open) {
    if (!isOpen(t)) continue;
    const key = `${t.account_id}|${t.calendar_href}`;
    out[key] = (out[key] ?? 0) + 1;
    const d = dateOf(t);
    if (d && d <= today) out.today!++;
    if (d) out.scheduled!++;
    if (isHigh(t.priority)) out.important!++;
    if (t.mail_mid) out.mail!++;
  }
  return out;
}

// ── Tasks ───────────────────────────────────────────────────────────────────────────────────────────────────

export function isOpen(t: Pick<Task, 'status'>): boolean {
  return t.status === 'needs-action' || t.status === 'in-process';
}

export function isDone(t: Pick<Task, 'status'>): boolean {
  return t.status === 'completed';
}

/** The task's date (DUE, else DTSTART), YYYY-MM-DD. */
export function dateOf(t: Pick<Task, 'due' | 'dtstart'>): string | null {
  return (t.due ?? t.dtstart)?.date ?? null;
}

const isHigh = (p: number) => p >= 1 && p <= 4;

/** `!!!` high (1–4), `!!` medium (5), `!` low (6–9), '' none. */
export function priorityMark(p: number): string {
  return isHigh(p) ? '!!!' : p === 5 ? '!!' : p >= 6 && p <= 9 ? '!' : '';
}

/** The mark's level (task-row's colours): high, medium, low, or null. */
export function priorityLevel(p: number): 'high' | 'medium' | 'low' | null {
  return isHigh(p) ? 'high' : p === 5 ? 'medium' : p >= 6 && p <= 9 ? 'low' : null;
}

/** A progress ring on the checkbox: PERCENT-COMPLETE between 1 and 99 of an open task. */
export function hasRing(t: Pick<Task, 'percent' | 'status'>): boolean {
  return isOpen(t) && t.percent > 0 && t.percent < 100;
}

/** Tasks sorted by their manual order (X-APPLE-SORT-ORDER; none last, else as the server sent them). */
export function byOrder<T extends Pick<Task, 'sort_order'>>(tasks: readonly T[]): T[] {
  return tasks
    .map((t, i) => [t, i] as const)
    .sort(([a, i], [b, j]) => (a.sort_order ?? Infinity) - (b.sort_order ?? Infinity) || i - j)
    .map(([t]) => t);
}

/** Tasks whose parent is not among `tasks` (top-level rows). */
function roots(tasks: readonly Task[]): Task[] {
  const uids = new Set(tasks.map((t) => t.uid));
  return tasks.filter((t) => !t.parent_uid || !uids.has(t.parent_uid) || t.parent_uid === t.uid);
}

/** A task list's open top-level tasks in their manual order (what <alloy-sortable> reorders). */
export function openRoots(tasks: readonly Task[]): Task[] {
  return byOrder(roots(tasks).filter(isOpen));
}

/** A task list's done top-level tasks ("Show completed"), as the server sent them (latest first). */
export function doneRoots(tasks: readonly Task[]): Task[] {
  return roots(tasks).filter((t) => !isOpen(t));
}

/** The direct subtasks of `t` among `tasks`, open ones first, each part in manual order. */
export function subtasksOf(tasks: readonly Task[], t: Pick<Task, 'uid'>): Task[] {
  const kids = tasks.filter((x) => x.parent_uid === t.uid && x.uid !== t.uid);
  return [...byOrder(kids.filter(isOpen)), ...kids.filter((x) => !isOpen(x))];
}

/** `root` and the subtasks shown under it (depth first; collapsed parents hide theirs), for the rows of a list. */
export function treeOf(tasks: readonly Task[], root: Task): Task[] {
  const out: Task[] = [];
  const seen = new Set<string>();
  const walk = (t: Task, depth: number) => {
    if (seen.has(t.key) || depth > 6) return;
    seen.add(t.key);
    out.push(t);
    if (!t.hide_subtasks) for (const k of subtasksOf(tasks, t)) walk(k, depth + 1);
  };
  walk(root, 0);
  return out;
}

/** How deep `t` sits under its parents among `tasks` (0: top level), at most 6. */
export function depthOf(tasks: readonly Task[], t: Task): number {
  let depth = 0;
  let cur: Task | undefined = t;
  while (cur?.parent_uid && depth < 6) {
    const uid: string = cur.parent_uid;
    cur = tasks.find((x) => x.uid === uid && x !== cur);
    if (!cur) break;
    depth++;
  }
  return depth;
}

/** "2 of 3": the direct subtasks of `t` among `tasks` that are done, of all; '' without any. */
export function subtaskText(tasks: readonly Task[], t: Pick<Task, 'uid'>): string {
  const kids = subtasksOf(tasks, t);
  if (!kids.length) return '';
  return m.tasks_subtasksDone({ done: kids.filter(isDone).length, total: kids.length });
}

/** Whether `t` has subtasks among `tasks` (a collapse toggle). */
export function hasSubtasks(tasks: readonly Task[], t: Pick<Task, 'uid'>): boolean {
  return tasks.some((x) => x.parent_uid === t.uid && x.uid !== t.uid);
}

// ── Smart lists: groups by date ─────────────────────────────────────────────────────────────────────────────

export type GroupId = 'overdue' | 'today' | 'upcoming' | 'nodate' | 'all';

function groupOf(t: Task, today: string): GroupId {
  const d = dateOf(t);
  if (!d) return 'nodate';
  if (t.days_late > 0 || d < today) return 'overdue';
  return d === today ? 'today' : 'upcoming';
}

/** The groups of a smart list that have tasks, in order (Completed: one group without a heading). */
export function taskGroups(tasks: readonly Task[], smart: SmartList | null, today: string): Array<{ id: GroupId; title: string }> {
  if (smart === 'completed') return tasks.length ? [{ id: 'all', title: '' }] : [];
  const titles: Record<Exclude<GroupId, 'all'>, () => string> = {
    overdue: () => m.tasks_groupOverdue(),
    today: () => m.tasks_groupToday(),
    upcoming: () => m.tasks_groupUpcoming(),
    nodate: () => m.tasks_groupNoDate(),
  };
  const top = roots(tasks);
  return (['overdue', 'today', 'upcoming', 'nodate'] as const)
    .filter((g) => top.some((t) => groupOf(t, today) === g))
    .map((id) => ({ id, title: titles[id]() }));
}

/** The top-level tasks of a group, in the server's order (by date). */
export function groupRoots(tasks: readonly Task[], group: GroupId, today: string): Task[] {
  const top = roots(tasks);
  return group === 'all' ? top : top.filter((t) => groupOf(t, today) === group);
}

// ── Labels ──────────────────────────────────────────────────────────────────────────────────────────────────

function parseIso(iso: string): Date {
  const [y, mo, d] = iso.split('-').map(Number);
  return new Date(y!, (mo ?? 1) - 1, d ?? 1);
}

function shift(iso: string, days: number): string {
  const d = parseIso(iso);
  d.setDate(d.getDate() + days);
  return localDateIso(d);
}

/** A day as the rows say it: Today, Yesterday, Tomorrow, else "Sat 5 Dec" (with the year when not this one). */
export function dayText(iso: string, today: string, locale: string): string {
  if (iso === today) return m.tasks_today();
  if (iso === shift(today, -1)) return m.tasks_yesterday();
  if (iso === shift(today, 1)) return m.tasks_tomorrow();
  const options: Intl.DateTimeFormatOptions = { weekday: 'short', day: 'numeric', month: 'short' };
  if (iso.slice(0, 4) !== today.slice(0, 4)) options.year = 'numeric';
  return dateFormat(locale, options).format(parseIso(iso));
}

function timeText(time: string, locale: string): string {
  const [h, mi] = time.split(':').map(Number);
  return dateFormat(locale, { hour: 'numeric', minute: '2-digit' }).format(new Date(2000, 0, 1, h ?? 0, mi ?? 0));
}

/** The due chip: "Today 17:00", "Yesterday", "Sat 5 Dec"; a task with only a start "Starts …"; '' without dates. */
export function dueText(t: Pick<Task, 'due' | 'dtstart'>, today: string, locale: string): string {
  const v = t.due ?? t.dtstart;
  if (!v) return '';
  const text = dayText(v.date, today, locale) + (v.time ? ` ${timeText(v.time, locale)}` : '');
  return t.due ? text : m.tasks_starts({ date: text });
}

/** What the form says of the reminder under the due date: the server's rule (backend/src/task_reminders.rs); '' for none. */
export function reminderHint(d: Pick<TaskDraft, 'dueDate' | 'dueTime' | 'hasAlarm' | 'readOnly'>, locale: string): string {
  if (!d.dueDate || d.readOnly || d.hasAlarm) return '';
  return m.tasks_reminderHint({ time: timeText(d.dueTime || '9:00', locale) });
}

/** The due chip's text in a list (`dueText`); in Today a task of today shows only its time (the group says the day). */
export function dueLabel(t: Pick<Task, 'due' | 'dtstart'>, today: string, locale: string, inToday = false): string {
  const v = t.due ?? t.dtstart;
  if (inToday && v?.date === today) {
    const time = v.time ? timeText(v.time, locale) : '';
    return t.due ? time : time && m.tasks_starts({ date: time });
  }
  return dueText(t, today, locale);
}

/** A list's name in the phones' list picker, with its open count. */
export function pickerName(name: string, count: number | undefined): string {
  return count ? `${name} (${count})` : name;
}

/** The chip's tone: late (an open task past its date), today, or none. */
export function dueState(t: Task, today: string): 'late' | 'today' | null {
  if (!isOpen(t)) return null;
  const d = dateOf(t);
  if (!d) return null;
  if (t.days_late > 0 || d < today) return 'late';
  return d === today ? 'today' : null;
}

/** "Repeats weekly"; '' for a task that does not repeat. */
export function repeatsText(t: Pick<Task, 'repeats'>): string {
  switch (t.repeats) {
    case 'daily': return m.tasks_repeatsDaily();
    case 'weekly': return m.tasks_repeatsWeekly();
    case 'monthly': return m.tasks_repeatsMonthly();
    case 'yearly': return m.tasks_repeatsYearly();
    case 'other': return m.tasks_repeatsOther();
    default: return '';
  }
}

/** A done task's line: "Completed today 09:12", "Completed 30 Nov". */
export function completedText(t: Pick<Task, 'completed' | 'status'>, today: string, locale: string): string {
  if (t.status === 'cancelled') return m.tasks_statusCancelled();
  if (!t.completed) return '';
  const at = new Date(t.completed);
  if (Number.isNaN(at.getTime())) return '';
  const day = localDateIso(at);
  const time = dateFormat(locale, { hour: 'numeric', minute: '2-digit' }).format(at);
  return m.tasks_completedAt({ when: day === today ? `${m.tasks_today().toLowerCase()} ${time}` : dayText(day, today, locale) });
}

/** The board's columns: a column's key is the status its cards get. */
export function boardColumns(): Array<{ id: TaskStatus; name: string }> {
  return [
    { id: 'needs-action', name: m.tasks_statusTodo() },
    { id: 'in-process', name: m.tasks_statusDoing() },
    { id: 'completed', name: m.tasks_statusDone() },
    { id: 'cancelled', name: m.tasks_statusCancelled() },
  ];
}

/** The status a board column gives its cards: a `move`'s `toGroup` (a string there) as the column's id. */
export function boardStatus(group: string): TaskStatus {
  return boardColumns().find((c) => c.id === group)?.id ?? 'needs-action';
}

// ── The form's draft (src/components/task-form.html) ───────────────────────────────────────────────────────

export type RepeatChoice = 'none' | 'daily' | 'weekly' | 'monthly' | 'yearly' | 'custom';

/** The fields the form edits; `orig` holds them as they were, so only the changed ones are posted. */
export interface TaskFields {
  summary: string;
  description: string;
  list: string;
  dueDate: string;
  dueTime: string;
  startDate: string;
  startTime: string;
  priority: string;
  percent: number;
  tags: string;
  repeat: RepeatChoice;
  parent: string;
}

export interface TaskDraft extends TaskFields {
  /** the task's key (null: a new task) */
  key: string | null;
  /** a new task's URL (made from a mail: the link to it); sent only for a new task */
  url: string;
  uid: string;
  account_id: string;
  href: string | null;
  /** the task's RRULE as it is (shown read-only while `repeat` is 'custom') */
  rrule: string | null;
  /**
   * The zone of the task's timed DUE / DTSTART as the API gave it (the viewer's, null for a floating time), sent
   * back with a changed time so a floating time stays floating; absent (a date, no value, a new task): the viewer's.
   */
  dueTz?: string | null;
  startTz?: string | null;
  /** made from an encrypted mail: the form notes that the task (its title, notes) is stored unencrypted */
  fromEncrypted?: boolean;
  orig: TaskFields | null;
  /** it has alarms, which another app set: it reminds at those */
  hasAlarm?: boolean;
  /** its list is read-only: the form shows it, changes nothing */
  readOnly: boolean;
  /** its list's name (shown while `readOnly`: the list is none of the form's choices) */
  listName: string;
}

const SIMPLE_RULE = /^FREQ=(DAILY|WEEKLY|MONTHLY|YEARLY)$/i;

/** The repeat select's value for a rule: a plain FREQ, else 'custom' (kept unless changed). */
export function repeatChoice(rrule: string | null): RepeatChoice {
  if (!rrule) return 'none';
  const m1 = SIMPLE_RULE.exec(rrule.trim());
  return m1 ? (m1[1]!.toLowerCase() as RepeatChoice) : 'custom';
}

/** Priority written as the select's value: '0' none, '1' high, '5' medium, '9' low. */
function priorityChoice(p: number): string {
  return isHigh(p) ? '1' : p === 5 ? '5' : p >= 6 && p <= 9 ? '9' : '0';
}

/**
 * A new task's draft: into the list shown (a smart list: `fallback`, the first list), due today in the Today
 * list, high priority in Important.
 */
export function newTaskDraft(param: string | null | undefined, lists: readonly CalendarJson[], today: string, fallback = ''): TaskDraft {
  const smart = smartOf(param);
  const cal = listByKey(lists, realListOf(param)) ?? listByKey(lists, fallback) ?? lists[0];
  return {
    key: null, uid: '', account_id: cal?.account_id ?? '', href: null, rrule: null, orig: null, url: '', readOnly: false, listName: '',
    summary: '', description: '', list: cal ? listKey(cal) : '',
    dueDate: smart === 'today' || smart === 'scheduled' ? today : '', dueTime: '', startDate: '', startTime: '',
    priority: smart === 'important' ? '1' : '0', percent: 0, tags: '', repeat: 'none', parent: '',
  };
}

/** The draft of an existing task. */
export function editTaskDraft(t: Task): TaskDraft {
  const fields: TaskFields = {
    summary: t.summary, description: t.description, list: `${t.account_id}|${t.calendar_href}`,
    dueDate: t.due?.date ?? '', dueTime: t.due?.time ?? '', startDate: t.dtstart?.date ?? '', startTime: t.dtstart?.time ?? '',
    priority: priorityChoice(t.priority), percent: t.percent, tags: t.categories.join(', '),
    repeat: repeatChoice(t.rrule), parent: t.parent_uid ?? '',
  };
  return {
    ...fields, key: t.key, uid: t.uid, account_id: t.account_id, href: t.href, rrule: t.rrule, url: t.url ?? '', orig: { ...fields },
    ...(t.due?.time ? { dueTz: t.due.tz } : {}), ...(t.dtstart?.time ? { startTz: t.dtstart.tz } : {}),
    readOnly: t.read_only, listName: t.list_name, hasAlarm: t.has_alarm,
  };
}

function tags(text: string): string[] {
  return [...new Set(text.split(',').map((s) => s.trim()).filter(Boolean))];
}

function time(date: string, timeOfDay: string, tz: string | null): TaskTime | null {
  if (!date) return null;
  return timeOfDay ? { date, time: timeOfDay, tz: tz || null } : { date, time: null, tz: null };
}

/**
 * The body of `POST /api/task?tz=` for a draft: a new task with its filled fields; an edit with only the fields
 * changed (sending an unchanged time back would move its zone to the viewer's). `tz`: the viewer's zone, for times
 * that had none (a changed time keeps the zone it had: floating stays floating).
 */
export function taskBody(d: TaskDraft, lists: readonly CalendarJson[], tz: string): TaskBody {
  const cal = listByKey(lists, d.list);
  const o = d.orig;
  // (a range input's model may write the percent as a string)
  const changed = <K extends keyof TaskFields>(...keys: K[]) => !o || keys.some((k) => String(d[k]) !== String(o[k]));
  const body: TaskBody = { account_id: d.account_id };
  if (d.href) body.href = d.href;
  if (cal && (!o || d.list !== o.list)) { body.account_id = cal.account_id; body.calendar_href = cal.href; }
  if (changed('summary')) body.summary = d.summary.trim();
  if (changed('description') && (o || d.description)) body.description = d.description;
  if (changed('dueDate', 'dueTime') && (o || d.dueDate)) body.due = time(d.dueDate, d.dueTime, d.dueTz === undefined ? tz : d.dueTz);
  if (changed('startDate', 'startTime') && (o || d.startDate)) body.dtstart = time(d.startDate, d.startTime, d.startTz === undefined ? tz : d.startTz);
  if (changed('priority') && (o || d.priority !== '0')) body.priority = Number(d.priority);
  if (changed('percent') && (o || d.percent)) body.percent = Math.max(0, Math.min(100, Math.round(Number(d.percent) || 0)));
  if (changed('tags') && (o || d.tags.trim()) && (!o || tags(d.tags).join('\0') !== tags(o.tags).join('\0'))) body.categories = tags(d.tags);
  if (changed('repeat') && d.repeat !== 'custom' && (o || d.repeat !== 'none')) body.rrule = d.repeat === 'none' ? null : `FREQ=${d.repeat.toUpperCase()}`;
  if (changed('parent') && (o || d.parent)) body.parent_uid = d.parent || null;
  if (!o && d.url) body.url = d.url;
  return body;
}

/** The lists a task may go to: any for a new one, its own account's for an existing one (a move stays in the account). */
export function formLists(lists: readonly CalendarJson[], d: Pick<TaskDraft, 'key' | 'account_id'>): CalendarJson[] {
  return d.key ? lists.filter((c) => c.account_id === d.account_id) : [...lists];
}

/** The parents a task may get: open tasks of its list, not itself nor one of its own subtasks. */
export function parentChoices(tasks: readonly Task[], d: Pick<TaskDraft, 'uid' | 'parent'>): Task[] {
  if (!d.uid) return tasks.filter((t) => isOpen(t) || t.uid === d.parent);
  const below = new Set<string>([d.uid]);
  for (let grew = true; grew;) {
    grew = false;
    for (const t of tasks) if (t.parent_uid && below.has(t.parent_uid) && !below.has(t.uid)) { below.add(t.uid); grew = true; }
  }
  return tasks.filter((t) => !below.has(t.uid) && (isOpen(t) || t.uid === d.parent));
}

/**
 * Quick add: a new task with a title, into the list shown (a smart list: the first list); due today in Today, high
 * priority in Important. (The field is `required` and shown only with a list, so title and list are there.)
 */
export function quickBody(title: string, param: string | null | undefined, lists: readonly CalendarJson[], today: string, fallback = ''): TaskBody {
  const d = newTaskDraft(param, lists, today, fallback);
  const cal = listByKey(lists, d.list);
  const body: TaskBody = { account_id: cal?.account_id ?? '', calendar_href: cal?.href ?? null, summary: title.trim() };
  if (d.dueDate) body.due = { date: d.dueDate, time: null, tz: null };
  if (d.priority !== '0') body.priority = Number(d.priority);
  return body;
}

// ── New list (src/components/task-list-dialog.html) ────────────────────────────────────────────────────────

export interface ListDraft {
  name: string;
  account_id: string;
  color: string;
  /** the list changed (renamed or deleted); none: a new list */
  href?: string;
  /** the list is a calendar with events too (deleting it deletes them) */
  hasEvents?: boolean;
}

export function newListDraft(accounts: readonly Pick<CalDavAccountJson, 'account_id'>[]): ListDraft {
  return { name: '', account_id: accounts[0]?.account_id ?? '', color: '#3b82f6' };
}

/** The draft of an existing list: its name and colour (`<input type="color">` takes only `#rrggbb`). */
export function editListDraft(cal: CalendarJson): ListDraft {
  const color = /^#[0-9a-f]{6}/i.exec(cal.color ?? '')?.[0] ?? '#3b82f6';
  return { name: cal.name, account_id: cal.account_id, color, href: cal.href, hasEvents: cal.has_events };
}

/** PATCH /api/calendar (form encoded): the list's new name and colour. */
export function editListBody(d: ListDraft): { account_id: string; href: string; name: string; color: string } {
  return { account_id: d.account_id, href: d.href ?? '', name: d.name.trim(), color: d.color };
}

/** <alloy-board>'s words in the page's language (a refused move is the page's `data-sn-catch`: `m.tasks_board_failed()`). */
export function boardText(): BoardText {
  return {
    handle: (name) => m.tasks_board_handle({ name }),
    instructions: m.tasks_board_instructions(),
    lifted: (name, list, position, total) => m.tasks_board_lifted({ name, list, position, total }),
    moved: (name, list, position, total) => m.tasks_board_moved({ name, list, position, total }),
    dropped: (name, list, position, total) => m.tasks_board_dropped({ name, list, position, total }),
    cancelled: (name, list, position) => m.tasks_board_cancelled({ name, list, position }),
  };
}

/** POST /api/calendar (form encoded): a collection for tasks only. */
export function newListBody(d: ListDraft): { name: string; account_id: string; color: string; components: 'tasks' } {
  return { name: d.name.trim(), account_id: d.account_id, color: d.color, components: 'tasks' };
}
