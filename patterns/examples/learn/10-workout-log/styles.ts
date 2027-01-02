/** The look of the exercise cards, the chart and the controls. */

/** The record is as high as the chart. The other bars are in proportion. */
export function barStyle(kg: number, best: number): string {
  const height = Math.round(150 * kg / Math.max(1, best));
  return `width:100%;height:${height}px;border-radius:6px 6px 0 0;background-color:var(--cf-theme-color-primary);opacity:${
    kg === best ? 1 : 0.45
  }`;
}

export const columnStyle =
  "flex:1;min-width:0;max-width:4.25rem;display:grid;justify-items:center;gap:0.25rem;font-size:0.875rem";
export const mutedStyle = "margin:0;color:var(--cf-theme-color-text-muted)";
export const stepStyle =
  "width:2.75rem;height:2.75rem;padding:0;border:1px solid var(--cf-theme-color-border);border-radius:50%;font-size:1.25rem;cursor:pointer;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-surface)";
export const nameStyle =
  "flex:1;min-width:0;padding:0.25rem 0;border:0;border-bottom:1px solid var(--cf-theme-color-border);border-radius:0;background:transparent;color:inherit;font-size:1.25rem;font-weight:600";
export const stepsStyle = "display:flex;align-items:center;gap:0.5rem";
export const amountStyle = "min-width:5.5rem;font-size:1.25rem;font-weight:600";

export function cardStyle(chosen: boolean): string {
  const edge = chosen ? "primary" : "border";
  const fill = chosen ? "primary-soft" : "surface";
  return `display:flex;flex-direction:column;gap:0.25rem;padding:0.75rem 1rem;text-align:left;cursor:pointer;border:1px solid var(--cf-theme-color-${edge});border-radius:12px;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-${fill})`;
}
