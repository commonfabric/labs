/** The look of the dashboard and of the two lanes below each service. */

/** The dashboard is dark in both schemes, so its text is light. */
export const dashboardStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);justify-items:center;gap:0.75rem;padding:1.25rem 1rem;border-radius:1.5rem 1.5rem 0.75rem 0.75rem;background-color:#14191f;color:#eef2f5;text-align:center;overflow-wrap:anywhere";

export function tabStyle(chosen: boolean): string {
  const look = chosen
    ? "background-color:#eef2f5;color:#14191f"
    : "background-color:transparent;color:#eef2f5";
  return `min-height:2.5rem;padding:0 1rem;border:1px solid #eef2f5;border-radius:1.25rem;font-size:0.9375rem;cursor:pointer;${look}`;
}

/** A digit of the odometer. */
export const digitStyle =
  "display:grid;place-items:center;width:1.75rem;height:2.5rem;border:1px solid #4a5560;border-radius:3px;background-color:#000000;font-family:var(--cf-theme-mono-font-family);font-size:1.625rem;font-weight:700";

/** One digit of a number, where `unit` is 1, 10, 100 and so on. */
export function digit(km: number, unit: number): number {
  return Math.floor(km / unit) % 10;
}

/** The needle points left when a service was just done, and right when due. */
export function needle(share: number): string {
  return `rotate(${Math.round(180 * share)} 100 100)`;
}

/**
 * The lane that decides is in the color of the page, or red when the service is
 * due. The other one is gray.
 */
export function laneStyle(
  share: number,
  decides: boolean,
  days: number,
): string {
  const color = !decides ? "text-muted" : days <= 0 ? "error" : "primary";
  return `width:${
    Math.round(100 * share)
  }%;height:100%;border-radius:inherit;background-color:var(--cf-theme-color-${color});opacity:${
    decides ? 1 : 0.5
  }`;
}

export const trackStyle =
  "height:0.5rem;border-radius:0.25rem;overflow:hidden;background-color:var(--cf-theme-color-border)";
export const lanesStyle =
  "display:grid;grid-template-columns:repeat(auto-fit, minmax(8rem, 1fr));gap:0.5rem 1rem;font-size:0.875rem";

export const serviceStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.5rem;padding:1rem 0;border-bottom:1px solid var(--cf-theme-color-border)";
export const rowStyle =
  "display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem";
export const fieldsStyle =
  "display:grid;grid-template-columns:repeat(auto-fit, minmax(9rem, 1fr));gap:0.75rem";
export const labelStyle =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";
export const wrapStyle = "min-width:0;overflow-wrap:anywhere";
export const mutedStyle = "color:var(--cf-theme-color-text-muted)";
