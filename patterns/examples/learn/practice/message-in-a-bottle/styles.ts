/** The styles of the shore. */

export const stack = "display:grid;gap:0.875rem;min-width:0";
export const row = "display:flex;flex-wrap:wrap;align-items:center;gap:0.75rem";
export const quiet =
  "margin:0;font-size:0.9375rem;opacity:0.85;overflow-wrap:anywhere";
export const heading = "margin:0;font-size:1.125rem;font-weight:650";

/** A `cf-button` keeps its text on one line, and a name can be long. */
export const wrap = "white-space:normal;overflow-wrap:anywhere";

/** A sheet that was rolled up: lines in the text stay lines. */
export const letter =
  "margin:0;padding:1.5rem 1.25rem;border-top:3px double var(--cf-theme-color-accent);border-bottom:3px double var(--cf-theme-color-accent);background-color:var(--cf-theme-color-background);font-size:1.125rem;line-height:1.7;font-style:italic;white-space:pre-wrap;overflow-wrap:anywhere";
/** The whole page. The beach lies directly below the water. */
export const page =
  "display:grid;box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;overflow:hidden;border-radius:0 0 1.5rem 1.5rem";

export const sand =
  "display:grid;gap:2rem;min-width:0;padding:1.5rem 1.25rem 2.5rem;background-color:var(--cf-theme-color-accent-soft)";

/** A bottle that lies on the beach. */
export const glass =
  "display:grid;justify-items:center;gap:0.25rem;min-width:0;padding:0.75rem 0.5rem;border:none;border-radius:1rem;background-color:transparent;color:var(--cf-theme-color-text);font-family:var(--cf-theme-font-family);font-size:0.9375rem;overflow-wrap:anywhere;cursor:pointer";
