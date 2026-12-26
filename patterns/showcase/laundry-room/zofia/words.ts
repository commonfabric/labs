/** The Polish words for days and times. Day 4 was a Monday. */

export type Part = "morning" | "midday" | "afternoon" | "evening";

export function weekday(day: number): string {
  return [
    "poniedziałek",
    "wtorek",
    "środa",
    "czwartek",
    "piątek",
    "sobota",
    "niedziela",
  ].at((day + 3) % 7) ?? "";
}

/** Names a day the way a person would say it today. */
export function dayName(day: number, today: number): string {
  return day === today ? "dzisiaj" : day === today + 1 ? "jutro" : weekday(day);
}

/** Formats a day as "22 grudnia". */
export function date(day: number): string {
  const iso = new Date(day * 86400000).toISOString();
  const month = [
    "stycznia",
    "lutego",
    "marca",
    "kwietnia",
    "maja",
    "czerwca",
    "lipca",
    "sierpnia",
    "września",
    "października",
    "listopada",
    "grudnia",
  ].at(Number(iso.slice(5, 7)) - 1) ?? "";
  return `${Number(iso.slice(8, 10))} ${month}`;
}

export function partName(part: Part): string {
  return part === "morning"
    ? "rano"
    : part === "midday"
    ? "w południe"
    : part === "afternoon"
    ? "po południu"
    : "wieczorem";
}
