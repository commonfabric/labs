/** Reads and writes weights, and draws them as a curve. */

/** What the curve needs of a weight. */
type Point = { day: string; grams: number };

/** Reads "4.35", "4,35" and "4.35 kg" as grams. Anything else is `undefined`. */
export function gramsIn(text: string): number | undefined {
  const typed = text.toLowerCase().replace("kg", "").replace(",", ".").trim();
  if (typed.match(/^\d{1,2}(\.\d{1,3})?$/) === null) return undefined;
  const grams = Math.round(Number(typed) * 1000);
  // A kitten weighs about 100 g. No cat weighs 25 kg.
  return grams < 50 || grams > 25000 ? undefined : grams;
}

/** Such as "4.35 kg". */
export function kg(grams: number): string {
  return `${Number((grams / 1000).toFixed(2))} kg`;
}

/** Such as "0.2 kg more than on January 2, 2027", or "" for a first weight. */
export function change(grams: number, before: number, day: string): string {
  const more = grams - before;
  // The page shows steps of 10 g, so a smaller change would read "0 kg more".
  if (Math.abs(more) < 10) return `the same as on ${day}`;
  return `${kg(Math.abs(more))} ${more > 0 ? "more" : "less"} than on ${day}`;
}

/** The weights that the lower and the upper edge of the chart stand for. */
export interface Scale {
  low: number;
  high: number;
}

/** Full steps of 200 g, so the line in the middle has a round number too. */
export function scaleOf(points: readonly Point[]): Scale {
  let low = Infinity;
  let high = 0;
  for (const { grams } of points) {
    low = Math.min(low, grams);
    high = Math.max(high, grams);
  }
  if (high === 0) return { low: 0, high: 200 };
  const bottom = Math.floor(low / 200) * 200;
  const top = Math.ceil(high / 200) * 200;
  return { low: bottom, high: top === bottom ? bottom + 200 : top };
}

/**
 * The curve as a path in a drawing of 300 by 100. With `dots` it has a line of
 * no length at each weight, and the round ends of a thick line make that a dot.
 * The points are in the order of their days.
 */
export function curve(points: readonly Point[], dots: boolean): string {
  const first = points[0];
  const last = points[points.length - 1];
  // A path has to begin with M. This one draws nothing.
  if (first === undefined || last === undefined) return "M0 0";
  const { low, high } = scaleOf(points);
  const start = Temporal.PlainDate.from(first.day);
  const days = start.until(Temporal.PlainDate.from(last.day)).days;
  let path = "";
  for (const { day, grams } of points) {
    const at = start.until(Temporal.PlainDate.from(day)).days;
    const x = days === 0 ? 150 : Math.round(at / days * 2880) / 10 + 6;
    const y = Math.round((high - grams) / (high - low) * 1000) / 10;
    path += `${dots || path === "" ? "M" : "L"}${x} ${y}${dots ? "h0" : ""}`;
  }
  return path;
}

/** A year of a kitten that grows up. It ends today. */
export function exampleWeights(today: string): Point[] {
  const end = Temporal.PlainDate.from(today);
  const points: Point[] = [];
  const grams = [1150, 1900, 2600, 3150, 3500, 3750, 3900, 4000, 4050, 4120];
  let ago = 270;
  for (const weight of grams) {
    points.push({ day: end.subtract({ days: ago }).toString(), grams: weight });
    ago -= 30;
  }
  return points;
}
