/** How a picture is kept as a text, and how that text is painted and drawn. */

/** Squares along each side of a sheet. */
export const SIDE = 16;

/** The letter of bare paper, which is also the color that erases. */
const PAPER = ".";

/** One letter for each color, in the order of the paint pots. */
export const LETTERS = "krynsbg.";

export function blank(): string {
  return PAPER.repeat(SIDE * SIDE);
}

export function isBlank(pixels: string): boolean {
  return pixels === blank();
}

/** The square at a place from 0 to 1, counted line by line from the top left. */
export function squareAt(x: number, y: number): number {
  const column = Math.min(SIDE - 1, Math.floor(x * SIDE));
  return Math.min(SIDE - 1, Math.floor(y * SIDE)) * SIDE + column;
}

/**
 * The squares from one to another, without the first. A fast pointer reports
 * only a few places on its way, and the line must not have gaps.
 */
export function lineTo(from: number, to: number): number[] {
  const x = from % SIDE;
  const y = Math.floor(from / SIDE);
  const across = to % SIDE - x;
  const down = Math.floor(to / SIDE) - y;
  const steps = Math.max(Math.abs(across), Math.abs(down));
  const squares: number[] = [];
  for (let i = 1; i <= steps; i++) {
    const column = Math.round(x + across * i / steps);
    squares.push(Math.round(y + down * i / steps) * SIDE + column);
  }
  return squares;
}

/** The square beside this one. At an edge it is the square itself. */
export function beside(square: number, across: number, down: number): number {
  const column = square % SIDE + across;
  const line = Math.floor(square / SIDE) + down;
  const outside = column < 0 || column >= SIDE || line < 0 || line >= SIDE;
  return outside ? square : line * SIDE + column;
}

/** The picture with this color in each of these squares. */
export function painted(
  pixels: string,
  squares: number[],
  letter: string,
): string {
  const letters = pixels.split("");
  for (const square of squares) {
    // A program can send any number.
    if (Number.isInteger(square) && square >= 0 && square < letters.length) {
      letters[square] = letter;
    }
  }
  return letters.join("");
}

/** The picture as lines of letters, for a program or a test. */
export function linesOf(pixels: string): string[] {
  const lines: string[] = [];
  for (let i = 0; i < pixels.length; i += SIDE) {
    lines.push(pixels.slice(i, i + SIDE));
  }
  return lines;
}

/** How many squares differ between two pictures. */
export function changes(before: string, after: string): number {
  let count = 0;
  for (let i = 0; i < after.length; i++) {
    if (before[i] !== after[i]) count++;
  }
  return count;
}

/**
 * One SVG path for each color, in the order of `LETTERS`. This goes through the
 * picture once for all colors, in runs of equal squares. Bare paper needs no
 * path, so an almost empty sheet costs almost nothing.
 */
export function pathsOf(pixels: string): string[] {
  // The browser refuses an empty path, and "M0 0" draws nothing.
  const paths = LETTERS.split("").map(() => "M0 0");
  for (let y = 0; y < SIDE; y++) {
    const line = pixels.slice(y * SIDE, y * SIDE + SIDE);
    let x = 0;
    const runs = line.match(/k+|r+|y+|n+|s+|b+|g+|\.+/g);
    if (runs === null) continue;
    for (const run of runs) {
      const long = run.length;
      if (!run.startsWith(PAPER)) {
        const color = LETTERS.indexOf(run.slice(0, 1));
        paths[color] = `${paths[color] ?? ""}M${x} ${y}h${long}v1h-${long}z`;
      }
      x += long;
    }
  }
  return paths;
}

/** The thin lines between the squares. */
export function gridPath(): string {
  const parts: string[] = [];
  for (let i = 1; i < SIDE; i++) {
    parts.push(`M${i} 0v${SIDE}M0 ${i}h${SIDE}`);
  }
  return parts.join("");
}

/** Where a square is, for somebody who does not see the picture. */
export function placeOf(square: number): string {
  return `Line ${Math.floor(square / SIDE) + 1}, square ${square % SIDE + 1}`;
}
