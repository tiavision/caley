import type { Body, ParseOptions } from '@tiavision/sinter-mail';
import { ownLayout as own } from '../../src/lib/mail-html.ts';

export * as email from '@tiavision/sinter-mail';

/** Whether a mail brings its own page layout and is shown edge to edge, as in the web's reader. */
export const ownLayout = (body: Body): boolean => own(body);

/** Every image is asked of the app, which loads the mail's own and those of the origins the user allows. */
export function appOptions(media: 'wide' | 'narrow'): ParseOptions {
  return { media, images: 'proxy', proxy: '/image?url={url}', cid: '/image?cid={cid}' };
}

/**
 * A mail that only says it works on a dark page (`color-scheme: light dark`) without a rule for one is read as if it had
 * not said so: many set black text all the same. With colours of its own it then gets the light sheet.
 */
export function unclaimed(html: string): string {
  if (/prefers-color-scheme\s*:\s*dark|light-dark\(/i.test(html)) return html;
  return html.replace(/<style[\s\S]*?<\/style>|<[^>]*>/gi, (tag) => tag.replace(/color-scheme/gi, 'x-scheme'));
}
