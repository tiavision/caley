// The APIs the pages call (sinter({ apis }), sinter's docs/apis.md), for the build (vite.config.ts) and the page
// tests (src/test-components.ts): the backend's JSON API under /api, described by openapi.json, which the backend
// generates from its routes (`UPDATE_OPENAPI=1 cargo test openapi` in backend/; the test fails while the file is
// stale). Pages write paths relative to it (`src="/calendars"`), checked against the spec with their query
// parameters, bodies and types; the page's own routes outside /api are `site:` (`site:/auth/login`), the wiki's API
// (hazel-cms embedded in the backend, src/wiki.rs, its spec generated the same way) is `wiki:`.

/** `openapi`, `wiki`: the specs' files (the build) or the parsed documents (tests). */
export function apis<T, W>(openapi: T, wiki: W) {
  return {
    main: {
      default: true,
      base: '/api',
      openapi,
      // How the lists page (the mail list by offset, the mail search by keyset): the page size is `limit`, a keyset
      // page's direction `direction`.
      paginate: { params: { size: 'limit', direction: 'direction' }, directions: { first: 'forward', prev: 'backward', next: 'forward' } },
      // What each list endpoint returns, said once (the types come from the spec). /contacts is read as two
      // lists (its contacts, its address books), so its resources say which.
      defaults: {
        'GET /events': { key: 'date_iso' },
        'GET /tasks/days': { key: 'date_iso' },
        'GET /email/thread': { select: 'messages', key: 'account_id,mailbox,uid' },
        'GET /email/thread-events': { key: 'account_id,mailbox,uid' },
        'GET /email/identities': { select: 'identities', key: 'identity_id' },
        'GET /email/accounts': { select: 'accounts', key: 'account_id' },
        'GET /email/mailboxes': { select: 'mailboxes', key: 'account_id,name' },
        'GET /email/folders': { select: 'folders', key: 'folder_id' },
        'GET /email/messages': { select: 'messages', total: 'total', key: 'account_id,mailbox,uid' },
        'GET /email/search': { select: 'messages', key: 'account_id,mailbox,uid' },
        'GET /email/suggest-addrs': { select: 'addrs' },
        'GET /search': { key: 'account_id,calendar_href,uid,dtstart' },
        'GET /caldav/accounts': { select: 'accounts', key: 'account_id' },
        'GET /calendar/event-emails': { key: 'account_id,mailbox,uid' },
        'GET /calendars': { key: 'account_id,href' },
        'GET /pgp/keys': { key: 'fingerprint' },
        'GET /tasks': { key: 'key' },
        'GET /tasks/reminders': { key: 'tag' },
        'GET /storages': { key: 'storage_id' },
        'GET /storage/files': { key: 'path' },
        'GET /storage/links': { key: 'id' },
        'GET /notices': { key: 'kind,subject' },
        'GET /agents': { key: 'id' },
        'GET /agent/log': { key: 'id' },
      },
    },
    wiki: {
      base: '/wiki-api',
      openapi: wiki,
      // (hazel-cms's spec leaves `space` out: these are the user's own wiki without it, the shared one it names with it)
      defaults: {
        'GET /admin/api/collections/pages/by-path': { query: ['space'] },
        'GET /admin/api/collections/pages/entries/{id}/revisions/{rev}': { query: ['space'] },
        'GET /admin/api/collections/pages/tree': { select: 'items', key: 'id', query: ['space'] },
        'GET /admin/api/collections/pages/entries': { select: 'items', key: 'id', query: ['space'] },
        'GET /admin/api/collections/{collection}/entries/{id}/backlinks': { select: 'items', key: 'id', query: ['space'] },
        'GET /admin/api/collections/pages/entries/{id}/revisions': { select: 'items', key: 'rev', query: ['space'] },
        'GET /admin/api/spaces': { select: 'items', key: 'id' },
        'GET /admin/api/spaces/{space}/members': { select: 'items', key: 'id' },
        'GET /admin/api/search': { select: 'items', key: 'id' },
        'GET /admin/api/media': { select: 'items', key: 'id' },
      },
    },
    // the demo's sign-in (DEMO_MODE only), outside /api (backend/src/local_auth.rs); a public wiki page as anyone reads it
    // (hazel-cms's public API, which its spec leaves out)
    site: { operations: { 'POST /auth/login': {}, 'GET /wiki-api/api/v1/pages/{id}': { query: ['md'] } } },
  };
}
