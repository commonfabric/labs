/** The look of the three meters, of their drums and of the page. */

import type { Kind } from "./meter.ts";

/** The colors of a kind, which the chart and the tabs use too. */
export function tint(kind: Kind): string {
  switch (kind) {
    case "Electricity":
      return "#d99414";
    case "Gas":
      return "#d4603a";
    case "Water":
      return "#2f8fc4";
  }
}

/** The case of the meter. It looks the same in light and in dark mode. */
export function caseStyle(kind: Kind): string {
  const look = kind === "Electricity"
    ? "background-color:#2b2e33;color:#f0f0ec;border:1px solid #565b63;border-radius:1.5rem 1.5rem 0.5rem 0.5rem"
    : kind === "Gas"
    ? "background-color:#d3d6d2;color:#22272b;border:1px solid #9ba19c;border-radius:0.75rem"
    : "background-color:#f4f7f8;color:#1c2a33;border:0.75rem solid #2f6f9c;border-radius:2.5rem";
  return `display:grid;grid-template-columns:minmax(0, 1fr);justify-items:center;gap:0.75rem;padding:1rem 0.75rem;text-align:center;${look}`;
}

export const DRUMS =
  "display:flex;justify-content:center;gap:2px;width:100%;box-sizing:border-box;padding:0.375rem;border-radius:0.375rem;background-color:#0b0c0e;color:#ffffff";

/** One column has the digit of the last time and the drum below it. */
export const COLUMN =
  "flex:0 1 2.25rem;min-width:0;display:grid;justify-items:center;gap:0.25rem;font-family:var(--cf-theme-mono-font-family);font-variant-numeric:tabular-nums";

/** The first digit that differs from the last time begins the brighter ones. */
export function drumStyle(red: boolean, bright: boolean): string {
  return `display:grid;place-items:center;width:100%;height:2.75rem;border-radius:3px;font-size:1.625rem;font-weight:700;background-color:${
    red ? "#a8211c" : "#24272b"
  };color:${bright ? "#ffffff" : red ? "#f0b9b5" : "#9da3ab"}`;
}

export const SURPLUS =
  "display:grid;place-items:center;align-self:end;height:2.75rem;padding:0 0.375rem;border:2px dashed #ffb02e;box-sizing:border-box;border-radius:3px;color:#ffb02e;font-size:1.625rem;font-weight:700;font-family:var(--cf-theme-mono-font-family)";

export function tabStyle(kind: Kind, chosen: boolean): string {
  const frame = chosen ? tint(kind) : "var(--cf-theme-color-border)";
  return `flex:1 1 6rem;min-width:0;display:flex;flex-direction:column;gap:0.125rem;padding:0.625rem 0.75rem;border:1px solid ${frame};border-bottom:5px solid ${frame};border-radius:0.5rem;background-color:transparent;color:inherit;font-family:inherit;font-size:0.9375rem;text-align:left;cursor:pointer;overflow-wrap:anywhere`;
}

/** What the page says about the number that somebody types. */
export function verdictStyle(
  kind: "empty" | "wrong" | "odd" | "good",
): string {
  const color = kind === "wrong"
    ? "error"
    : kind === "odd"
    ? "warning"
    : kind === "good"
    ? "success"
    : "border";
  return `margin:0;min-height:3rem;padding-left:0.75rem;border-left:4px solid var(--cf-theme-color-${color})`;
}

export const PAGE =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:66rem;margin:0 auto;padding:1.25rem 1rem 3rem;overflow-wrap:anywhere";
export const STACK =
  "min-width:0;display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem";
export const MUTED = "color:var(--cf-theme-color-text-muted)";
export const SMALL = "font-size:0.875rem";
export const LABEL = "display:grid;gap:0.25rem;font-size:0.875rem;min-width:0";
export const FIELD =
  "box-sizing:border-box;width:100%;min-width:0;height:2.5rem;background-color:var(--cf-theme-color-background);font-size:1rem";
export const FIELDS =
  "display:grid;grid-template-columns:repeat(auto-fit, minmax(8.5rem, 1fr));align-items:end;gap:0.75rem";
/** A reading in the list. The form shows the bold one. */
export function rowStyle(shown: boolean): string {
  return `display:flex;flex-wrap:wrap;align-items:center;gap:0 0.5rem;width:100%;min-height:2.75rem;padding:0.25rem 0;border:0;border-bottom:1px solid var(--cf-theme-color-border);border-radius:0;background-color:transparent;color:inherit;font-family:inherit;font-size:0.9375rem;font-weight:${
    shown ? 700 : 400
  };text-align:left;cursor:pointer;font-variant-numeric:tabular-nums`;
}
