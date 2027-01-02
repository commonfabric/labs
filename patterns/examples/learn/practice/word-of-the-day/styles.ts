/** The look of the stairs and of the letters on them. */

import type { Mark } from "./marks.ts";

export const mutedStyle =
  "margin:0;color:var(--cf-theme-color-text-muted);overflow-wrap:anywhere";

/** The word, or what is known of it. */
export const bigStyle =
  "margin:0.25rem 0 0.5rem;font-size:2.25rem;line-height:1.2;font-weight:700;letter-spacing:0.2em;color:var(--cf-theme-color-primary)";

/**
 * The ground below the steps above. It moves each step further to the right.
 * Five letters are 15rem wide, and the six steps share the room beside them, so
 * the stairs fit on a small phone too.
 */
export function groundStyle(step: number): string {
  return `flex:none;width:calc((100% - 15rem) * ${
    step / 5
  });background-color:var(--cf-theme-color-primary-subtle)`;
}

/** `now` is true for the step that waits for a guess. */
export function stepStyle(now: boolean): string {
  const edge = now
    ? "var(--cf-theme-color-primary)"
    : "var(--cf-theme-color-border)";
  return `display:flex;gap:0.25rem;padding:0.375rem 0 0.375rem 0.25rem;border-bottom:3px solid ${edge}`;
}

/**
 * The three marks differ in their shape too, for people who do not see the
 * color: a full circle, a ring, and a letter without either.
 */
function look(mark: Mark | undefined, size: number): string {
  const base =
    `flex:none;display:grid;place-items:center;box-sizing:border-box;width:${size}rem;height:${size}rem;border-radius:50%;font-size:${
      size / 2
    }rem`;
  switch (mark) {
    case "in place":
      return `${base};font-weight:700;color:var(--cf-theme-color-primary-foreground);background-color:var(--cf-theme-color-primary)`;
    case "elsewhere":
      return `${base};font-weight:700;border:3px solid var(--cf-theme-color-primary)`;
    case "absent":
      return `${base};color:var(--cf-theme-color-text-muted);text-decoration:line-through`;
    default:
      return `${base};color:var(--cf-theme-color-border)`;
  }
}

export function letterStyle(mark: Mark | undefined): string {
  return look(mark, 2.75);
}

/** A smaller letter, for the explanation of the marks. */
export function keyStyle(mark: Mark): string {
  return look(mark, 2);
}
