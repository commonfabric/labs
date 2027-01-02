/** What is stored for a lent thing, and how its card looks. */

/** One thing that left the house. */
export interface Loan {
  what: string;

  /** Anybody, also a person who never opens this page. So it is a plain name. */
  to: string;

  /**
   * The day it left, as a date field writes it. It is a text, because a
   * starting row cannot hold a date.
   */
  since: string;

  /** The card stays in its place when the thing is back, and turns pale. */
  back: boolean;
}

/** The things that are away on a new page. */
export type StartingLoans = [
  {
    what: "Cordless drill, with the blue case";
    to: "Marek";
    since: "2026-10-03";
    back: false;
  },
  {
    what: "The Dispossessed";
    to: "Aunt Ruth";
    since: "2026-06-21";
    back: false;
  },
  {
    what: "Two-person tent";
    to: "Ines and João";
    since: "2026-12-27";
    back: false;
  },
  { what: "Cake tin"; to: "Mina next door"; since: "2026-12-12"; back: false },
  { what: "Bicycle pump"; to: "Marek"; since: "2026-11-15"; back: true },
];

/** After this many days it is fair to ask. */
const LONG = 60;

export function stampText(days: number): string {
  if (days === 0) return "today";
  return days === 1 ? "1 day" : `${days} days`;
}

/** The stamp of a thing that has been away for long is filled. */
export function stampStyle(days: number): string {
  const ink = days >= LONG
    ? "color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary)"
    : "color:var(--cf-theme-color-primary)";
  return `padding:0.25rem 0.625rem;border:2px solid var(--cf-theme-color-primary);border-radius:4px;transform:rotate(-5deg);font-family:var(--cf-theme-mono-font-family);font-weight:700;text-transform:uppercase;white-space:nowrap;${ink}`;
}

export function cardStyle(back: boolean): string {
  const look = back
    ? "opacity:0.7;border-top:6px solid var(--cf-theme-color-border)"
    : "border-top:6px solid var(--cf-theme-color-primary);box-shadow:0 2px 6px #0002";
  return `display:flex;flex-direction:column;gap:0.75rem;padding:1rem;border:1px solid var(--cf-theme-color-border);border-radius:4px;background-color:var(--cf-theme-color-surface);${look}`;
}

/** The stamp of the card and its button. */
export const lastLineStyle =
  "display:flex;align-items:center;justify-content:space-between;gap:0.5rem;min-height:2.25rem";

/** The ruled lines of the card. */
export const lineStyle =
  "display:grid;grid-template-columns:3.5rem minmax(0, 1fr);align-items:baseline;gap:0.5rem;padding-bottom:0.25rem;border-bottom:1px solid var(--cf-theme-color-border)";

/** The day on a card, which is a button or a field. */
export const dayStyle =
  "min-width:0;padding:0;border:0;background:transparent;color:inherit;font-family:inherit;font-size:1rem";

export const wrapStyle = "min-width:0;overflow-wrap:anywhere";
export const mutedStyle = "color:var(--cf-theme-color-text-muted)";

/** One half of the sentence "I lent … to …". On a phone each has its own line. */
export const partStyle =
  "flex:1 1 14rem;display:flex;align-items:baseline;gap:0.75rem";

/** The gap to fill in. */
export const gapStyle =
  "flex:1 1 9rem;min-width:0;padding:0.25rem;border:0;border-bottom:2px solid var(--cf-theme-color-primary);border-radius:0;background:transparent;color:inherit;font-size:1.125rem";

/** The colors of a cf-button, for the button that sends the form. */
export const submitStyle =
  "padding:0.5rem 0.5625rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:0.8125rem;font-weight:500;cursor:pointer";

/** Such as "Jun 24, 2027". */
export function dateText(day: string): string {
  const date = Temporal.PlainDate.from(day);
  const names = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ");
  return `${names[date.month - 1] ?? ""} ${date.day}, ${date.year}`;
}
