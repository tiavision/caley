import { describe, expect, it } from 'vitest';
import { weekMonth, weekPickerDay } from './calendar.ts';

describe('weekMonth', () => {
  it('gives the current week the month of today', () => {
    // Mon Nov 30 – Sun Dec 6 2026, today Sunday Dec 6
    expect(weekMonth('2026-11-30', '2026-12-06')).toBe('2026-12');
    // Mon Dec 28 – Sun Jan 3, today Fri Jan 1: January, though most days are December's
    expect(weekMonth('2026-12-28', '2027-01-01')).toBe('2027-01');
  });

  it('gives another week the month most of its days are in', () => {
    expect(weekMonth('2026-11-30', '2026-11-20')).toBe('2026-12');
    expect(weekMonth('2026-12-28', '2026-12-06')).toBe('2026-12');
    expect(weekMonth('2027-03-29', '2026-12-06')).toBe('2027-04');
    expect(weekMonth('2026-12-07', '2026-12-06')).toBe('2026-12');
  });
});

describe('weekPickerDay', () => {
  it('opens the picker on the week\'s month', () => {
    expect(weekPickerDay('2026-11-30', '2026-12')).toBe('2026-12-01');
    expect(weekPickerDay('2026-12-07', '2026-12')).toBe('2026-12-07');
    expect(weekPickerDay('2026-12-28', '2026-12')).toBe('2026-12-28');
  });
});
