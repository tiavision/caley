/**
 * Where the app opens next time (backend `landing.rs`): the page shown last. The server sees a page load itself, but a
 * swap (sinter's `swap: true`) shows HTML that was fetched as its link was hovered, clicked or not, so the page says
 * that it is shown: `sn-page`, fired after each page mounts. The first one of a document was loaded, not swapped in.
 * A failure is ignored: the app opens on the page before then.
 */
export function installLastPage(): void {
  let known = location.pathname;
  document.addEventListener('sn-page', () => {
    if (location.pathname === known) return;
    known = location.pathname;
    void fetch('/api/last-page', {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ path: known }),
      keepalive: true,   // the user may already be leaving again
    }).catch(() => {});
  });
}
