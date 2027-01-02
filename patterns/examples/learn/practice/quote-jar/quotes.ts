/** The sentences of a new jar, and how the jar and its slips look. */

export interface Quote {
  text: string;

  /** Who said it, and where. Empty if nobody knows. */
  by: string;

  /** A slip that was taken out waits beside the jar until it is thrown away. */
  out: boolean;
}

export type StartingQuotes = [
  {
    text: "I am no bird; and no net ensnares me.";
    by: "Charlotte Brontë, Jane Eyre";
    out: false;
  },
  {
    text: "Soup is tea that believed in itself.";
    by: "Grandpa, every winter";
    out: false;
  },
  {
    text: "We are all in the gutter, but some of us are looking at the stars.";
    by: "Oscar Wilde, Lady Windermere’s Fan";
    out: false;
  },
  {
    text: "The only way to have a friend is to be one.";
    by: "Ralph Waldo Emerson, Friendship";
    out: false;
  },
  {
    text: "I’m not lost, I’m just not where you are.";
    by: "Mila, 5, in the supermarket";
    out: false;
  },
  {
    text: "I have measured out my life with coffee spoons.";
    by: "T. S. Eliot, Prufrock";
    out: false;
  },
  {
    text: "Hope is the thing with feathers.";
    by: "Emily Dickinson";
    out: false;
  },
];

/** Long sentences get smaller letters, so that the slip stays small. */
export function textStyle(text: string): string {
  const size = text.length < 50 ? 2 : text.length < 140 ? 1.5 : 1.125;
  return `margin:0;font-family:Georgia, serif;font-size:${size}rem;line-height:1.35;overflow-wrap:anywhere`;
}

/** The slip is light on a dark page too, so it has its own text color. */
export const slipStyle =
  "display:grid;gap:1rem;box-sizing:border-box;width:100%;padding:2rem 1.5rem;transform:rotate(-1.5deg);background-color:#fff7df;color:#3b2a1f;box-shadow:0 4px 14px #0003";

export const jarStyle =
  "display:grid;justify-items:center;gap:0.5rem;padding:0;border:0;background:transparent;color:inherit;font-family:inherit;font-size:1rem;cursor:pointer";

/** Slip number `n` lies in the jar, three to a layer, each turned a little. */
export function slipPlace(n: number): string {
  const column = n % 3;
  const layer = Math.floor(n / 3);
  const turn = (n * 47) % 60 - 30;
  return `translate(${46 + column * 34} ${178 - layer * 20}) rotate(${turn})`;
}

export function slipColor(n: number): string {
  switch (n % 4) {
    case 0:
      return "#f2b5a7";
    case 1:
      return "#ffe3a3";
    case 2:
      return "#b9d8c2";
    default:
      return "#c9c3e6";
  }
}

export const fieldStyle =
  "box-sizing:border-box;width:100%;padding:0.625rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface);color:inherit;font-size:1rem";

/** The colors of a cf-button, for the button that sends the form. */
export const submitStyle =
  "padding:0.5rem 0.5625rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:0.8125rem;font-weight:500;cursor:pointer";
