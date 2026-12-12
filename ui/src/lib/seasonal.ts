// Which seasonal decoration the message box wears today (ADR 0065).
// A holiday wins over the season; seasons follow whole months (December is winter).

export type Occasion = 'winter' | 'christmas' | 'newyear' | 'spring' | 'easter' | 'summer' | 'autumn' | 'independence';

/** Occasions that also frost the box's edges. */
export const FROSTY: ReadonlySet<Occasion> = new Set<Occasion>(['winter', 'christmas']);

/** Easter Sunday of a Gregorian year (Meeus/Jones/Butcher), as a local date. */
export function easterSunday(year: number): Date {
  const a = year % 19;
  const b = Math.floor(year / 100);
  const c = year % 100;
  const d = Math.floor(b / 4);
  const e = b % 4;
  const f = Math.floor((b + 8) / 25);
  const g = Math.floor((b - f + 1) / 3);
  const h = (19 * a + b - d - g + 15) % 30;
  const i = Math.floor(c / 4);
  const k = c % 4;
  const l = (32 + 2 * e + 2 * i - h - k) % 7;
  const m = Math.floor((a + 11 * h + 22 * l) / 451);
  const month = Math.floor((h + l - 7 * m + 114) / 31);
  const day = ((h + l - 7 * m + 114) % 31) + 1;
  return new Date(year, month - 1, day);
}

export function occasionFor(date: Date): Occasion {
  const year = date.getFullYear();
  const month = date.getMonth() + 1;
  const day = date.getDate();
  if (month === 12 && day >= 20 && day <= 26) return 'christmas';
  if ((month === 12 && day === 31) || (month === 1 && day === 1)) return 'newyear';
  if (month === 11 && day === 11) return 'independence';
  // Maundy Thursday to Easter Monday.
  const easter = easterSunday(year);
  const today = new Date(year, month - 1, day).getTime();
  const from = new Date(year, easter.getMonth(), easter.getDate() - 3).getTime();
  const to = new Date(year, easter.getMonth(), easter.getDate() + 1).getTime();
  if (today >= from && today <= to) return 'easter';
  if (month === 12 || month <= 2) return 'winter';
  if (month <= 5) return 'spring';
  if (month <= 8) return 'summer';
  return 'autumn';
}
