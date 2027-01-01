// Words as the index has them: Snowball's German stems (the server's SEARCH_MODE=German), then without accents.
import German from '../../../frontend/src/lib/snowball/german.js';
const ALIKE = { ß: 'ss', ø: 'o', ł: 'l' };
export const fold = (s) => s.toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]+/g, '').replace(/[ßøł]/g, (c) => ALIKE[c]);
export const WORD = /[\p{L}\p{N}\p{M}]+/gu;
export function stemmer() {
  const g = new German(), known = new Map();
  return (w) => {
    let s = known.get(w);
    if (s === undefined) {
      if (known.size > 200_000) known.clear(); // (order numbers and the like would fill the memory)
      known.set(w, s = fold(g.stem(w.normalize('NFC').toLowerCase())));
    }
    return s;
  };
}
