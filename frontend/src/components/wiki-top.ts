// The script of <wiki-top>: scrolls the wiki's pane to its top when it shows another page.
import { WikiTopComponent } from './wiki-top.html';

export class WikiTop extends WikiTopComponent {
  #page = '';

  connected() { this.#page = this.props.page; }

  propsChanged() {
    if (this.props.page === this.#page) return;
    this.#page = this.props.page;
    this.root.closest('.wiki-content')?.scrollTo({ top: 0, behavior: 'instant' });
  }
}
