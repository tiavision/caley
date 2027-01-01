/** Whether this browser is on an Android phone or tablet: only there the menu asks to test the app (src/components/app-test-link.html). */
export function onAndroid(agent: string = globalThis.navigator?.userAgent ?? ''): boolean {
  return /\bAndroid\b/.test(agent);
}
