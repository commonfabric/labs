/** Chooses the drawing on the card of a recipe. */

/**
 * The outline of what a dish is cooked in, as the `d` of a `path` in a drawing
 * of 80 by 60. The words of the method decide which one it is.
 */
export function vesselFor(method: string): string {
  if (/\bpan\b|fry/i.test(method)) {
    // A frying pan.
    return "M6 30 H54 Q52 46 42 46 H18 Q8 46 6 30 Z M54 32 L78 26";
  }
  if (/simmer/i.test(method)) {
    // A pot with a lid and two handles.
    return "M14 26 H66 V46 Q66 54 58 54 H22 Q14 54 14 46 Z " +
      "M14 32 H6 M66 32 H74 M12 26 Q40 10 68 26 M40 14 V18";
  }
  if (/oven|roast|bake/i.test(method)) {
    // A roasting tin.
    return "M6 20 H74 L68 42 H12 Z M2 20 H6 M74 20 H78";
  }
  // A bowl.
  return "M8 20 H72 Q70 46 40 46 Q10 46 8 20 Z M28 46 H52";
}
