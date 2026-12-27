/** Colors of the wool and the styles that color a drawn round. */

/** The color of a yarn. */
export function ink(yarn: string): string {
  return yarn === "b" ? "#27476b" : yarn === "r" ? "#b5482b" : "#f4f0e6";
}

/** A color that reads well on top of a yarn. */
export function onYarn(yarn: string): string {
  return yarn === "w" ? "#16283d" : "#ffffff";
}

/** The shade between stitches of one yarn. */
function shade(yarn: string): string {
  return yarn === "b" ? "#16293f" : yarn === "r" ? "#702a15" : "#c3bcac";
}

/** The shade between the stitches of a round, which may mix two yarns. */
export function shadeOf(repeat: string): string {
  return repeat.includes("r")
    ? "#7d6d61"
    : repeat.includes("b") && repeat.includes("w")
    ? "#5d6a78"
    : shade(repeat.slice(0, 1));
}

/**
 * The eight colors of a round, seven letters each: those of the stitches that
 * lie zero to six stitches from the middle of a star, and the shade between
 * them. The motif mirrors around that stitch and starts again after twelve, so
 * seven colors describe a round of any length. A blank repeat gives a blank.
 */
export function paint(repeat: string): string {
  return repeat.trim() === ""
    ? " ".repeat(56)
    : `${repeat.slice(6)}${repeat.slice(0, 1)}`.split("").map(ink).join("") +
      shadeOf(repeat);
}

/** The colors of several rounds, given twelve letters for each. */
export function paintRows(rows: string): string {
  return rows.split("").map((_, i) =>
    i % 12 === 0 ? paint(rows.slice(i, i + 12)) : ""
  ).join("");
}
