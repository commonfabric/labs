/** Months, written as six digits such as 198703. */

/** The month of a day that is counted from the start of 1970, in UTC. */
export function monthOf(utcDay: number): string {
  const text = new Date(utcDay * 86400000).toISOString();
  return text.slice(0, 4) + text.slice(5, 7);
}

/** The month that many months earlier. */
export function earlier(month: string, months: number): string {
  const count = Number(month.slice(0, 4)) * 12 + Number(month.slice(4, 6)) - 1 -
    months;
  const year = Math.floor(count / 12);
  return `${year}${`${count - year * 12 + 1}`.padStart(2, "0")}`;
}

/** Years, with the months as a fraction. */
export function yearsOf(month: string): number {
  return Number(month.slice(0, 4)) + (Number(month.slice(4, 6)) - 1) / 12;
}

export function monthName(month: string): string {
  const n = Number(month.slice(4, 6));
  return [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
  ].at(n - 1) ?? "";
}

/** Such as "March 1987". */
export function inWords(month: string): string {
  return month === "" ? "" : `${monthName(month)} ${month.slice(0, 4)}`;
}
