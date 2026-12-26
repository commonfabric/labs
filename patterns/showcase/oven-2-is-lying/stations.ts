/** The places in the room where a baker stands. */

/** Returns the number of the place nearest to a pin, from the shop door. */
export function stationAt(x: number): number {
  if (x < 0.165) return 0;
  if (x < 0.489) return 1;
  if (x < 0.592) return 2;
  if (x < 0.822) return 3;
  if (x < 0.917) return 4;
  return 5;
}

/** Returns the name of the place nearest to a pin. */
export function stationName(x: number): string {
  if (x < 0.165) return "Shop side";
  if (x < 0.489) return "Ovens";
  if (x < 0.592) return "Proofer";
  if (x < 0.822) return "Table";
  if (x < 0.917) return "Mixer";
  return "Cold room";
}

/** Returns where to stand for a place, as a fraction of the room's width. */
export function middleOf(place: number): number {
  if (place < 1) return 0.085;
  if (place < 2) return 0.325;
  if (place < 3) return 0.54;
  if (place < 4) return 0.7;
  return place < 5 ? 0.875 : 0.96;
}

/** Returns how far a pin is from the left to the right edge of its place. */
function insideStation(x: number): number {
  if (x < 0.165) return x / 0.165;
  if (x < 0.489) return (x - 0.165) / 0.324;
  if (x < 0.592) return (x - 0.489) / 0.103;
  if (x < 0.822) return (x - 0.592) / 0.23;
  if (x < 0.917) return (x - 0.822) / 0.095;
  return (x - 0.917) / 0.083;
}

/** Returns where a pin belongs on the strip, whose places are equally wide. */
export function alongStrip(x: number): number {
  const inside = Math.min(0.88, Math.max(0.12, insideStation(x)));
  return (stationAt(x) + inside) / 6;
}
