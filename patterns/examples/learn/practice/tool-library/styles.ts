/** The styles of the page. */

export const column =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem";
export const quiet =
  "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
export const wrap = "min-width:0;overflow-wrap:anywhere";
export const heading = "margin:0;font-size:1.125rem";

/** The boards touch each other, so that they look like one wall. */
export const wall =
  "display:grid;grid-template-columns:repeat(auto-fill, minmax(10.25rem, 1fr));border-top:1px solid var(--cf-theme-color-border);border-left:1px solid var(--cf-theme-color-border)";
export const board =
  "display:flex;flex-direction:column;gap:0.25rem;padding:0.75rem;border-right:1px solid var(--cf-theme-color-border);border-bottom:1px solid var(--cf-theme-color-border);background-color:var(--cf-theme-color-surface)";

/** Has room for a short line, so the boards stay in place when somebody joins it. */
export const loanText =
  "display:flex;flex-direction:column;gap:0.25rem;min-height:5rem";

/**
 * The line of buttons below a tool. "Borrow" is on the left and "It is back" on
 * the right, so the second press of a double click does not undo the first.
 */
export const buttons =
  "display:flex;flex-wrap:wrap;justify-content:space-between;align-items:end;gap:0.5rem;flex:1;min-height:2.75rem";

/** The time that a loan has left. It stands out when the tool is late. */
export function dueStyle(late: boolean): string {
  const look = late
    ? "padding:0 0.5rem;border-radius:0.25rem;color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary)"
    : "color:var(--cf-theme-color-text)";
  return `align-self:flex-start;${look}`;
}

export const ownRow =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;padding:0.75rem 0;border-bottom:1px solid var(--cf-theme-color-border)";
export const spread =
  "display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:0.5rem";
export const daysStyle =
  "width:3.5rem;padding:0.25rem;border:1px solid var(--cf-theme-color-border);border-radius:0.25rem;background:transparent;color:inherit;font-family:inherit;font-size:1rem;text-align:center";
