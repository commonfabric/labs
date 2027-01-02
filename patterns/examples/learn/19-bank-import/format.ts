/** Writes 115000 as "1,150.00" and leaves out the sign. */
export function money(cents: number): string {
  const total = Math.abs(cents);
  let whole = String(Math.floor(total / 100));
  let groups = "";
  while (whole.length > 3) {
    groups = `,${whole.slice(-3)}${groups}`;
    whole = whole.slice(0, -3);
  }
  return `${whole}${groups}.${String(total % 100).padStart(2, "0")}`;
}

/** Money that came in gets a plus. */
export function signed(spent: number): string {
  return spent < 0 ? `+${money(spent)}` : money(spent);
}

/** Writes "2026-12" as "December 2026". */
export function monthName(month: string): string {
  const names =
    "January February March April May June July August September October November December"
      .split(" ");
  return `${names[Number(month.slice(5, 7)) - 1] ?? ""} ${month.slice(0, 4)}`;
}

/** Writes "2026-12-05" as "Dec 5". */
export function shortDay(day: string): string {
  return `${monthName(day).slice(0, 3)} ${Number(day.slice(8))}`;
}

export function plural(count: number, one: string): string {
  return count === 1 ? `1 ${one}` : `${count} ${one}s`;
}
