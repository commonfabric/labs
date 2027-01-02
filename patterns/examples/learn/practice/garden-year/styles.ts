/** The drawings of the garden bed and the look of the seed packets. */

import { type Crop, type Step } from "./crops.ts";

/** A week is 8 units wide in the drawing of a bed, and a year 416. */
const WEEK = 8;

/** The plant as a wedge that grows from the week in the soil to the harvest. */
export function growthPath(crop: Crop, late: number): string {
  const from = ((crop.plant ?? crop.sow) + late) * WEEK;
  const to = (crop.pick + late) * WEEK;
  return `M${from} 14 L${to} 5 L${to} 23Z`;
}

/** The harvest, as a bar. */
export function harvestPath(crop: Crop, late: number): string {
  const from = (crop.pick + late) * WEEK;
  const to = Math.max(crop.pickEnd * WEEK, from + 3 * WEEK);
  return `M${from} 5 H${to - 4} A4 4 0 0 1 ${to} 9 V19 A4 4 0 0 1 ${
    to - 4
  } 23 H${from}Z`;
}

/**
 * The time in pots as one line, up to the week of planting out, or a dash for
 * each week in which the crop can be sown outdoors.
 */
export function seedPath(crop: Crop, late: number): string {
  if (crop.plant !== undefined) {
    return `M${crop.sow * WEEK} 14 H${(crop.plant + late) * WEEK}`;
  }
  let path = "";
  for (let week = crop.sow; week < crop.sowEnd; week++) {
    path += `M${week * WEEK} 14 h4 `;
  }
  return path;
}

/** Seeds, a young plant or a basket, in a square of 48. */
export function picturePath(step: Step): string {
  switch (step) {
    case "sown":
      return "M14 20 a4 6 0 1 0 8 0 a4 6 0 1 0 -8 0Z M27 16 a4 6 0 1 0 8 0 a4 6 0 1 0 -8 0Z M21 34 a4 6 0 1 0 8 0 a4 6 0 1 0 -8 0Z";
    case "planted":
      return "M23 44 V25 C10 26 7 17 7 9 C18 8 24 14 24 21 C24 13 30 6 41 6 C41 16 36 23 25 23 V44Z";
    case "harvested":
      return "M7 22 H41 L37 43 H11Z M10 22 A14 14 0 0 1 38 22 H34 A10 10 0 0 0 14 22Z";
  }
}

export const packetsStyle =
  "display:grid;grid-template-columns:repeat(auto-fill, minmax(9.5rem, 1fr));align-items:start;gap:0.5rem";

export function packetStyle(color: string): string {
  return `display:flex;flex-direction:column;box-sizing:border-box;overflow:hidden;border:1px solid var(--cf-theme-color-border);border-top:18px solid ${color};border-radius:3px;background-color:var(--cf-theme-color-surface);box-shadow:0 2px 5px #0003`;
}

export function pictureStyle(color: string): string {
  return `display:grid;justify-items:center;padding:0.5rem;border-top:2px dashed #2c211666;background-color:${color}`;
}

export const packetTextStyle =
  "flex:1;display:flex;flex-direction:column;gap:0.25rem;padding:0.75rem;overflow-wrap:anywhere";

/** The soil has the same dark color in both schemes, so its text is light. */
export const soilStyle =
  "padding:0.75rem;border-radius:12px;background-color:#3a2b1e;color:#f6ead8";
export const bedStyle =
  "display:grid;grid-template-columns:6.25rem minmax(0, 1fr);align-items:center;width:100%;min-height:1.75rem;padding:0;border:0;border-radius:0;background-color:transparent;color:inherit;font-size:0.875rem;text-align:left;cursor:pointer";
export const detailStyle =
  "display:grid;gap:0.5rem;margin:0.25rem 0 0.5rem;padding:0.75rem;border-radius:6px;background-color:var(--cf-theme-color-surface);color:var(--cf-theme-color-text);font-size:0.875rem";

/** The name of a month above the beds, at its first day. */
export function monthStyle(days: number): string {
  return `position:absolute;left:${
    100 * days / 364
  }%;padding-left:2px;border-left:1px solid #f6ead866`;
}

export const mutedStyle = "color:var(--cf-theme-color-text-muted)";
export const choicesStyle =
  "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
export const numberStyle = "width:4.5rem;box-sizing:border-box";
export const submitStyle =
  "min-height:2.25rem;padding:0 1rem;border:none;border-radius:var(--cf-theme-border-radius);font-weight:600;cursor:pointer;background-color:var(--cf-theme-color-accent);color:var(--cf-theme-color-accent-foreground)";
