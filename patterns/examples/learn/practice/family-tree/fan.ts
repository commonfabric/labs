/**
 * Draws ancestors as a fan. The person is in the middle, the two parents are in
 * the first ring, the grandparents in the second and their parents in the third.
 *
 * The drawing is 360 wide and 240 high, and its middle is at 180, 180. Each shape
 * and each name is laid out above the middle first and then turned around it.
 */

/** The fan opens this far, in degrees. Half of it is on each side. */
const OPEN = 216;

interface Ring {
  /** How many places it has. The first of them has the same number. */
  places: number;

  /** The distance from the middle to its edges. */
  inner: number;
  outer: number;

  /** How wide a name can be. */
  name: number;

  /** The sine and the cosine of half the angle of a place. */
  sin: number;
  cos: number;
}

function ringOf(place: number): Ring {
  if (place < 4) {
    return {
      places: 2,
      inner: 44,
      outer: 86,
      name: 84,
      sin: 0.809,
      cos: 0.588,
    };
  }
  if (place < 8) {
    return {
      places: 4,
      inner: 89,
      outer: 131,
      name: 84,
      sin: 0.454,
      cos: 0.891,
    };
  }
  return {
    places: 8,
    inner: 134,
    outer: 178,
    name: 64,
    sin: 0.233,
    cos: 0.972,
  };
}

/** How far a place is turned from the top, in degrees. */
export function turnOf(place: number): number {
  const { places } = ringOf(place);
  return (place - places + 0.5) * OPEN / places - OPEN / 2;
}

/** A corner of a place. `side` is -1 on the left and 1 on the right. */
function corner(ring: Ring, distance: number, side: number): string {
  // 1.5 is half of the gap between two neighbors.
  const x = 180 + side * (distance * ring.sin - 1.5 * ring.cos);
  const y = 180 - distance * ring.cos - 1.5 * ring.sin;
  return `${x.toFixed(1)} ${y.toFixed(1)}`;
}

/** The outline of a place before it is turned. */
export function outline(place: number): string {
  const ring = ringOf(place);
  const { inner, outer } = ring;
  return `M${corner(ring, inner, -1)}` +
    `A${inner} ${inner} 0 0 1 ${corner(ring, inner, 1)}` +
    `L${corner(ring, outer, 1)}` +
    `A${outer} ${outer} 0 0 0 ${corner(ring, outer, -1)}Z`;
}

/** Each grandparent has a color, and all who came before have it too. */
export function colorOf(place: number): string {
  switch (place) {
    case 4:
    case 8:
    case 9:
      return "#d9a520";
    case 2:
    case 5:
    case 10:
    case 11:
      return "#cf5f2e";
    case 3:
    case 6:
    case 12:
    case 13:
      return "#2c9184";
    default:
      return "#5874c4";
  }
}

/** The name fills its place, and turns with it. */
export function placeStyle(place: number): string {
  const { inner, outer, name } = ringOf(place);
  const height = outer - inner;
  return `position:absolute;left:${(180 - name / 2) / 3.6}%;top:${
    (180 - outer) / 2.4
  }%;width:${name / 3.6}%;height:${height / 2.4}%;transform-origin:50% ${
    100 * outer / height
  }%;transform:rotate(${
    turnOf(place)
  }deg);display:grid;place-items:center;padding:0;border:0;background:transparent;color:var(--cf-theme-color-text);font-family:inherit;font-size:0.8125rem;line-height:1.25;cursor:pointer`;
}
