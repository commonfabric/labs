/** The food that a new page offers, and how urgent it is to eat something. */

/** Something that people buy again and again. */
export interface Usual {
  name: string;
  picture: string;

  /** How many days it usually keeps. */
  days: number;
}

export type StartingUsuals = [
  { name: "Milk"; picture: "🥛"; days: 7 },
  { name: "Spinach"; picture: "🥬"; days: 4 },
  { name: "Strawberries"; picture: "🍓"; days: 3 },
  { name: "Chicken"; picture: "🍗"; days: 2 },
  { name: "Fish"; picture: "🐟"; days: 1 },
  { name: "Leftovers"; picture: "🍲"; days: 3 },
  { name: "Avocado"; picture: "🥑"; days: 4 },
  { name: "Tomatoes"; picture: "🍅"; days: 6 },
  { name: "Cheese"; picture: "🧀"; days: 14 },
  { name: "Eggs"; picture: "🥚"; days: 21 },
];

export const HOUR = 3600;
export const DAY = 86400;

type Urgency = "over" | "today" | "soon" | "fine";

/** The state of food that has this many seconds left. */
export function urgencyOf(seconds: number): Urgency {
  if (seconds <= 0) return "over";
  if (seconds <= DAY) return "today";
  if (seconds <= 3 * DAY) return "soon";
  return "fine";
}

/** Such as "16 hours left" or "3 days left". */
export function timeLeft(seconds: number): string {
  if (seconds === 0) return "time is up";
  const distance = Math.abs(seconds);
  const inHours = distance < 2 * DAY;
  const count = Math.round(distance / (inHours ? HOUR : DAY));
  const unit = `${inHours ? "hour" : "day"}${count === 1 ? "" : "s"}`;
  return seconds < 0 ? `${count} ${unit} over` : `${count} ${unit} left`;
}

function color(seconds: number): string {
  switch (urgencyOf(seconds)) {
    case "over":
    case "today":
      return "var(--cf-theme-color-error)";
    case "soon":
      return "var(--cf-theme-color-warning)";
    case "fine":
      return "var(--cf-theme-color-success)";
  }
}

/**
 * A bar that is full on the first day and gets shorter. A bit of it stays when
 * the time is over, so that the color still shows.
 */
export function barStyle(seconds: number, days: number): string {
  const share = Math.max(0.04, Math.min(1, seconds / (days * DAY)));
  return `display:block;height:100%;border-radius:inherit;width:${
    share * 100
  }%;background-color:${color(seconds)}`;
}

export function dotStyle(seconds: number): string {
  return `width:0.75rem;height:0.75rem;border-radius:50%;background-color:${
    color(seconds)
  }`;
}

/** The advice at the top, for the food with the least time. */
export function advice(name: string, seconds: number): string {
  switch (urgencyOf(seconds)) {
    case "over":
      return `Look and smell first: ${name}`;
    case "today":
      return `Eat today: ${name}`;
    case "soon":
      return `Eat next: ${name}`;
    case "fine":
      return "Nothing is urgent";
  }
}
