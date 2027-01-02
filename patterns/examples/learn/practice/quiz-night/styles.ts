/** The styles of the page. */

export const column = "display:grid;gap:0.75rem";
export const heading = "margin:0;font-size:1.125rem";
export const quiet =
  "margin:0;color:var(--cf-theme-color-text-muted);font-size:0.875rem";

/** The panel with the question. */
export const stage =
  "display:grid;gap:1rem;padding:1.5rem;border-radius:1.25rem;background-color:var(--cf-theme-color-accent-soft)";

export const cards =
  "display:grid;grid-template-columns:repeat(auto-fill,minmax(8.5rem,1fr));gap:0.75rem";

/** A player's card. It is filled once the answer is in. */
export function card(done: boolean): string {
  const line = done ? "solid" : "dashed";
  const edge = done ? "primary" : "border";
  const fill = done ? "accent-soft" : "surface";
  return `display:flex;flex-direction:column;align-items:center;gap:0.25rem;padding:1rem 0.5rem;text-align:center;border:2px ${line} var(--cf-theme-color-${edge});border-radius:1rem;background-color:var(--cf-theme-color-${fill})`;
}

/** One answer: the name and the number, and below them the scale. */
export const track =
  "display:grid;grid-template-columns:minmax(0,1fr) auto;gap:0.25rem 1rem;align-items:end";
export const rail =
  "grid-column:1 / -1;position:relative;height:1.5rem;border-radius:999px;background-color:var(--cf-theme-color-accent-soft)";

/** Where a mark of 1rem begins, so that it ends with the track at 100 percent. */
function begin(place: number): string {
  return `${place}% - ${Math.round(place * 10) / 1000}rem`;
}

/** The mark of an answer on its track, from 0 to 100 percent. */
export function dot(place: number): string {
  return `position:absolute;top:0.25rem;left:calc(${
    begin(place)
  });width:1rem;height:1rem;border-radius:50%;background-color:var(--cf-theme-color-primary)`;
}

/** The right number, a line through the tracks of all answers. */
export function goal(place: number): string {
  return `position:absolute;top:-0.25rem;bottom:-0.25rem;left:calc(${
    begin(place)
  } + 0.4375rem);width:2px;background-color:var(--cf-theme-color-text)`;
}
