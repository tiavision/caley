// What jsdom lacks for the pages' dialogs and uploads, as browsers do it. Imported by the page and component tests.

// Modal dialogs: open/close set `open` and fire `toggle` (and `close`).
if (!HTMLDialogElement.prototype.showModal) {
  HTMLDialogElement.prototype.showModal = function () { if (this.open) return; this.open = true; this.dispatchEvent(new Event('toggle')); };
  HTMLDialogElement.prototype.close = function () { if (!this.open) return; this.open = false; this.dispatchEvent(new Event('toggle')); this.dispatchEvent(new Event('close')); };
}
// Popovers: jsdom has none; showPopover() marks the element `data-popover-open` (a test reads that), hidePopover() unmarks it,
// each firing `toggle` with its newState as the browser does (sinter-alloy's pickers render their calendar on it), and
// `:popover-open` matches a marked one.
if (!HTMLElement.prototype.showPopover) {
  const toggle = (el: HTMLElement, open: boolean) => {
    if (el.hasAttribute('data-popover-open') === open) return;
    el.toggleAttribute('data-popover-open', open);
    el.dispatchEvent(Object.assign(new Event('toggle'), { oldState: open ? 'closed' : 'open', newState: open ? 'open' : 'closed' }));
  };
  HTMLElement.prototype.showPopover = function () { toggle(this, true); };
  HTMLElement.prototype.hidePopover = function () { toggle(this, false); };
  const matches = Element.prototype.matches;
  Element.prototype.matches = function (selector: string) {
    return selector === ':popover-open' ? this.hasAttribute('data-popover-open') : matches.call(this, selector);
  };
}
if (!Element.prototype.scrollTo) Element.prototype.scrollTo = function () {};   // jsdom lays nothing out

// Command invokers: a click on a [commandfor] button runs its command after the click's handlers, as the
// browser's default action does (show-modal on an open dialog and close on a closed one do nothing).
document.addEventListener('click', (e) => {
  const button = (e.target as Element).closest?.('button[commandfor]');
  if (!button || e.defaultPrevented) return;
  const dialog = document.getElementById(button.getAttribute('commandfor')!);
  if (!(dialog instanceof HTMLDialogElement)) return;
  const command = button.getAttribute('command');
  queueMicrotask(() => (command === 'show-modal' ? dialog.showModal() : command === 'close' ? dialog.close() : undefined));
});

// Blob.stream (jsdom 31 has none): Node's Request reads a FormData body's files through it, and without it the
// body of an upload (the ICS import's file) never finishes, so the request never reaches the mock.
if (!Blob.prototype.stream) {
  Blob.prototype.stream = function (this: Blob) {
    const blob = this;
    return new ReadableStream<Uint8Array>({
      async start(controller) { controller.enqueue(new Uint8Array(await blob.arrayBuffer())); controller.close(); },
    }) as ReturnType<Blob['stream']>;
  };
}
