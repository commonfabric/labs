/**
 * The rules of the board. A game is one text with the column of each move, from
 * 1 to 7, such as "4435". Whose turn it is, where the pieces lie and who has won
 * all follow from that text, so they can never disagree with each other.
 */

export type Side = "red" | "yellow";

export const COLUMNS = 7;
export const ROWS = 6;

export function other(side: Side): Side {
  return side === "red" ? "yellow" : "red";
}

/** Who makes the next move, if `first` made the first one. */
export function onTurn(moves: string, first: Side): Side {
  return moves.length % 2 === 0 ? first : other(first);
}

/** How many pieces lie in a column. */
export function heightOf(moves: string, column: number): number {
  return moves.split(String(column)).length - 1;
}

/**
 * The cell of each piece, in the order of the moves. Cells count from 0 at the
 * top left, line by line, to 41 at the bottom right.
 */
export function cellsOf(moves: string): number[] {
  const heights = [0, 0, 0, 0, 0, 0, 0];
  const cells: number[] = [];
  for (const letter of moves.split("")) {
    const column = Number.parseInt(letter, 10) - 1;
    const height = heights[column] ?? 0;
    cells.push((ROWS - 1 - height) * COLUMNS + column);
    heights[column] = height + 1;
  }
  return cells;
}

/** What lies in each of the 42 cells, or "" for an empty one. */
export function boardOf(moves: string, first: Side): string[] {
  const board: string[] = [];
  for (let i = 0; i < COLUMNS * ROWS; i++) board.push("");
  let side = first;
  for (const cell of cellsOf(moves)) {
    board[cell] = side;
    side = other(side);
  }
  return board;
}

/** The pieces like the one in `cell` that follow it in one direction. */
function run(
  board: string[],
  cell: number,
  across: number,
  down: number,
): number[] {
  const found: number[] = [];
  let column = cell % COLUMNS + across;
  let line = Math.floor(cell / COLUMNS) + down;
  while (column >= 0 && column < COLUMNS && line >= 0 && line < ROWS) {
    const next = line * COLUMNS + column;
    if (board[next] !== board[cell]) break;
    found.push(next);
    column += across;
    line += down;
  }
  return found;
}

/**
 * The cells of the four that won, or an empty list. Only the last piece can
 * have completed them, so this looks only at the lines through that piece. It
 * can find more than four, and two lines at once.
 */
export function winningCells(moves: string): number[] {
  const last = cellsOf(moves).at(-1);
  if (last === undefined) return [];
  // Who began does not matter here.
  const board = boardOf(moves, "red");
  const won = [last];
  for (const [across, down] of [[1, 0], [0, 1], [1, 1], [1, -1]]) {
    if (across === undefined || down === undefined) continue;
    const line = [
      ...run(board, last, across, down),
      ...run(board, last, -across, -down),
    ];
    if (line.length < 3) continue;
    for (const cell of line) won.push(cell);
  }
  return won.length > 1 ? won : [];
}

export function isFull(moves: string): boolean {
  return moves.length === COLUMNS * ROWS;
}

/** The board in words, for somebody who does not see it. */
export function inWords(moves: string, first: Side): string {
  const board = boardOf(moves, first);
  const columns: string[] = [];
  for (let column = 0; column < COLUMNS; column++) {
    const pieces: string[] = [];
    for (let line = ROWS - 1; line >= 0; line--) {
      const piece = board[line * COLUMNS + column] ?? "";
      if (piece !== "") pieces.push(piece);
    }
    if (pieces.length > 0) {
      columns.push(`Column ${column + 1} from below: ${pieces.join(", ")}.`);
    }
  }
  return columns.length === 0 ? "The board is empty." : columns.join(" ");
}
