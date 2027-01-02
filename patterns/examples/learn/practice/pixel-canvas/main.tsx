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
  PAD,
  paint,
  putOnEasel,
  type State,
  step,
  walk,
} from "./actions.ts";
import {
  blank,
  gridPath,
  isBlank,
  linesOf,
  painted,
  pathsOf,
  placeOf,
  SIDE,
} from "./picture.ts";
import { frame, heading, over, pot, quiet, wall } from "./styles.ts";

interface Paint {
  letter: string;
  name: string;
  color: string;
}

interface Arrow {
  name: string;
  sign: string;
  across: number;
  down: number;
}

/** How many pictures of the wall are on the page at the same time. */
const AT_ONCE = 4;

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
  const arrows: Arrow[] = [
    { name: "Left", sign: "←", across: -1, down: 0 },
    { name: "Up", sign: "↑", across: 0, down: -1 },
    { name: "Down", sign: "↓", across: 0, down: 1 },
    { name: "Right", sign: "→", across: 1, down: 0 },
  ];
  const chosen = paints.find((p) => p.letter === s.color);
  const role = myRole();
  const canPaint = role === "owner" || role === "writer";
  const sheet = s.easel ?? s.sheets.at(0);
  const spot = s.spot;
  const drawn = pathsOf(sheet?.pixels ?? blank());
  const line = s.lineOn === sheet ? s.line : [];
  // In the first color, because erasing has no path of its own.
  const drawnLine = pathsOf(painted(blank(), line, "k")).at(0) ?? "M0 0";

  const used = s.sheets.length >= PAD &&
    !s.sheets.some((one) => isBlank(one.pixels));

  // Only a few pictures at once. Drawing them all is too much work for the
  // server as the wall fills, and then the page opens for nobody.
  const hung = s.sheets
    .filter((one) => one !== sheet && !isBlank(one.pixels)).toReversed();
  const shown = hung.slice(s.passed).slice(0, AT_ONCE);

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
  const clear = clearLine(s);
  const put = paint(s);
  const pick = choose(s);
  const go = step(s);
  const show = putOnEasel(s);
  const stroll = walk(s);
  return {
    picture: linesOf(sheet?.pixels ?? blank()),
    pictures: s.sheets.map((one) => ({ sheet: one, pixels: one.pixels })),
    painters,
    join: join(s),
    beginLine: begin,
    drawLine: draw,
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
              style="display:grid;gap:1rem;flex:1 1 20rem;max-width:36rem;min-width:0;align-self:start"
            >
              <div
                style={frame}
                onPointerUp={() => put({ color: s.color })}
                onClick={clear}
              >
                {
                  /* A line that runs over the edge ends on the frame, because
                    the page does not hear of a button that is let go further
                    out. An event calls one handler, so this takes two elements. */
                }
                {line.length > 0 && (
                  <div onPointerMove={clear}>
                    <div
                      style={over}
                      onPointerMove={() => put({ color: s.color })}
                    />
                  </div>
                )}
                <div style="position:relative;display:grid;aspect-ratio:1">
                  <svg
                    viewBox={`0 0 ${SIDE} ${SIDE}`}
                    width="100%"
                    role="img"
                    aria-label="The picture on the easel"
                  >
                    <rect width={SIDE} height={SIDE} fill="#fffdf6" />
                    {paints.map((p, i) => <path d={drawn[i]} fill={p.color} />)}
                    {
                      /* Pale until it is painted. A finger that scrolls the
                        page leaves such a line, and the next press removes it. */
                    }
                    <path
                      d={drawnLine}
                      fill={chosen?.color ?? "none"}
                      opacity={0.6}
                    />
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

              {canPaint && !used && (
                <div>
                  <cf-button variant="outline" onClick={newSheet(s)}>
                    Begin a new sheet
                  </cf-button>
                </div>
              )}
              {canPaint && used && (
                <p style={quiet}>
                  All sheets are used. You can paint on an old one again.
                </p>
              )}

              {canPaint && (
                <details>
                  <summary>Paint with buttons</summary>
                  <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem;padding-top:0.75rem">
                    {arrows.map((a) => (
                      <cf-button
                        variant="outline"
                        aria-label={a.name}
                        onClick={() => go({ across: a.across, down: a.down })}
                      >
                        {a.sign}
                      </cf-button>
                    ))}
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
              {painters.some((p) =>
                  p.sheet === sheet
                )
                ? `Painted by ${
                  painters.filter((p) => p.sheet === sheet)
                    .map((p) => `${p.name} (${p.squares})`).join(", ")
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
            {hung.length === 0 && (
              <p style={quiet}>Nothing yet. A new sheet sends this one here.</p>
            )}
            <div style={wall}>
              {shown.map(
                (one) => {
                  const paths = pathsOf(one.pixels);
                  return (
                    <div style="display:grid;gap:0.5rem">
                      <svg
                        viewBox={`0 0 ${SIDE} ${SIDE}`}
                        width="100%"
                        role="img"
                        aria-label={`Picture ${s.sheets.indexOf(one) + 1}`}
                      >
                        <rect width={SIDE} height={SIDE} fill="#fffdf6" />
                        {paints.map((p, i) => (
                          <path d={paths[i]} fill={p.color} />
                        ))}
                      </svg>
                      <p style={quiet}>
                        {painters.filter((p) => p.sheet === one)
                          .map((p) =>
                            p.name
                          ).join(", ")}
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
                  );
                },
              )}
            </div>
            {(s.passed > 0 || hung.length > AT_ONCE) && (
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                {s.passed > 0 && (
                  <cf-button
                    size="sm"
                    variant="outline"
                    onClick={() => stroll({ by: -AT_ONCE })}
                  >
                    Newer pictures
                  </cf-button>
                )}
                {s.passed + AT_ONCE < hung.length && (
                  <cf-button
                    size="sm"
                    variant="outline"
                    onClick={() => stroll({ by: AT_ONCE })}
                  >
                    Older pictures
                  </cf-button>
                )}
              </div>
            )}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
