/** The styles of the page. */

export const column = "display:grid;gap:0.5rem";
export const row = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
export const quiet =
  "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
export const face =
  "width:2.75rem;height:2.75rem;border-radius:50%;object-fit:cover";

/** The card of a film. The border shows the viewer's own vote. */
export function ticket(mine: boolean): string {
  return `display:flex;align-items:start;gap:1rem;padding:1rem;border-width:2px;border-style:solid;border-radius:0.75rem;background-color:var(--cf-theme-color-surface);border-color:var(--cf-theme-color-${
    mine ? "primary" : "border"
  })`;
}
