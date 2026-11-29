// The words of sinter-alloy's components in the page's language (their `text` prop; English is their default).
import { m } from '@tiaforge-ui/sinter/messages';
import type { DayText, RangeText, SortableText } from '@tiavision/sinter-alloy';

/** <alloy-range>'s words: its button with no range, the presets, the month buttons, the hint while picking. */
export function rangeText(): RangeText {
  return {
    placeholder: m.range_any(),
    from: m.range_from(),
    until: m.range_until(),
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

/** <alloy-sortable>'s words: the handle's label and instructions, the live region's announcements, a refused save. */
export function sortableText(): SortableText {
  return {
    handle: (name) => m.sort_handle({ name }),
    instructions: m.sort_instructions(),
    lifted: (name, position, total) => m.sort_lifted({ name, position, total }),
    moved: (name, position, total) => m.sort_moved({ name, position, total }),
    dropped: (name, position, total) => m.sort_dropped({ name, position, total }),
    cancelled: (name, position) => m.sort_cancelled({ name, position }),
    failed: m.sort_failed(),
  };
}

/** <alloy-day>'s words: its default button with no day, the month buttons. */
export function dayText(): DayText {
  return { placeholder: m.cal_pickDay(), prev: m.cal_aria_prevMonth(), next: m.cal_aria_nextMonth() };
}
