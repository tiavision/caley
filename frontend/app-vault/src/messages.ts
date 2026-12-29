// The web's texts without sinter's build: the ones the encryption code says (`virtual:messages`, ../vite.config.ts), in
// the app's language (`/?lang=de`).
import texts from 'virtual:messages';

const lang = new URLSearchParams(location.search).get('lang') === 'de' ? 'de' : 'en';

export const getLocale = () => lang;

export const m = new Proxy({} as Record<string, (params?: Record<string, unknown>) => string>, {
  get: (_, key: string) => (params: Record<string, unknown> = {}) =>
    (texts[lang][key] ?? texts.en[key] ?? key).replace(/\{(\w+)\}/g, (all, name: string) => (name in params ? String(params[name]) : all)),
});
