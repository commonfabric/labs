/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Counts rows while knitting, and says which row of which repeat comes next.
 * The chart shows one repeat, read from the bottom up like a printed chart.
 *
 * Practice for level 1. Uses what 01, 02 and 05 show.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

const LONGEST_REPEAT = 16;

/** One row of stitches: twelve times a V, each 8 wide and 9 high. */
const STITCHES =
  "l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9m3 0l4 9l4-9";

interface State {
  /** All rows finished so far. The repeat and its row follow from it. */
  rows: Default<number, 20>;
  rowsPerRepeat: Default<number, 8>;

  /** The count before the last new piece, to bring back after a mistake. */
  setAside: Default<number, 0>;
}

const finishRow = handler<void, State>((_, s) => {
  s.rows = s.rows + 1;
});

const undoRow = handler<void, State>((_, s) => {
  if (s.rows > 0) s.rows = s.rows - 1;
});

const startPiece = handler<void, State>((_, s) => {
  // A second press must not replace the count that was set aside with 0.
  if (s.rows === 0) return;
  s.setAside = s.rows;
  s.rows = 0;
});

const bringBack = handler<void, State>((_, s) => {
  if (s.rows > 0) return;
  s.rows = s.setAside;
  s.setAside = 0;
});

const lengthen = handler<void, State>((_, s) => {
  if (s.rowsPerRepeat < LONGEST_REPEAT) s.rowsPerRepeat = s.rowsPerRepeat + 1;
});

const shorten = handler<void, State>((_, s) => {
  if (s.rowsPerRepeat > 1) s.rowsPerRepeat = s.rowsPerRepeat - 1;
});

/** Rows still to come are pale, and the next one has a frame. */
function rowStyle(row: number, next: number): string {
  const frame = row === next ? "currentColor" : "transparent";
  const look = row > next
    ? "color:var(--cf-theme-color-text-muted);opacity:0.45"
    : "color:var(--cf-theme-color-primary)";
  return `display:flex;align-items:center;justify-content:center;gap:0.5rem;border:2px solid ${frame};border-radius:0.375rem;line-height:1;${look}`;
}

export default pattern((s: PatternState<State>) => {
  const chart = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
  // After row 8 of 8 comes row 1 of the next repeat.
  const next = s.rows % s.rowsPerRepeat + 1;
  const repeat = Math.floor(s.rows / s.rowsPerRepeat) + 1;
  // Back and forth on two needles, the odd rows show the right side.
  const side = s.rows % 2 === 0 ? "right side" : "wrong side";
  // The chart has the numbers of wrong side rows on the left. After a repeat
  // with an odd number of rows, the two sides change places.
  const before = s.rows - s.rows % s.rowsPerRepeat;
  return {
    rows: s.rows,
    next,
    repeat,
    side,
    finishRow: finishRow(s),
    startPiece: startPiece(s),
    bringBack: bringBack(s),
    [TITLE]: "Row counter",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a3f6b", dark: "#eba6cb" } }}>
        <section style="display:flex;flex-wrap:wrap;align-items:flex-start;justify-content:center;gap:2rem;padding:1.5rem 1rem">
          <div style="display:grid;gap:1rem;width:17rem">
            <div role="status">
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                Repeat {repeat}, {side}
              </p>
              <p style="margin:0;font-size:3rem;font-weight:700;line-height:1.25">
                Row {next}
              </p>
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                {s.rows === 1 ? "1 row done" : `${s.rows} rows done`}
              </p>
            </div>
            <cf-button
              color="primary"
              variant="solid"
              size="lg"
              onClick={finishRow(s)}
            >
              Row finished
            </cf-button>
            {/* This line stays when empty, so no button moves into it. */}
            <div style="display:flex;gap:0.5rem;min-height:2.25rem">
              {s.rows > 0 && (
                <cf-button color="neutral" onClick={undoRow(s)}>
                  Back one row
                </cf-button>
              )}
              {s.rows > 0 && (
                <cf-button variant="ghost" onClick={startPiece(s)}>
                  New piece
                </cf-button>
              )}
            </div>
            <div style="display:flex;align-items:center;gap:0.75rem">
              <cf-button
                color="neutral"
                size="lg"
                aria-label="Shorter repeat"
                onClick={shorten(s)}
              >
                −
              </cf-button>
              <span>
                {s.rowsPerRepeat === 1
                  ? "1 row in a repeat"
                  : `${s.rowsPerRepeat} rows in a repeat`}
              </span>
              <cf-button
                color="neutral"
                size="lg"
                aria-label="Longer repeat"
                onClick={lengthen(s)}
              >
                +
              </cf-button>
            </div>
            {s.rows === 0 && s.setAside > 0 && (
              <cf-button color="neutral" onClick={bringBack(s)}>
                Bring the old count back
              </cf-button>
            )}
          </div>
          {/* The text above says the same, so a screen reader skips the chart. */}
          <div
            aria-hidden="true"
            style="display:flex;flex-direction:column-reverse;padding:0.75rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem;background-color:var(--cf-theme-color-surface)"
          >
            {chart.map((row) =>
              row <= s.rowsPerRepeat && (
                <div style={rowStyle(row, next)}>
                  <span style="width:1.5rem;text-align:right">
                    {(before + row) % 2 === 0 ? row : ""}
                  </span>
                  <svg viewBox="0 0 133 13" width="200" height="20">
                    <path
                      d={`M2 2${STITCHES}`}
                      fill="none"
                      stroke="currentColor"
                      stroke-width="3"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                    />
                  </svg>
                  <span style="width:1.5rem">
                    {(before + row) % 2 === 1 ? row : ""}
                  </span>
                </div>
              )
            )}
          </div>
        </section>
      </cf-theme>
    ),
  };
});
