/** The styles of the page: blue house signs, and windows that light up. */

export const page =
  "display:grid;gap:1.75rem;width:100%;max-width:60rem;margin:0 auto;padding:1.25rem 1rem 3rem;box-sizing:border-box";
export const stack = "display:grid;gap:0.75rem;min-width:0";
export const row = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
export const quiet =
  "margin:0;color:var(--cf-theme-color-text-muted);font-size:0.875rem;overflow-wrap:anywhere";
export const heading = "margin:0;font-size:1.125rem";

/** A `cf-button` keeps its text on one line, and a name can be long. */
export const wrap = "white-space:normal;overflow-wrap:anywhere";

export const sheet =
  "display:grid;gap:1rem;min-width:0;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;background-color:var(--cf-theme-color-surface)";
export const halves =
  "display:grid;grid-template-columns:repeat(auto-fit,minmax(13.5rem,1fr));gap:1.25rem;align-items:start";
export const original =
  "margin:0;padding:0.875rem;max-height:20rem;overflow-y:auto;white-space:pre-wrap;overflow-wrap:anywhere;font-family:inherit;font-size:0.875rem;line-height:1.5;border-left:3px solid var(--cf-theme-color-accent);background-color:var(--cf-theme-color-background)";
export const label = "display:grid;gap:0.25rem;font-size:0.875rem";

export const street =
  "display:grid;grid-template-columns:repeat(auto-fill,minmax(17rem,1fr));gap:1.5rem;align-items:start";

/** A house. Its roof has the color of the theme while the viewer has to rate. */
export function house(waits: boolean): string {
  return `display:grid;gap:0.875rem;min-width:0;padding:1rem;border:1px solid var(--cf-theme-color-border);border-top:10px solid var(--cf-theme-color-${
    waits ? "primary" : "border"
  });border-radius:0.25rem;background-color:var(--cf-theme-color-surface)`;
}

/** An enamel sign. It is blue and white in the dark too. */
export const sign =
  "margin:0;padding:0.5rem 0.75rem;border:2px solid #ffffff;border-radius:0.375rem;background-color:#1c4587;color:#ffffff;box-shadow:0 0 0 2px #1c4587;font-size:1.125rem;line-height:1.3;font-weight:650;overflow-wrap:anywhere";

export const points =
  "display:grid;grid-template-columns:1rem 1fr;gap:0.375rem;font-size:0.9375rem;overflow-wrap:anywhere";

/** The plus or the minus in front of a point. */
export function mark(good: boolean): string {
  return `text-align:center;color:var(--cf-theme-color-${
    good ? "success" : "error"
  })`;
}

/** A name beside a doorbell. */
export const bell =
  "display:flex;justify-content:space-between;align-items:center;gap:0.75rem;min-width:0;padding:0.25rem 0;border-bottom:1px solid var(--cf-theme-color-border);font-size:0.9375rem";

/** One of five windows on which a person presses. Light is on up to `stars`. */
export function pane(lit: boolean): string {
  return `flex:1;min-height:2.75rem;border:2px solid var(--cf-theme-color-text);border-radius:0.125rem;font-family:inherit;font-size:1rem;font-weight:650;cursor:pointer;color:${
    lit ? "#2b2000" : "var(--cf-theme-color-text)"
  };background-color:${lit ? "#ffcf4a" : "transparent"}`;
}

/** The same window in small, to look at. */
export function small(lit: boolean): string {
  return `display:inline-block;width:0.75rem;height:1rem;border:1px solid var(--cf-theme-color-text);background-color:${
    lit ? "#ffcf4a" : "transparent"
  }`;
}
