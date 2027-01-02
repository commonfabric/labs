/** The styles of the hallway. */

export const page =
  "display:grid;gap:2rem;box-sizing:border-box;width:100%;max-width:46rem;margin:0 auto;padding:1.5rem 1rem 3rem";
export const stack = "display:grid;gap:0.75rem;min-width:0";
export const row = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
/** Text beside a button. It takes a line of its own if there is little room. */
export const said = "flex:1 1 12rem;min-width:0;overflow-wrap:anywhere";
export const heading = "margin:0;font-size:1.125rem;font-weight:650";
export const quiet =
  "margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted);overflow-wrap:anywhere";

/** A `cf-button` keeps its text on one line, and a rule can be long. */
export const wrap = "white-space:normal;overflow-wrap:anywhere;text-align:left";

/** The framed sheet on the wall. */
export const frame =
  "display:grid;gap:1.25rem;min-width:0;padding:2rem 1.5rem;border:0.75rem solid var(--cf-theme-color-accent);border-radius:0.25rem;background-color:var(--cf-theme-color-surface);text-align:center";
export const agreed =
  "display:grid;gap:0.25rem;justify-items:center;padding:1rem 0 0;border-top:1px solid var(--cf-theme-color-border)";
export const agreedText =
  "margin:0;font-size:1.375rem;line-height:1.35;font-weight:600;overflow-wrap:anywhere;min-width:0;max-width:100%";

/** Notes of paper, each held by a strip of tape. */
export const table =
  "display:grid;grid-template-columns:repeat(auto-fill,minmax(17rem,1fr));align-items:start;gap:1.75rem 1.25rem;padding-top:0.5rem";
export const slip =
  "display:grid;gap:0.75rem;min-width:0;padding:0 1.125rem 1rem;border:1px solid var(--cf-theme-color-border);border-radius:0.125rem;background-color:var(--cf-theme-color-surface);box-shadow:0 2px 6px rgba(0,0,0,0.18)";
export const tape =
  "justify-self:center;width:5rem;height:1.25rem;margin-top:-0.625rem;transform:rotate(-3deg);background-color:var(--cf-theme-color-accent);opacity:0.35";
export const slipText =
  "margin:0;font-size:1.0625rem;font-weight:600;overflow-wrap:anywhere";

/** The board with a hook for each key. */
export const board =
  "display:flex;flex-wrap:wrap;align-items:flex-start;gap:1rem 1.5rem;padding:0 1rem;border-top:0.5rem solid var(--cf-theme-color-accent)";
export const hook =
  "display:grid;justify-items:center;max-width:9rem;min-width:0;text-align:center;overflow-wrap:anywhere";
