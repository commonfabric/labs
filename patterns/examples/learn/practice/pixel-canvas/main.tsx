/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Several people paint one small picture on the same sheet of paper. A finished
 * picture goes to the wall, and can come back to the easel.
 *
 * Level 5. Uses what 01, 06, 08, 21 and 22 show.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join } from "../../join.tsx";
import { join } from "../../people.ts";
import {
  beginLine,
  choose,
  clearLine,
  drawLine,
  newSheet,
  paint,
  putOnEasel,
  type State,
  step,
} from "./actions.ts";
import {
  blank,
  gridPath,
  isBlank,
  linesOf,
  painted,
  pathOf,
  placeOf,
  SIDE,
} from "./picture.ts";
import { frame, heading, over, pot, quiet, wall } from "./styles.ts";

interface Paint {
  letter: string;
  name: string;
  color: string;
}

export default pattern((s: PatternState<State>) => {
  // These are the colors of the picture and not of the page, so they are the
  // same in the dark. The order is that of `LETTERS`.
  const paints: Paint[] = [
    { letter: "k", name: "Ink", color: "#2b2a33" },
    { letter: "r", name: "Red", color: "#d8432f" },
    { letter: "y", name: "Yellow", color: "#f4bd3a" },
    { letter: "n", name: "Brown", color: "#a8683c" },
    { letter: "s", name: "Light blue", color: "#9fd0e8" },
    { letter: "b", name: "Blue", color: "#2f6fb5" },
    { letter: "g", name: "Green", color: "#4b9a57" },
    { letter: ".", name: "Paper", color: "#fffdf6" },
  ];
  const role = myRole();
  const canPaint = role === "owner" || role === "writer";
  const sheet = s.easel ?? s.sheets.at(0);
  const spot = s.spot;
  const line = s.lineOn === sheet ? painted(blank(), s.line, "x") : blank();

  // A signature stays as it was written. `nameOf()` would follow the profile,
  // and the page would not open for a painter whose profile is private.
  const painters = s.shares.map((share) => {
    const person = s.people.find((p) => p.principal === share.by);
    return {
      sheet: share.sheet,
      name: person === undefined ? "Somebody" : person.name,
      squares: share.squares,
    };
  });

  const begin = beginLine(s);
  const draw = drawLine(s);
  const put = paint(s);
  const pick = choose(s);
  const go = step(s);
  const show = putOnEasel(s);
  return {
    picture: linesOf(sheet?.pixels ?? blank()),
    pictures: s.sheets.map((one) => ({ sheet: one, pixels: one.pixels })),
    painters,
    join: join(s),
    paint: put,
    newSheet: newSheet(s),
    putOnEasel: show,
    [TITLE]: "Pixel canvas",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#2f6fb5", dark: "#8fbdf0" } }}>
        <div style="display:flex;flex-wrap:wrap;gap:2rem;max-width:62rem;margin:0 auto;padding:1rem;box-sizing:border-box">
          {sheet !== undefined && (
            <section
              aria-label="Easel"
              style="display:grid;gap:1rem;flex:1 1 20rem;max-width:36rem;min-width:0"
            >
              {
                /* Letting go counts on the frame too, in case a line runs over
                  the edge of the paper. */
              }
              <div
                style={frame}
                onPointerUp={() => put({ color: s.color })}
                onClick={clearLine(s)}
              >
                <div style="position:relative;display:grid;aspect-ratio:1">
                  <svg
                    viewBox={`0 0 ${SIDE} ${SIDE}`}
                    width="100%"
                    role="img"
                    aria-label="The picture on the easel"
                  >
                    <rect width={SIDE} height={SIDE} fill="#fffdf6" />
                    {paints.map((p) => (
                      <path d={pathOf(sheet.pixels, p.letter)} fill={p.color} />
                    ))}
                    {paints.map((p) => (
                      <path
                        d={p.letter === s.color ? pathOf(line, "x") : "M0 0"}
                        fill={p.color}
                      />
                    ))}
                    <path
                      d={gridPath()}
                      fill="none"
                      stroke="#2b2a33"
                      stroke-width={0.03}
                      opacity={0.15}
                    />
                    {spot !== undefined && (
                      <rect
                        x={spot % SIDE}
                        y={Math.floor(spot / SIDE)}
                        width="1"
                        height="1"
                        fill="none"
                        stroke="#d8432f"
                        stroke-width={0.16}
                      />
                    )}
                  </svg>
                  {canPaint && (
                    <div
                      style={over}
                      onPointerDown={(e) =>
                        begin({ sheet, x: e.fractionX, y: e.fractionY })}
                      onPointerMove={(e) =>
                        draw({ x: e.fractionX, y: e.fractionY })}
                    />
                  )}
                </div>
              </div>

              {canPaint && (
                <div style="display:flex;flex-wrap:wrap;gap:0.375rem">
                  {paints.map((p) => (
                    <button
                      type="button"
                      aria-label={p.name}
                      title={p.name}
                      aria-pressed={s.color === p.letter}
                      style={pot(p.color, s.color === p.letter)}
                      onClick={() => pick({ color: p.letter })}
                    />
                  ))}
                </div>
              )}
              {canPaint && (
                <p style={quiet}>
                  Drag to paint a line. With a finger, tap each square.
                </p>
              )}
              {!canPaint && <p style={quiet}>You can watch, but not paint.</p>}

              {canPaint && (
                <div>
                  <cf-button variant="outline" onClick={newSheet(s)}>
                    Begin a new sheet
                  </cf-button>
                </div>
              )}

              {canPaint && (
                <details>
                  <summary>Paint with buttons</summary>
                  <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem;padding-top:0.75rem">
                    <cf-button
                      variant="outline"
                      aria-label="Left"
                      onClick={() => go({ across: -1, down: 0 })}
                    >
                      ←
                    </cf-button>
                    <cf-button
                      variant="outline"
                      aria-label="Up"
                      onClick={() =>
                        go({ across: 0, down: -1 })}
                    >
                      ↑
                    </cf-button>
                    <cf-button
                      variant="outline"
                      aria-label="Down"
                      onClick={() => go({ across: 0, down: 1 })}
                    >
                      ↓
                    </cf-button>
                    <cf-button
                      variant="outline"
                      aria-label="Right"
                      onClick={() => go({ across: 1, down: 0 })}
                    >
                      →
                    </cf-button>
                    {spot !== undefined && (
                      <cf-button
                        color="primary"
                        variant="solid"
                        onClick={() =>
                          put({ color: s.color, sheet, squares: [spot] })}
                      >
                        Paint this square
                      </cf-button>
                    )}
                    <span role="status" style={quiet}>
                      {spot === undefined
                        ? "Press an arrow to choose a square."
                        : placeOf(spot)}
                    </span>
                  </div>
                </details>
              )}
            </section>
          )}

          <section
            aria-label="Wall"
            style="display:grid;gap:1rem;flex:1 1 14rem;min-width:0;align-self:start"
          >
            <h1 style="margin:0;font-size:1.5rem">One picture, many hands</h1>
            <p style="margin:0;overflow-wrap:anywhere">
              {painters.some((p) => p.sheet === sheet)
                ? `Painted by ${
                  painters.filter((p) => p.sheet === sheet)
                    .map((p) =>
                      `${p.name} (${p.squares})`
                    ).join(", ")
                }`
                : "Nobody has painted on this sheet yet."}
            </p>
            <Join
              why="Sign your work, so that the others see who painted."
              people={s.people}
              profile={s.profile}
              join={join(s)}
            />

            <h2 style={heading}>On the wall</h2>
            {!s.sheets.some((one) => one !== sheet && !isBlank(one.pixels)) && (
              <p style={quiet}>Nothing yet. A new sheet sends this one here.</p>
            )}
            <div style={wall}>
              {s.sheets.filter((one) => one !== sheet && !isBlank(one.pixels))
                .map((one) => (
                  <div style="display:grid;gap:0.5rem">
                    <svg
                      viewBox={`0 0 ${SIDE} ${SIDE}`}
                      width="100%"
                      role="img"
                      aria-label={`Picture ${s.sheets.indexOf(one) + 1}`}
                    >
                      <rect width={SIDE} height={SIDE} fill="#fffdf6" />
                      {paints.map((p) => (
                        <path d={pathOf(one.pixels, p.letter)} fill={p.color} />
                      ))}
                    </svg>
                    <p style={quiet}>
                      {painters.filter((p) => p.sheet === one)
                        .map((p) => p.name).join(", ")}
                    </p>
                    {canPaint && (
                      <cf-button
                        size="sm"
                        variant="ghost"
                        aria-label={`Paint on picture ${
                          s.sheets.indexOf(one) + 1
                        } again`}
                        onClick={() => show({ sheet: one })}
                      >
                        Paint on it again
                      </cf-button>
                    )}
                  </div>
                ))}
            </div>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
