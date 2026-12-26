/** Days are counted from 1 January 1970, as `utcDay` counts them. */

/** 15 March 2027. */
export const DEADLINE = 20892;

/** For example "today" or "3 days ago". */
export function ago(day: number, today: number): string {
  const days = today - day;
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  return days < 14 ? `${days} days ago` : `${Math.floor(days / 7)} weeks ago`;
}

/** For example "82 days left". */
export function left(today: number): string {
  const days = DEADLINE - today;
  if (days < 0) return "The day has passed";
  if (days === 0) return "Today is the last day";
  return days === 1 ? "1 day left" : `${days} days left`;
}
