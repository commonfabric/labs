/** Display values shared by the roster, ballot, and visit log. */

/** Keeps development profile identifiers from stretching the cards. */
export function displayName(name: string): string {
  return name.startsWith("did:peer:3") ? "…" + name.slice(-6) : name;
}

/** Uses initials for names and a suffix for development profiles. */
export function initials(name: string): string {
  return name.startsWith("did:peer:3")
    ? name.slice(-2)
    : name.slice(0, 2).toUpperCase();
}

/** Rounds a share of the votes cast on a single option. */
export function percent(n: number, total: number): number {
  return total === 0 ? 0 : Math.round(100 * n / total);
}

/** Chooses a thumbnail for an option without stored art. */
export function dish(title: string): string {
  const name = title.toLowerCase();
  if (name.includes("pizza")) return "🍕";
  if (name.includes("sushi")) return "🍣";
  if (name.includes("taco")) return "🌮";
  if (name.includes("salad")) return "🥗";
  if (name.includes("burger")) return "🍔";
  if (name.includes("curry")) return "🍛";
  if (name.includes("noodle") || name.includes("ramen")) return "🍜";
  return "🍽️";
}

/** Formats a UTC epoch day using March-based Gregorian years. */
export function calendar(day: number): string {
  const days = day + 719468;
  const era = Math.floor(days / 146097);
  const d = days - era * 146097;
  const adjusted = d - Math.floor(d / 1460) + Math.floor(d / 36524) -
    Math.floor(d / 146096);
  const y = Math.floor(adjusted / 365);
  const ordinal = d - (365 * y + Math.floor(y / 4) - Math.floor(y / 100));
  const m = Math.floor((5 * ordinal + 2) / 153);
  const date = ordinal - Math.floor((153 * m + 2) / 5) + 1;
  const month = m < 10 ? m + 3 : m - 9;
  const year = era * 400 + y + (month < 3 ? 1 : 0);
  return year.toString() + "-" + month.toString().padStart(2, "0") + "-" +
    date.toString().padStart(2, "0");
}

/** Keeps fractional shares visible even when the label rounds to zero. */
export function share(n: number, total: number): string {
  return total === 0 ? "0%" : (100 * n / total).toString() + "%";
}

/** Uses a consistent target size across all three rating buttons. */
export function voteButton(
  selected: boolean,
  color: "green" | "yellow" | "red",
): string {
  const base =
    "display:flex;align-items:center;justify-content:center;width:40px;height:40px;border-radius:12px;border-style:solid;border-width:2px;";
  if (!selected) {
    return base + "background-color:white;border-color:#cbd9cf";
  }
  if (color === "green") {
    return base + "background-color:#dbf4e6;border-color:#278658";
  }
  if (color === "yellow") {
    return base + "background-color:#fff2c8;border-color:#b88313";
  }
  return base + "background-color:#ffe2dc;border-color:#b8413a";
}
