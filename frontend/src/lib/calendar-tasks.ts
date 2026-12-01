// Tasks on the calendar page (calendar/index.html, src/components/calendar-task.html): GET /api/tasks/days lists
// each day's tasks (open ones on their DUE, else DTSTART, date; overdue ones on today; completed ones on the day they
// were completed). Pure helpers, exported to templates through src/sinter.helpers.ts.
import { m } from '@tiaforge-ui/sinter/messages';
import type { DayEventsJson, EventJson } from '../types/calendar.ts';
import { addDays, eventsOn, monthRange } from './calendar.ts';
import { dateFormat } from './date-format.ts';

/** A DUE or DTSTART of `/api/tasks/days` (TaskTimeJson): times with a zone are in the viewer's zone. */
export interface TaskTimeJson { date: string; time: string | null; tz: string | null }

export type TaskStatus = 'needs-action' | 'in-process' | 'completed' | 'cancelled';

/** The fields of the API's `Task` the calendar reads. */
export interface TaskJson {
  key: string;
  account_id: string;
  calendar_href: string;
  href: string;
  summary: string;
  status: TaskStatus;
  due: TaskTimeJson | null;
  dtstart: TaskTimeJson | null;
  color: string;
  list_name: string;
  /** its list is read-only: the checkbox is disabled, the row not dragged */
  read_only: boolean;
  days_late: number;
}

/** A day of `/api/tasks/days`. */
export interface TaskDayJson { date_iso: string; is_today: boolean; tasks: TaskJson[] }

/** The days the grid shows (the week, or the month grid with its neighbours' days), for `/tasks/days`. */
export function taskRange(view: string, weekStart: string, gridMonth: string): { start: string; end: string } {
  return view === 'week' ? { start: weekStart, end: addDays(weekStart, 6) } : monthRange(gridMonth);
}

/** The tasks of day `iso` (none while the tasks are off or not loaded). */
export function tasksOn(days: readonly TaskDayJson[] | null | undefined, iso: string): TaskJson[] {
  return days?.find((d) => d.date_iso === iso)?.tasks ?? [];
}

/** The task's date on the calendar: DUE, else DTSTART. */
function taskDate(t: Pick<TaskJson, 'due' | 'dtstart'>): TaskTimeJson | null {
  return t.due ?? t.dtstart;
}

/** The time an open task is due ("17:00", in the page's time format), '' for a date or a done task. */
export function taskTime(t: Pick<TaskJson, 'due' | 'dtstart' | 'status'>): string {
  const d = taskDate(t);
  if (!d?.time || t.status === 'completed') return '';
  const [y, mo, day] = d.date.split('-').map(Number);
  const [h, min] = d.time.split(':').map(Number);
  const at = new Date(y!, (mo ?? 1) - 1, day ?? 1, h ?? 0, min ?? 0);
  return dateFormat(typeof navigator === 'undefined' ? 'en' : navigator.language || 'en', { hour: '2-digit', minute: '2-digit' }).format(at);
}

/** "· 3 days late" for an overdue task (shown on today), else ''. */
export function taskLate(t: Pick<TaskJson, 'days_late'>): string {
  if (t.days_late <= 0) return '';
  return t.days_late === 1 ? m.cal_taskLateOne() : m.cal_taskLate({ n: String(t.days_late) });
}

/** The task list's key on the Tasks page (`?list=`). */
export function taskListKey(t: Pick<TaskJson, 'account_id' | 'calendar_href'>): string {
  return `${t.account_id}|${t.calendar_href}`;
}

/** PATCH /task/status's body for a tick: `on`, the checkbox's new state (done, or open again). */
export function taskStatusBody(t: Pick<TaskJson, 'account_id' | 'href'>, on: boolean): { account_id: string; href: string; status: TaskStatus } {
  return { account_id: t.account_id, href: t.href, status: on ? 'completed' : 'needs-action' };
}

/** A tick shown before the days reload: the status it was ticked from (`base`) and the checkbox's state. */
export interface TaskTick { base: string; on: boolean }

/** Whether the task shows as done: the tick while the task's status is still the one it was ticked from, else its status. */
export function taskDone(t: Pick<TaskJson, 'status'>, tick: TaskTick | null): boolean {
  return tick && tick.base === t.status ? tick.on : t.status === 'completed';
}

/** The checkbox's label: "Done: Send report" / "Not done: Send report". */
export function taskCheckLabel(t: Pick<TaskJson, 'summary' | 'status'>): string {
  return t.status === 'completed' ? m.cal_taskReopen({ title: t.summary }) : m.cal_taskComplete({ title: t.summary });
}

// ── The month grid's cells: events, then tasks ─────────────────────────────────────────────────────────────

/** A cell's items: the events and tasks that fit (`fit`, measured by <month-fit>: events first), the rest as "+N". */
export function cellItems(days: readonly DayEventsJson[], taskDays: readonly TaskDayJson[] | null | undefined, iso: string,
  fit: Readonly<Record<string, number>>): { shown: EventJson[]; tasks: TaskJson[]; hidden: number; all: EventJson[]; allTasks: TaskJson[]; count: number } {
  const all = eventsOn(days, iso);
  const allTasks = tasksOn(taskDays, iso);
  const n = iso in fit ? fit[iso]! : Infinity;
  const shown = all.slice(0, n);
  const tasks = allTasks.slice(0, Math.max(0, n - shown.length));
  const count = all.length + allTasks.length;
  return { shown, tasks, hidden: count - shown.length - tasks.length, all, allTasks, count };
}

// ── Moving a task to another day (its row dragged onto a day, <alloy-drop>) ──────────────────────────────────

/** A task row's drag key: told apart from the events' chip keys (chipKey()) by its prefix. */
export function taskDragKey(iso: string, t: Pick<TaskJson, 'key'>): string {
  return `task\0${iso}\0${t.key}`;
}

/**
 * The task row being dragged: its task and its own date (DUE, else DTSTART), the day that refuses it. An overdue
 * task's row is on today, but its date is an earlier day: dropped on today, it is due today.
 */
export interface MovingTask { task: TaskJson; day: string }

/** The task row of `key` (taskDragKey()), or null (an event's chip). */
export function taskByDragKey(days: readonly TaskDayJson[] | null | undefined, key: string): MovingTask | null {
  if (!key.startsWith('task\0')) return null;
  for (const day of days ?? []) {
    for (const t of day.tasks) if (taskDragKey(day.date_iso, t) === key) return { task: t, day: taskDate(t)?.date ?? day.date_iso };
  }
  return null;
}

/**
 * POST /task's body for a task dropped on `date`: its DUE on that date, its time and zone kept (a task with only
 * DTSTART: its DTSTART). Only the changed field is sent: one sent back unchanged would be written again. A DTSTART
 * that would come after the new DUE's day moves along by as many days (RFC 5545: DUE is after DTSTART; servers
 * store what they get, other apps read such a task as starting after it is due).
 */
export function movedTaskBody(moving: MovingTask | null, date: string): { account_id: string; href: string; due?: TaskTimeJson; dtstart?: TaskTimeJson } {
  if (!moving) return { account_id: '', href: '' };
  const t = moving.task;
  const body = { account_id: t.account_id, href: t.href };
  if (t.due) {
    const due = { date, time: t.due.time, tz: t.due.tz };
    if (!t.dtstart || t.dtstart.date <= date) return { ...body, due };
    const days = Math.round((Date.parse(date) - Date.parse(t.due.date)) / 86_400_000);
    return { ...body, due, dtstart: { ...t.dtstart, date: addDays(t.dtstart.date, days) } };
  }
  if (t.dtstart) return { ...body, dtstart: { date, time: t.dtstart.time, tz: t.dtstart.tz } };
  return body;
}
