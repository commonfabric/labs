/**
 * Crayon drawings without a canvas. A drawing is a list of round dots on a
 * paper of 200 by 200 units. A layer writes some of them as one CSS shadow
 * list, so that a single round element shows them all at any size.
 */

/** One dab of crayon. The dot is `4 + 2 * spread` units wide. */
export interface Dot {
  x: number;
  y: number;
  /** A CSS color of the form `#rgb`. */
  ink: string;
  spread: number;
}

/** The side of the paper in units. */
export const PAPER = 200;

/** The number of layers that a stored drawing has room for. */
export const LAYERS = 8;

/** The page refuses a style value longer than 4,096 characters. */
const LONGEST_LAYER = 3990;

/** The width of a dot in units. */
export function width(spread: number): number {
  return 4 + 2 * spread;
}

/** The distance between two dots at which a line still looks closed. */
export function spacing(spread: number): number {
  return width(spread) * 0.55;
}

/** Rounds a coordinate and keeps the dot on the paper. */
export function onPaper(value: number): number {
  return Math.round(Math.max(2, Math.min(PAPER - 2, value)));
}

/**
 * Writes dots as their most frequent color followed by one shadow per dot.
 * Only dots of another color state theirs. Browsers paint the first shadow on
 * top, so the newest dot comes first.
 */
export function writeLayer(dots: readonly Dot[]): string {
  const counts = new Map<string, number>();
  for (const { ink } of dots) counts.set(ink, (counts.get(ink) ?? 0) + 1);
  const [main] = [...counts].reduce((a, b) => b[1] > a[1] ? b : a);
  return main +
    dots.toReversed().map(({ x, y, ink, spread }) =>
      `${x}em ${y}em${spread === 0 ? "" : ` 0 ${spread}em`}${
        ink === main ? "" : ` ${ink}`
      }`
    ).join(",");
}

/** Reads the dots of a layer back, oldest first. */
export function readLayer(layer: string): Dot[] {
  if (layer === "") return [];
  const main = layer.slice(0, 4);
  return layer.slice(4).split(",").map((shadow) => {
    const [x, y, ...rest] = shadow.split(" ");
    const last = rest.at(-1);
    return {
      x: parseInt(x),
      y: parseInt(y),
      ink: last?.startsWith("#") ? last : main,
      spread: rest.length > 1 ? parseFloat(rest[1]) : 0,
    };
  }).reverse();
}

/** Splits a drawing into as few layers as the longest style value allows. */
export function writeLayers(dots: readonly Dot[]): string[] {
  const layers: string[] = [];
  let from = 0;
  while (from < dots.length) {
    // A shadow takes at least nine characters.
    let low = from + 1;
    let high = Math.min(dots.length, from + LONGEST_LAYER / 9);
    while (low < high) {
      const middle = Math.ceil((low + high) / 2);
      if (writeLayer(dots.slice(from, middle)).length <= LONGEST_LAYER) {
        low = middle;
      } else high = middle - 1;
    }
    layers.push(writeLayer(dots.slice(from, low)));
    from = low;
  }
  return layers;
}

/** Writes a whole drawing as one string, with `|` between the layers. */
export function writePicture(dots: readonly Dot[]): string {
  return writeLayers(dots).join("|");
}

/** Reads a whole drawing back, oldest dot first. */
export function readPicture(picture: string): Dot[] {
  return picture.split("|").flatMap(readLayer);
}

/** Leaves out every dot that lies under a later one of at least its size. */
export function dropCovered(dots: readonly Dot[]): Dot[] {
  return dots.filter((dot, i) =>
    !dots.some((later, j) =>
      j > i && later.spread >= dot.spread &&
      Math.hypot(later.x - dot.x, later.y - dot.y) <=
        1 + (later.spread - dot.spread)
    )
  );
}

/** Adds the dots of a straight piece of a line, without its first point. */
export function between(from: Dot, x: number, y: number): Dot[] {
  const distance = Math.hypot(x - from.x, y - from.y);
  const count = Math.floor(distance / spacing(from.spread));
  return Array.from({ length: count }, (_, i) => {
    const share = (i + 1) * spacing(from.spread) / distance;
    // A small shake keeps long strokes from looking ruled.
    const shake = Math.sin((from.x + from.y) * 1.7 + i * 2.3) * 0.3;
    return {
      x: onPaper(from.x + (x - from.x) * share + shake),
      y: onPaper(from.y + (y - from.y) * share - shake),
      ink: from.ink,
      spread: from.spread,
    };
  });
}
