// The script of <task-reminders>: a timer per task reminder of the next hours.
import { pageLanguage } from '../lib/date-format.ts';
import { pagePath } from '../lib/locale-path.ts';
import { localDateIso } from '../lib/format.ts';
import { dueText } from '../lib/tasks.ts';
import type { TaskReminder } from '../sinter.types.ts';
import { TaskRemindersComponent } from './task-reminders.html';

/** Desktop notifications for the tasks' reminders. */
export class TaskReminders extends TaskRemindersComponent {
  #timers: ReturnType<typeof setTimeout>[] = [];
  // Reminders from before the page was opened are not this page's; one that passed while it was open (the computer
  // slept, and the list was loaded again before the timers ran) still is, once.
  #since = Date.now();
  #shown = new Set<string>();

  // (a resource's own `refresh` pauses while the tab is hidden, which is when these matter)
  #hourly: ReturnType<typeof setInterval> | undefined;

  connected() {
    this.#hourly = setInterval(() => this.emit('reminders-stale'), 3600_000);
    this.propsChanged();
  }

  propsChanged() {
    this.#clear();
    for (const r of this.props.reminders ?? []) {
      const at = r.fire_at * 1000;
      if (at < this.#since || this.#shown.has(r.tag)) continue;
      this.#timers.push(setTimeout(() => this.#show(r), Math.max(0, at - Date.now())));
    }
  }

  disconnected() {
    clearInterval(this.#hourly);
    this.#clear();
  }

  #clear() {
    for (const t of this.#timers) clearTimeout(t);
    this.#timers = [];
  }

  #show(r: TaskReminder) {
    if (Notification.permission !== 'granted') return;
    this.#shown.add(r.tag);
    // the tag a device's pushed reminder has (backend/src/task_reminders.rs), and other pages' own: they replace each other
    const notification = new Notification(r.summary, {
      body: dueText({ due: r.due, dtstart: null }, localDateIso(new Date()), pageLanguage()),
      icon: '/icons/icon-192x192.png',
      tag: r.tag,
    });
    notification.onclick = () => {
      window.focus();
      window.location.assign(pagePath(r.url));
      notification.close();
    };
  }
}
