/** Line colors, and the color of what is printed on them. */

export type Color =
  | "red"
  | "blue"
  | "yellow"
  | "orange"
  | "teal"
  | "purple"
  | "slate"
  | "green"
  | "pink"
  | "brown";

/** Every color, in the order in which new lines take them. */
export function palette(): Color[] {
  return [
    "red",
    "blue",
    "green",
    "orange",
    "teal",
    "purple",
    "pink",
    "yellow",
    "brown",
    "slate",
  ];
}

const STRONG =
  "red#d7263d blue#0b5fb4 green#4e9a2e orange#ee6a12 teal#00897b purple#7a3e9d pink#e0559a yellow#f5b800 brown#8a5a33 slate#5a6b7b";

const PALE =
  "red#f5d5d9 blue#cfe0f1 green#dcebd6 orange#fadfcc teal#cfe7e4 purple#e4d9ec pink#f9deeb yellow#fbedc3 brown#e8ddd3 slate#dce1e6";

function shade(shades: string, color: string): string {
  const at = shades.indexOf(`${color}#`) + color.length;
  return shades.slice(at, at + 7);
}

/** A line at full strength. */
export function strong(color: string): string {
  return shade(STRONG, color);
}

/** The same line while another one is chosen, or where it is not built yet. */
export function pale(color: string): string {
  return shade(PALE, color);
}

/** A number printed on the line. */
export function onStrong(color: string): string {
  return color === "yellow" ? "#14213d" : "#ffffff";
}

/** The color with that name, and slate for any other text. */
export function colorNamed(name: string): Color {
  return palette().find((color) => color === name) ?? "slate";
}
