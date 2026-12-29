// The script of <wiki-checklist>: enables and names the checkboxes <md-doc> draws, ticks them as `tasks` says, and reports
// a tick. The boxes stay the same elements through all of it (wikiSteady()), so a finger or the keyboard keeps its box.
import { WikiChecklistComponent } from './wiki-checklist.html';

export class WikiChecklist extends WikiChecklistComponent {
  // (the text is drawn anew when it changes)
  #drawn = new MutationObserver(() => this.#set());

  connected() {
    this.#drawn.observe(this.root, { subtree: true, childList: true });
    this.root.addEventListener('change', this.#ticked);
    this.#set();
  }

  propsChanged() {
    this.#set();
  }

  disconnected() {
    this.#drawn.disconnect();
  }

  #boxes = () => [...this.root.querySelectorAll<HTMLInputElement>('.task-list-item input[type="checkbox"]')];

  #set() {
    const boxes = this.#boxes();
    const { tasks, writable } = this.props;
    // (the text is about to be drawn anew)
    if (boxes.length !== tasks.length) return;
    boxes.forEach((box, i) => {
      box.disabled = !writable;
      box.checked = tasks[i]!.checked;
      box.setAttribute('aria-label', tasks[i]!.text);
    });
  }

  #ticked = (event: Event) => {
    const box = event.target as HTMLInputElement;
    const index = this.#boxes().indexOf(box);
    const task = this.props.tasks[index];
    if (task) this.emit('wiki-tick', { index, text: task.text, checked: box.checked });
  };
}
