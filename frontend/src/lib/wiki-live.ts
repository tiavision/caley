// The shared text of the wiki page being edited (src/components/wiki-editor.ts opens and closes it), for the actions
// that save or discard it (src/actions/wiki.ts). One page is edited at a time.
import type { CallContext } from '@tiaforge-ui/sinter';
import type { WikiSaved } from './wiki.ts';

export interface WikiLive {
  /** Whether there is a shared text to save, also while the connection is lost. */
  readonly joined: boolean;
  save(title: string, body: string, ctx: Pick<CallContext, 'request'>): Promise<WikiSaved>;
  discard(ctx: Pick<CallContext, 'request'>): Promise<void>;
}

let open: WikiLive | null = null;

export function liveEditor(): WikiLive | null {
  return open;
}

export function setLiveEditor(live: WikiLive | null): void {
  open = live;
}
