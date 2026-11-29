// The words of sinter-alloy's components in the page's language (their `text` prop; English is their default).
import { m } from '@tiaforge-ui/sinter/messages';
import type { RangeText } from '@tiavision/sinter-alloy';

/** <alloy-range>'s words: its button with no range, the presets, the month buttons, the hint while picking. */
export function rangeText(): RangeText {
  return {
    placeholder: m.range_any(),
    prev: m.range_prev(),
    next: m.range_next(),
    pickEnd: m.range_pickEnd(),
    clear: m.range_clear(),
    last7: m.range_last7(),
    last30: m.range_last30(),
    month: m.range_month(),
    lastMonth: m.range_lastMonth(),
  };
}
