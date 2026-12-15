/**
 * A pure text-editing engine: an array of lines with a cursor, an Emacs-style
 * kill ring, and word/line operations. No terminal, no files, no parsing — it
 * mutates text and reports its state, so it unit-tests without any I/O.
 *
 * Columns are code points: a line is handled as its code-point array so the
 * cursor never lands inside a surrogate pair. Moving the cursor left or right,
 * and deleting the character before or after it, step over a whole character
 * as a reader sees it, such as a letter and its combining marks.
 */

import { characterAt } from "./display.ts";

/** What a kill operation appends to: tracks consecutive kills for accretion. */
type LastKill = "none" | "append" | "prepend";

export class EditBuffer {
  lines: string[];

  /** 0-based cursor line. */
  row = 0;

  /** 0-based cursor column, in code points within the line. */
  col = 0;

  /** Mark for region operations (C-Space … C-w), or null. */
  mark: { row: number; col: number } | null = null;

  /** The kill ring, most-recent first. */
  killRing: string[] = [];

  /** Index of the entry the next yank-pop will use; -1 when not yank-popping. */
  #yankIndex = -1;

  /** [row, col] span the last yank inserted, for yank-pop to replace. */
  #lastYank:
    | { row: number; col: number; endRow: number; endCol: number }
    | null = null;

  #lastKill: LastKill = "none";

  constructor(text: string) {
    // split("\n") always yields at least one element (`""` for an empty string).
    this.lines = text.split("\n");
  }

  //
  // state
  //

  text(): string {
    return this.lines.join("\n");
  }

  /** Replace the whole text and place the cursor. */
  setText(text: string, row = 0, col = 0): void {
    this.mark = null;
    // split("\n") always yields at least one element.
    this.lines = text.split("\n");
    this.place(row, col);
  }

  #chars(row: number): string[] {
    return [...(this.lines[row] ?? "")];
  }

  #lineLen(row: number): number {
    return this.#chars(row).length;
  }

  /** The columns at which the character of row `row` that holds column
   * `col` starts and ends, as {@link characterAt} finds them. */
  #characterAt(row: number, col: number): { start: number; end: number } {
    return characterAt(this.#chars(row), col);
  }

  /** Code-point length of the cursor's current line. */
  currentLineLength(): number {
    return this.#lineLen(this.row);
  }

  /** Place the cursor, clamped into range; resets kill/yank state. */
  place(row: number, col: number): void {
    this.#endKill();
    this.#endYank();
    this.row = clamp(row, 0, this.lines.length - 1);
    this.col = clamp(col, 0, this.#lineLen(this.row));
  }

  #endKill(): void {
    this.#lastKill = "none";
  }

  #endYank(): void {
    this.#yankIndex = -1;
    this.#lastYank = null;
  }

  //
  // cursor motion
  //

  moveLeft(): void {
    this.#endKill();
    this.#endYank();
    if (this.col > 0) {
      this.col = this.#characterAt(this.row, this.col - 1).start;
    } else if (this.row > 0) {
      this.row -= 1;
      this.col = this.#lineLen(this.row);
    }
  }

  moveRight(): void {
    this.#endKill();
    this.#endYank();
    if (this.col < this.#lineLen(this.row)) {
      this.col = this.#characterAt(this.row, this.col).end;
    } else if (this.row < this.lines.length - 1) {
      this.row += 1;
      this.col = 0;
    }
  }

  moveLineStart(): void { // C-a
    this.#endKill();
    this.#endYank();
    this.col = 0;
  }

  moveLineEnd(): void { // C-e
    this.#endKill();
    this.#endYank();
    this.col = this.#lineLen(this.row);
  }

  moveBufferStart(): void {
    this.#endKill();
    this.#endYank();
    this.row = 0;
    this.col = 0;
  }

  moveBufferEnd(): void {
    this.#endKill();
    this.#endYank();
    this.row = this.lines.length - 1;
    this.col = this.#lineLen(this.row);
  }

  moveWordForward(): void { // M-f
    this.#endKill();
    this.#endYank();
    const pos = this.#nextWordEnd(this.row, this.col);
    this.row = pos.row;
    this.col = pos.col;
  }

  moveWordBackward(): void { // M-b
    this.#endKill();
    this.#endYank();
    const pos = this.#prevWordStart(this.row, this.col);
    this.row = pos.row;
    this.col = pos.col;
  }

  setMark(): void { // C-Space
    this.mark = { row: this.row, col: this.col };
  }

  //
  // insertion
  //

  insert(s: string): void {
    this.#endKill();
    this.#endYank();
    if (s.length === 0) return;
    if (s.includes("\n")) {
      for (const ch of s) {
        if (ch === "\n") this.#splitLine();
        else this.#insertChar(ch);
      }
      return;
    }
    for (const ch of [...s]) this.#insertChar(ch);
  }

  #insertChar(ch: string): void { // a single code point
    const cps = this.#chars(this.row);
    cps.splice(this.col, 0, ch);
    this.lines[this.row] = cps.join("");
    this.col += 1;
  }

  insertNewline(): void {
    this.#endKill();
    this.#endYank();
    this.#splitLine();
  }

  #splitLine(): void {
    const cps = this.#chars(this.row);
    const before = cps.slice(0, this.col).join("");
    const after = cps.slice(this.col).join("");
    this.lines.splice(this.row, 1, before, after);
    this.row += 1;
    this.col = 0;
  }

  //
  // deletion
  //

  deleteBackward(): void { // Backspace
    this.#endKill();
    this.#endYank();
    if (this.col > 0) {
      const cps = this.#chars(this.row);
      // The whole character before the cursor goes, even when the cursor was
      // put inside it.
      const { start, end } = this.#characterAt(this.row, this.col - 1);
      cps.splice(start, end - start);
      this.lines[this.row] = cps.join("");
      this.col = start;
    } else if (this.row > 0) {
      const previous = this.#chars(this.row - 1);
      this.lines[this.row - 1] = previous.join("") + this.lines[this.row];
      this.lines.splice(this.row, 1);
      this.row -= 1;
      this.col = previous.length;
    }
  }

  deleteForward(): void { // Delete / C-d
    this.#endKill();
    this.#endYank();
    const cps = this.#chars(this.row);
    if (this.col < cps.length) {
      const next = this.#characterAt(this.row, this.col).end;
      cps.splice(this.col, next - this.col);
      this.lines[this.row] = cps.join("");
    } else if (this.row < this.lines.length - 1) {
      this.lines[this.row] = cps.join("") + this.lines[this.row + 1];
      this.lines.splice(this.row + 1, 1);
    }
  }

  //
  // kill / yank
  //

  /** C-k: kill to end of line; at end of line, kill the newline (join next). */
  killLine(): void {
    this.#endYank();
    const cps = this.#chars(this.row);
    if (this.col < cps.length) {
      const killed = cps.slice(this.col).join("");
      this.lines[this.row] = cps.slice(0, this.col).join("");
      this.#pushKill(killed, "append");
    } else if (this.row < this.lines.length - 1) {
      this.lines[this.row] = cps.join("") + this.lines[this.row + 1];
      this.lines.splice(this.row + 1, 1);
      this.#pushKill("\n", "append");
    }
  }

  /** Kill the whole current line (its text and its newline). */
  killWholeLine(): void {
    this.#endYank();
    // The killed line has a terminating newline only when it is not the last
    // line; killing the last line (no newline after it) must not add one, or a
    // later yank would insert a spurious trailing newline.
    const hadNewline = this.row < this.lines.length - 1;
    const text = this.lines[this.row] + (hadNewline ? "\n" : "");
    if (this.lines.length === 1) {
      this.lines[0] = "";
    } else {
      this.lines.splice(this.row, 1);
      if (this.row >= this.lines.length) this.row = this.lines.length - 1;
    }
    this.col = 0;
    this.#pushKill(text, "append");
  }

  killWordForward(): void { // M-d
    this.#endYank();
    const end = this.#nextWordEnd(this.row, this.col);
    const killed = this.#cut(this.row, this.col, end.row, end.col);
    this.#pushKill(killed, "append");
  }

  killWordBackward(): void { // M-Backspace
    this.#endYank();
    const start = this.#prevWordStart(this.row, this.col);
    const killed = this.#cut(start.row, start.col, this.row, this.col);
    this.row = start.row;
    this.col = start.col;
    this.#pushKill(killed, "prepend");
  }

  /** C-w: kill the region between the mark and the cursor. */
  killRegion(): void {
    this.#endYank();
    if (!this.mark) return;
    const [a, b] = orderPoints(this.mark, { row: this.row, col: this.col });
    const killed = this.#cut(a.row, a.col, b.row, b.col);
    this.row = a.row;
    this.col = a.col;
    this.mark = null;
    this.#pushKill(killed, "append");
  }

  yank(): void { // C-y
    this.#endKill();
    if (this.killRing.length === 0) return;
    this.#yankIndex = 0;
    this.#insertYank(this.killRing[0]);
  }

  yankPop(): void { // M-y — only valid right after a yank/yank-pop
    this.#endKill();
    if (this.#yankIndex < 0 || !this.#lastYank || this.killRing.length === 0) {
      return;
    }
    // Remove the previously-yanked text, then insert the next ring entry.
    const { row, col, endRow, endCol } = this.#lastYank;
    this.#cut(row, col, endRow, endCol);
    this.row = row;
    this.col = col;
    this.#yankIndex = (this.#yankIndex + 1) % this.killRing.length;
    this.#insertYank(this.killRing[this.#yankIndex]);
  }

  #insertYank(s: string): void {
    const startRow = this.row;
    const startCol = this.col;
    this.#insertRaw(s);
    this.#lastYank = {
      row: startRow,
      col: startCol,
      endRow: this.row,
      endCol: this.col,
    };
  }

  /** Insert without disturbing the yank/kill bookkeeping. */
  #insertRaw(s: string): void {
    for (const ch of s) {
      if (ch === "\n") this.#splitLine();
      else this.#insertChar(ch);
    }
  }

  #pushKill(text: string, mode: "append" | "prepend"): void {
    if (text.length === 0) return;
    if (this.#lastKill !== "none" && this.killRing.length > 0) {
      // Accrete consecutive kills into one ring entry, like Emacs.
      this.killRing[0] = mode === "prepend"
        ? text + this.killRing[0]
        : this.killRing[0] + text;
    } else {
      this.killRing.unshift(text);
    }
    this.#lastKill = mode;
    this.#yankIndex = -1;
    this.#lastYank = null;
  }

  //
  // helpers
  //

  /** Cut text between two ordered points and return it; cursor left at a-side
   * is the caller's responsibility. */
  #cut(
    aRow: number,
    aCol: number,
    bRow: number,
    bCol: number,
  ): string {
    if (aRow === bRow) {
      const cps = this.#chars(aRow);
      const out = cps.slice(aCol, bCol).join("");
      cps.splice(aCol, bCol - aCol);
      this.lines[aRow] = cps.join("");
      return out;
    }
    const first = this.#chars(aRow);
    const last = this.#chars(bRow);
    const parts: string[] = [first.slice(aCol).join("")];
    for (let r = aRow + 1; r < bRow; r++) parts.push(this.lines[r]);
    parts.push(last.slice(0, bCol).join(""));
    const head = first.slice(0, aCol).join("");
    const tail = last.slice(bCol).join("");
    this.lines.splice(aRow, bRow - aRow + 1, head + tail);
    return parts.join("\n");
  }

  #isWordChar(ch: string | undefined): boolean {
    // A combining mark belongs to the word of the letter it marks.
    return ch !== undefined && /[\p{L}\p{M}\p{N}_]/u.test(ch);
  }

  /** End of the word at/after (row,col): skip non-word chars, then word chars. */
  #nextWordEnd(row: number, col: number): { row: number; col: number } {
    let r = row;
    let c = col;
    // Skip non-word characters (crossing line ends).
    for (;;) {
      const cps = this.#chars(r);
      if (c >= cps.length) {
        if (r < this.lines.length - 1) {
          r += 1;
          c = 0;
          continue;
        }
        return { row: r, col: c };
      }
      if (this.#isWordChar(cps[c])) break;
      c += 1;
    }
    const cps = this.#chars(r);
    while (c < cps.length && this.#isWordChar(cps[c])) c += 1;
    return { row: r, col: c };
  }

  /** Start of the word at/before (row,col). */
  #prevWordStart(
    row: number,
    col: number,
  ): { row: number; col: number } {
    let r = row;
    let c = col;
    for (;;) {
      if (c <= 0) {
        if (r > 0) {
          r -= 1;
          c = this.#lineLen(r);
          continue;
        }
        return { row: r, col: c };
      }
      if (this.#isWordChar(this.#chars(r)[c - 1])) break;
      c -= 1;
    }
    while (c > 0 && this.#isWordChar(this.#chars(r)[c - 1])) c -= 1;
    return { row: r, col: c };
  }
}

function clamp(n: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, n));
}

function orderPoints(
  a: { row: number; col: number },
  b: { row: number; col: number },
): [{ row: number; col: number }, { row: number; col: number }] {
  if (a.row < b.row || (a.row === b.row && a.col <= b.col)) return [a, b];
  return [b, a];
}
