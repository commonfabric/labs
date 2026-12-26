/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The track that reaches one stop from the one before it.
 *
 * A 45 degree track is a drawing of fixed size inside two boxes that cut it to
 * length. The first box holds the curve that leaves the level, and the second
 * the curve that reaches the next one. A white edge separates tracks that
 * cross. It takes its color from the text color, which the map sets for a line.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { across, down, type Place, track } from "./geometry.ts";

interface TrackProps {
  /** The date and level of the stop before, as `2026-02-03 14`. */
  from: string;
  /** The date and level of the stop it reaches. */
  to: string;
  /** The year that starts at the left edge of the map. */
  year: number;
  /** Whether it turns right after the first stop or right before the second. */
  early: boolean;
  /** The line whose color the strip around the track defines. */
  line: number;
  /** Drawn as an empty outline, for a time without service. */
  closed: boolean;
}

function placeOf(text: string, year: number): Place {
  return {
    x: across(text.slice(0, 10), year),
    y: down(Number(text.slice(11))),
  };
}

const DRAWING = "display:block;width:480px;height:480px";

export const TrackPiece = pattern((p: PatternState<TrackProps>) => {
  const piece = track(
    placeOf(p.from, p.year),
    placeOf(p.to, p.year),
    p.early,
  );
  const paint = p.closed
    ? "background-color:#ffffff;border:solid currentColor;border-width:2px 0;box-sizing:border-box"
    : "background-color:currentColor;box-shadow:0 -2px 0 #ffffff, 0 2px 0 #ffffff";
  // The white line inside a curve makes it an outline. An open track has none.
  const inner = p.closed ? "6" : "0";
  return {
    [UI]: (
      <div
        style={`--l${p.line}:inherit;color:var(--l${p.line})`}
      >
        <div style={`${piece.leaving};${paint}`} />
        {piece.arriving !== "" && <div style={`${piece.arriving};${paint}`} />}
        {piece.shape === "step" && (
          <div
            style={`${piece.turn};${
              p.closed
                ? "background-color:#ffffff;border:2px solid currentColor;box-sizing:border-box"
                : "background-color:currentColor"
            }`}
          />
        )}
        {piece.shape === "falling" && (
          <div style={piece.turn}>
            <div
              style={`position:absolute;left:0;top:0;overflow:hidden;${piece.half}`}
            >
              <div style={DRAWING}>
                <svg viewBox="0 0 480 480" width="480" height="480">
                  <path
                    d="M0 10Q10 10 17.07 17.07L480 480"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width="14"
                  />
                  <path
                    d="M0 10Q10 10 17.07 17.07L480 480"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="10"
                  />
                  <path
                    d="M0 10Q10 10 17.07 17.07L480 480"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width={inner}
                  />
                </svg>
              </div>
            </div>
            <div
              style={`position:absolute;right:0;bottom:0;overflow:hidden;${piece.half}`}
            >
              <div style={`position:absolute;right:0;bottom:0;${DRAWING}`}>
                <svg viewBox="0 0 480 480" width="480" height="480">
                  <path
                    d="M480 470Q470 470 462.93 462.93L0 0"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width="14"
                  />
                  <path
                    d="M480 470Q470 470 462.93 462.93L0 0"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="10"
                  />
                  <path
                    d="M480 470Q470 470 462.93 462.93L0 0"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width={inner}
                  />
                </svg>
              </div>
            </div>
          </div>
        )}
        {piece.shape === "rising" && (
          <div style={piece.turn}>
            <div
              style={`position:absolute;left:0;bottom:0;overflow:hidden;${piece.half}`}
            >
              <div style={`position:absolute;left:0;bottom:0;${DRAWING}`}>
                <svg viewBox="0 0 480 480" width="480" height="480">
                  <path
                    d="M0 470Q10 470 17.07 462.93L480 0"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width="14"
                  />
                  <path
                    d="M0 470Q10 470 17.07 462.93L480 0"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="10"
                  />
                  <path
                    d="M0 470Q10 470 17.07 462.93L480 0"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width={inner}
                  />
                </svg>
              </div>
            </div>
            <div
              style={`position:absolute;right:0;top:0;overflow:hidden;${piece.half}`}
            >
              <div style={`position:absolute;right:0;top:0;${DRAWING}`}>
                <svg viewBox="0 0 480 480" width="480" height="480">
                  <path
                    d="M480 10Q470 10 462.93 17.07L0 480"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width="14"
                  />
                  <path
                    d="M480 10Q470 10 462.93 17.07L0 480"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="10"
                  />
                  <path
                    d="M480 10Q470 10 462.93 17.07L0 480"
                    fill="none"
                    stroke="#ffffff"
                    stroke-width={inner}
                  />
                </svg>
              </div>
            </div>
          </div>
        )}
      </div>
    ),
  };
});

interface EndsProps {
  line: number;
  /** Whether the line has a last stop. */
  ended: boolean;
  /** The boxes before the first stop and after the last. */
  lead: string;
  tail: string;
}

/** What a line shows beyond its stops: where it comes from and goes on to. */
export const LineEnds = pattern((p: PatternState<EndsProps>) => ({
  [UI]: (
    <div>
      <div
        style={`--l${p.line}:inherit;${p.lead};background-color:var(--l${p.line})`}
      />
      <div
        style={p.ended
          ? `--l${p.line}:inherit;${p.tail};background-color:var(--l${p.line})`
          : `--q${p.line}:inherit;${p.tail};background-color:var(--q${p.line})`}
      />
    </div>
  ),
}));
