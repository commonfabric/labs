/** The colors of the cat in the drawing. */

export type Fur = "ginger" | "gray" | "black" | "white";

/** A `select` sends any text. */
export function asFur(text: string): Fur {
  if (text === "gray") return "gray";
  if (text === "black") return "black";
  return text === "white" ? "white" : "ginger";
}

export function coat(fur: Fur): string {
  switch (fur) {
    case "ginger":
      return "#e39246";
    case "gray":
      return "#8f99a6";
    case "black":
      return "#3b3a44";
    case "white":
      return "#f4efe6";
  }
}

/** For the stripes and the lines. */
export function stripes(fur: Fur): string {
  switch (fur) {
    case "ginger":
      return "#b9652a";
    case "gray":
      return "#626c7a";
    case "black":
      return "#1f1e26";
    case "white":
      return "#cfc4b2";
  }
}

/** For the chest, the paws and the mouth. */
export function chest(fur: Fur): string {
  switch (fur) {
    case "ginger":
      return "#fbe6cb";
    case "gray":
      return "#dfe4ea";
    case "black":
      return "#6b6977";
    case "white":
      return "#ffffff";
  }
}
