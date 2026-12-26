/**
 * A panel for people who do not write programs. The builder puts parts into a
 * board of four columns and three rows, and the marble takes one column a turn.
 */

import {
  type AdmitsSender,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  type Principal,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  down,
  face,
  fall,
  glass,
  hairdo,
  landing,
  roll,
  track,
  up,
} from "../marble.ts";
import {
  type Hand,
  handOf,
  type Height,
  ledge,
  type Marble,
  noMarble,
} from "../panel.ts";

/** A ramp goes down a row, a spring up. A bell rings. A cup counts to three. */
type Kind = "ramp" | "bell" | "spring" | "cup";

function inTray(n: number): Kind {
  return n === 0 ? "ramp" : n === 1 ? "bell" : n === 2 ? "spring" : "cup";
}

interface Part {
  kind: Kind;
  col: number;
  row: number;

  /** Marbles that have met this part. */
  count: number;
}

type State = {
  builder: Default<string, "Priya">;
  parts: Default<Part[], []>;

  /** Whoever places the first part is the only one who may place the rest. */
  maker?: Principal;

  marble?: Marble;
  door: Default<number, 108>;

  /** Columns reached: 1 to 4 on the board, 5 gone. */
  beat: Default<number, 0>;
  row: Default<number, 1>;

  /** What the last column did. */
  last: Default<string, "">;
  visits: Default<number, 0>;
  turns: Default<number, 0>;

  /** One row: who turned the crank the last time. */
  hands: Default<Hand[], []>;

  /**
   * Kept per person and not per tab, because a control in an embedded view may
   * not change state that belongs to a tab.
   */
  editing: PerUser<Default<boolean, false>>;
  tool: PerUser<Default<Kind, "ramp">>;
};

function rowOf(height: Height): number {
  return height === "high" ? 0 : height === "middle" ? 1 : 2;
}

function heightOf(row: number): Height {
  return row === 0 ? "high" : row === 1 ? "middle" : "low";
}

const take = handler<AdmitsSender<{ marble: Marble }>, State>(
  ({ marble }, s, { issuer }) => {
    for (const h of s.hands.slice()) s.hands.remove(h);
    s.hands.push({ principal: issuer });
    s.marble = marble;
    s.door = ledge(marble.height);
    s.row = rowOf(marble.height);
    s.beat = 1;
    s.last = "in";
    s.visits = s.visits + 1;
    s.turns = s.turns + 1;
  },
);

const turn = handler<AdmitsSender<void>, State>((_, s, { issuer }) => {
  for (const h of s.hands.slice()) s.hands.remove(h);
  s.hands.push({ principal: issuer });
  const m = s.marble;
  if (m === undefined || s.beat >= 5) throw new Error("No marble here.");
  const col = s.beat - 1;
  const row = s.row;
  const part = s.parts.find((x) => x.col === col && x.row === row);
  s.last = "roll";
  if (part !== undefined) {
    part.count = part.count + 1;
    if (part.kind === "ramp") {
      s.last = "ramp";
      s.row = row < 2 ? row + 1 : 2;
    } else if (part.kind === "spring") {
      s.last = "spring";
      s.row = row > 0 ? row - 1 : 0;
    } else if (part.kind === "bell") {
      s.last = "bell";
    } else if (part.count % 3 === 0) {
      s.last = "tip";
      s.row = 2;
    } else {
      s.last = part.count % 3 === 1 ? "one" : "two";
    }
  }
  s.beat = s.beat + 1;
  s.turns = s.turns + 1;
  if (s.beat < 5) return;
  s.marble = {
    run: m.run,
    stop: m.stop,
    height: heightOf(s.row),
    pace: s.last === "ramp" || s.last === "tip" ? "fast" : "steady",
    coat: m.coat,
    hair: m.hair,
    pocket: m.pocket,
  };
});

/** Puts a part into a hole, or takes the same kind of part back out. */
const place = handler<
  AdmitsSender<{ kind: Kind; col: number; row: number }>,
  State
>(({ kind, col, row }, s, ctx) => {
  if (s.maker !== undefined && s.maker !== ctx.issuer) {
    throw new Error("Only the builder may move the parts.");
  }
  if (![0, 1, 2, 3].includes(col) || ![0, 1, 2].includes(row)) {
    throw new Error("The board has four columns and three rows.");
  }
  s.maker = ctx.issuer;
  const old = s.parts.find((x) => x.col === col && x.row === row);
  const same = old !== undefined && old.kind === kind;
  if (old !== undefined) s.parts.remove(old);
  if (!same) s.parts.push({ kind, col, row, count: 0 });
});

const edit = handler<AdmitsSender<void>, State>((_, s) => {
  s.editing = !s.editing;
});

const pick = handler<AdmitsSender<{ kind: Kind }>, State>(({ kind }, s) => {
  s.tool = kind;
});

function says(last: string): string {
  if (last === "in") return "The marble arrives here, slowly.";
  if (last === "ramp") return "Down the ramp.";
  if (last === "spring") {
    return "Boing. That is up, from the marble\u2019s side.";
  }
  if (last === "bell") return "Ding. Nobody comes to the door.";
  if (last === "one") return "The cup says one.";
  if (last === "two") return "The cup says two, and creaks.";
  if (last === "tip") return "Three. The cup has had enough of this.";
  if (last === "roll") return "It rolls along for a bit, counting the holes.";
  return "Four columns, three ways out.";
}

function sound(last: string): string {
  if (last === "spring") return "boing";
  if (last === "bell") return "ding";
  if (last === "one" || last === "two") return "tock";
  return last === "tip" ? "clatter" : "roll";
}

/** The left edge of a column and the height of the rail in a row. A cup goes
 * in front of the marble, which then sits inside it. */
function cell(col: number, row: number, cup: boolean): string {
  return `position:absolute;left:${16 + col * 72}px;top:${
    30 + row * 60
  }px;width:72px;height:60px;z-index:${cup ? 6 : 1}`;
}

/** The plate on top of a spring jumps when a marble has just left it. */
function plate(up: boolean): string {
  return `position:absolute;left:18px;top:${
    up ? 18 : 34
  }px;width:36px;height:26px;transition:top ${
    up ? "110ms ease-out" : "300ms ease-in-out"
  }`;
}

function ringing(on: boolean): string {
  return `position:absolute;left:46px;top:-2px;white-space:nowrap;font-size:14px;font-weight:700;color:#d23c2e;opacity:${
    on ? 1 : 0
  };transition:opacity 150ms linear`;
}

function trayButton(on: boolean): string {
  return `width:44px;height:36px;padding:0px;border:2px solid #15393d;border-radius:6px;background-color:${
    on ? "#ffd23f" : "#ffffff"
  };color:#15393d;font-size:11px;font-weight:700;cursor:pointer`;
}

/** Runs a marble over whatever parts its builder has placed. */
export const Pegboard = pattern((s: PatternState<State>, { viewer }) => {
  const m = s.marble ?? noMarble();
  const placing = place(s);
  const picking = pick(s);
  const inCup = s.beat <= 4 &&
    s.parts.some((x) =>
      x.kind === "cup" && x.col === s.beat - 1 && x.row === s.row
    );
  const atRamp = s.parts.some((x) =>
    x.kind === "ramp" && x.col === s.beat - 1 && x.row === s.row
  );
  const mine = s.maker === undefined || s.maker === viewer;
  const x = s.beat >= 5 ? 346 : 38 + (s.beat - 1) * 72 - (atRamp ? 32 : 0);
  const y = 48 + s.row * 60 - (inCup ? 15 : 0);
  const hops = s.last === "one" || s.last === "two" ? 1 : 0;
  const rolling = s.last === "tip"
    ? "420ms linear 480ms"
    : s.last === "spring"
    ? "620ms ease-out 80ms"
    : "720ms linear";
  const falling = s.last === "tip"
    ? "420ms ease-in 420ms"
    : s.last === "spring"
    ? "300ms ease-out"
    : "640ms linear 60ms";
  return {
    title: "Count to Three",
    builder: s.builder,
    note: "Please count the marbles for me.",
    says: says(s.last),
    sound: sound(s.last),
    marble: m,
    done: s.beat === 5,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),

    parts: s.parts,
    place: placing,
    edit: edit(s),
    pick: picking,
    [TITLE]: `A pegboard by ${s.builder}`,
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#a9dcc6;color:#15393d;font-family:Avenir Next,Trebuchet MS,Verdana,sans-serif">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <path
              d="M16 12h0M34 12h0M52 12h0M70 12h0M88 12h0M106 12h0M124 12h0M142 12h0M160 12h0M178 12h0M196 12h0M214 12h0M232 12h0M250 12h0M268 12h0M286 12h0M304 12h0M16 32h0M34 32h0M52 32h0M70 32h0M88 32h0M106 32h0M124 32h0M142 32h0M160 32h0M178 32h0M196 32h0M214 32h0M232 32h0M250 32h0M268 32h0M286 32h0M304 32h0M16 52h0M34 52h0M52 52h0M70 52h0M88 52h0M106 52h0M124 52h0M142 52h0M160 52h0M178 52h0M196 52h0M214 52h0M232 52h0M250 52h0M268 52h0M286 52h0M304 52h0M16 72h0M34 72h0M52 72h0M70 72h0M88 72h0M106 72h0M124 72h0M142 72h0M160 72h0M178 72h0M196 72h0M214 72h0M232 72h0M250 72h0M268 72h0M286 72h0M304 72h0M16 92h0M34 92h0M52 92h0M70 92h0M88 92h0M106 92h0M124 92h0M142 92h0M160 92h0M178 92h0M196 92h0M214 92h0M232 92h0M250 92h0M268 92h0M286 92h0M304 92h0M16 112h0M34 112h0M52 112h0M70 112h0M88 112h0M106 112h0M124 112h0M142 112h0M160 112h0M178 112h0M196 112h0M214 112h0M232 112h0M250 112h0M268 112h0M286 112h0M304 112h0M16 132h0M34 132h0M52 132h0M70 132h0M88 132h0M106 132h0M124 132h0M142 132h0M160 132h0M178 132h0M196 132h0M214 132h0M232 132h0M250 132h0M268 132h0M286 132h0M304 132h0M16 152h0M34 152h0M52 152h0M70 152h0M88 152h0M106 152h0M124 152h0M142 152h0M160 152h0M178 152h0M196 152h0M214 152h0M232 152h0M250 152h0M268 152h0M286 152h0M304 152h0M16 172h0M34 172h0M52 172h0M70 172h0M88 172h0M106 172h0M124 172h0M142 172h0M160 172h0M178 172h0M196 172h0M214 172h0M232 172h0M250 172h0M268 172h0M286 172h0M304 172h0M16 192h0M34 192h0M52 192h0M70 192h0M88 192h0M106 192h0M124 192h0M142 192h0M160 192h0M178 192h0M196 192h0M214 192h0M232 192h0M250 192h0M268 192h0M286 192h0M304 192h0M16 212h0M34 212h0M52 212h0M70 212h0M88 212h0M106 212h0M124 212h0M142 212h0M160 212h0M178 212h0M196 212h0M214 212h0M232 212h0M250 212h0M268 212h0M286 212h0M304 212h0"
              stroke="#7dbca2"
              stroke-width="5"
              stroke-linecap="round"
            />
          </svg>
        </div>
        {[76, 136, 196].map((top) => (
          <div
            style={`position:absolute;left:${
              top === 196 ? 16 : 0
            }px;top:${top}px;width:320px;height:5px;background-color:#2d5d62`}
          />
        ))}
        {[76, 136, 196].map((top) => (
          <div
            style={`position:absolute;left:304px;top:${top}px;width:16px;height:5px;background-color:#d23c2e`}
          />
        ))}
        {s.parts.map((part) => (
          <div style={cell(part.col, part.row, part.kind === "cup")}>
            {part.kind === "ramp"
              ? (
                <div>
                  {/* Takes the rail away above the ramp. */}
                  <div style="position:absolute;left:0px;top:46px;width:72px;height:5px;background-color:#a9dcc6" />
                  <svg viewBox="0 0 72 112" width="72" height="112">
                    <path
                      d="M2 46 L70 106"
                      stroke="#f0a202"
                      stroke-width="9"
                      stroke-linecap="round"
                    />
                    <path
                      d="M4 44 L68 101"
                      stroke="#ffd23f"
                      stroke-width="3"
                      stroke-linecap="round"
                    />
                  </svg>
                </div>
              )
              : null}
            {part.kind === "bell"
              ? (
                <div>
                  <svg viewBox="0 0 72 60" width="72" height="60">
                    <path d="M36 0 V8" stroke="#15393d" stroke-width="3" />
                    <path
                      d="M22 26 C24 22 24 8 36 8 C48 8 48 22 50 26 Z"
                      fill="#e4572e"
                    />
                    <rect
                      x="19"
                      y="24"
                      width="34"
                      height="5"
                      rx="2"
                      fill="#b83c1b"
                    />
                    <circle cx="36" cy="31" r="3" fill="#15393d" />
                  </svg>
                  <span
                    style={ringing(
                      s.last === "bell" && s.beat === part.col + 2 &&
                        s.row === part.row,
                    )}
                  >
                    DING
                  </span>
                </div>
              )
              : null}
            {part.kind === "spring"
              ? (
                <div
                  style={plate(
                    s.last === "spring" && s.beat === part.col + 2 &&
                      s.row === part.row - 1,
                  )}
                >
                  <svg viewBox="0 0 36 26" width="36" height="26">
                    <path
                      d="M8 6 L28 10 L8 14 L28 18 L8 22 L28 26"
                      stroke="#2667c9"
                      stroke-width="3"
                      fill="none"
                    />
                    <rect
                      x="0"
                      y="8"
                      width="36"
                      height="6"
                      rx="3"
                      fill="#2667c9"
                    />
                  </svg>
                </div>
              )
              : null}
            {part.kind === "cup"
              ? (
                <div>
                  {s.last === "tip" && s.beat === part.col + 2
                    ? (
                      <svg viewBox="0 0 72 60" width="72" height="60">
                        <path
                          d="M30 14 L62 20 L58 48 L32 40 Z"
                          fill="#7a4fc4"
                        />
                        <path
                          d="M62 20 L58 48"
                          stroke="#4d2c8c"
                          stroke-width="5"
                        />
                        <path
                          d="M64 30 l8 6 M62 40 l6 10"
                          stroke="#4d2c8c"
                          stroke-width="2"
                        />
                      </svg>
                    )
                    : (
                      <svg viewBox="0 0 72 60" width="72" height="60">
                        <path d="M14 18 H54 L48 46 H20 Z" fill="#7a4fc4" />
                        <path
                          d="M12 18 H56"
                          stroke="#4d2c8c"
                          stroke-width="5"
                          stroke-linecap="round"
                        />
                        <path
                          d="M53 24 C66 22 64 38 50 38"
                          stroke="#7a4fc4"
                          stroke-width="4"
                          fill="none"
                        />
                      </svg>
                    )}
                  <span style="position:absolute;left:29px;top:24px;font-size:14px;line-height:1;font-weight:700;color:#ffffff;z-index:8">
                    {part.count > 0 && part.count % 3 === 0
                      ? 3
                      : part.count % 3}
                  </span>
                </div>
              )
              : null}
          </div>
        ))}
        <div style={landing(s.door, "#2d5d62", 16)} />
        <div style={track}>
          {[1, 0].map((side) => (
            <div style={roll(s.visits, side, s.door, x, rolling)}>
              <div style={fall(s.visits, side, s.door, y, falling)}>
                <div style={up(hops)}>
                  <div style={down(hops)}>
                    <div style={glass(m.coat)} />
                    <div style={face} />
                    <div style={hairdo(m.hair)} />
                  </div>
                </div>
              </div>
            </div>
          ))}
        </div>
        {!s.editing
          ? (
            <div style="position:absolute;left:12px;top:6px;right:8px;display:flex;justify-content:space-between;align-items:center;z-index:9">
              <span style="font-size:13px;font-weight:700">
                {s.parts.length === 0
                  ? "The marble arrives here, slowly."
                  : `${s.builder}\u2019s board`}
              </span>
              {mine
                ? (
                  <button
                    type="button"
                    style="min-width:44px;height:26px;padding:0px 8px;border:2px solid #15393d;border-radius:6px;background-color:#ffffff;color:#15393d;font-size:12px;font-weight:700;cursor:pointer"
                    onClick={edit(s)}
                  >
                    Build
                  </button>
                )
                : null}
            </div>
          )
          : (
            <div style="position:absolute;left:0px;top:0px;width:320px;height:220px;z-index:12">
              <div style="position:absolute;left:0px;top:0px;width:320px;height:44px;background-color:#15393d;display:flex;gap:6px;align-items:center;justify-content:center">
                {[0, 1, 2, 3].map((n) => (
                  <button
                    type="button"
                    aria-pressed={s.tool === inTray(n)}
                    style={trayButton(s.tool === inTray(n))}
                    onClick={() => picking({ kind: inTray(n) })}
                  >
                    {inTray(n)}
                  </button>
                ))}
                <button
                  type="button"
                  style="height:36px;padding:0px 12px;border:0px;border-radius:6px;background-color:#d23c2e;color:#ffffff;font-size:13px;font-weight:700;cursor:pointer"
                  onClick={edit(s)}
                >
                  Done
                </button>
              </div>
              {[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map((at) => (
                <button
                  type="button"
                  aria-label={`Column ${at % 4 + 1}, row ${
                    (at - at % 4) / 4 + 1
                  }`}
                  style={`position:absolute;left:${18 + (at % 4) * 72}px;top:${
                    46 + ((at - at % 4) / 4) * 57
                  }px;width:68px;height:54px;border:2px solid rgba(21,57,61,0.45);border-radius:8px;background-color:rgba(255,255,255,0.22);cursor:pointer`}
                  onClick={() =>
                    placing({
                      kind: s.tool,
                      col: at % 4,
                      row: (at - at % 4) / 4,
                    })}
                />
              ))}
            </div>
          )}
      </div>
    ),
  };
});

export default Pegboard;
