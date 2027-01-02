/** The looks of a small newspaper. */

export const paperStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1.75rem;box-sizing:border-box;width:100%;max-width:60rem;margin:0 auto;padding:1.5rem 1rem 3rem";

export const mutedStyle = "margin:0;color:var(--cf-theme-color-text-muted)";

export const rowStyle =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";

export const headlineStyle =
  "margin:0;min-width:0;font-family:Georgia, serif;font-size:1.375rem;line-height:1.25;overflow-wrap:anywhere";

/** The summary stands under the headline, as in a newspaper. */
export const deckStyle =
  "margin:0 0 0.25rem;font-family:Georgia, serif;font-size:1.0625rem;line-height:1.5;overflow-wrap:anywhere";

export const quoteStyle =
  "margin:0;color:var(--cf-theme-color-text-muted);white-space:pre-wrap;overflow-wrap:anywhere";

/** A `cf-button` does not submit a form around it, so the form has its own. */
export function buttonStyle(main: boolean): string {
  const look = main
    ? "background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)"
    : "background-color:transparent;color:var(--cf-theme-color-primary)";
  return `padding:0.5rem 1rem;border:1px solid var(--cf-theme-color-primary);border-radius:var(--cf-theme-border-radius);font-family:inherit;font-size:0.9375rem;font-weight:600;cursor:pointer;${look}`;
}

/** The open article takes the whole width of the paper. */
export function articleStyle(open: boolean): string {
  return "display:flex;flex-direction:column;gap:0.75rem;min-width:0;padding-top:0.75rem;border-top:2px solid var(--cf-theme-color-primary)" +
    (open ? ";grid-column:1 / -1" : "");
}

/**
 * Keeps the words of a stranger in a frame that scrolls. They cannot push the
 * rest of the page away or look like a part of it.
 */
export const strangeStyle =
  "max-height:24rem;overflow:auto;padding:1rem;border:1px solid var(--cf-theme-color-border);border-left:6px solid var(--cf-theme-color-text-muted);background-color:var(--cf-theme-color-surface);font-family:Georgia, serif;line-height:1.6;white-space:pre-wrap;overflow-wrap:anywhere";
