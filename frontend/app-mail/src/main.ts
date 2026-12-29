// The mail page of the Android app (../index.html).
import '@tiavision/sinter-mail/mail.css';
import './page.css';
import type { LinkInfo } from '@tiavision/sinter-mail';

// A link of the mail goes to the app as a navigation, which it catches (link.invalid is no address), so the page has no
// other way into the app. `says` is what the link claims when it is to be asked about first, by the web's rule (linkPrompts).
document.addEventListener('mail-link', (e) => {
  e.preventDefault();
  const { href, text, shown, flags } = (e as CustomEvent<LinkInfo>).detail;
  const says = flags.some((f) => f !== 'idn') ? shown || text.trim() || href : '';
  location.href = `https://link.invalid/?${new URLSearchParams({ href, says })}`;
});

// Tells the app that the mail stands there; without it (a web view too old for the page) the app shows the mail's text.
const drawn = new MutationObserver(() => {
  if (!document.querySelector('.mail-box')?.firstChild) return;
  drawn.disconnect();
  void fetch('/drawn');
  // (once this is painted, and the screen has had a moment for the way in)
  requestAnimationFrame(() => setTimeout(() => document.body.dispatchEvent(new CustomEvent('whole')), 60));
});
drawn.observe(document, { childList: true, subtree: true });
