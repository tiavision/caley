export type { Body, Element, LinkInfo } from '@tiavision/sinter-mail';

/** What the app answers to /message (HtmlView.kt): `images` the origins whose images it loads, `again` whether it was shown before and is to be as high at once. */
export interface AppMessage { html: string; images: string[]; again: boolean }
