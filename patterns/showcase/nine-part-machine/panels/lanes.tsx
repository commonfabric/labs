/**
 * Lena's panel: one bowling lane and six pins. Nobody stands the pins up again
 * until all six are down, so how a marble does depends on the ones before it.
 */

import {
  type AdmitsSender,
  type Default,
  handler,
  pattern,
  type PatternState,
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
import { type Hand, handOf, ledge, type Marble, noMarble } from "../panel.ts";

type State = {
  builder: Default<string, "Lena">;
  marble?: Marble;
  door: Default<number, 108>;

  /** 1 at the line, 2 a run-up, 3 hits, 4 gone down the ball return. */
  beat: Default<number, 0>;

  /** Pins lying down, and how many of them this marble knocked over. */
  down: Default<number, 0>;
  hit: Default<number, 0>;
  visits: Default<number, 0>;
  turns: Default<number, 0>;

  /** One row: who turned the crank the last time. */
  hands: Default<Hand[], []>;
};

const take = handler<AdmitsSender<{ marble: Marble }>, State>(
  ({ marble }, s, { issuer }) => {
    for (const h of s.hands.slice()) s.hands.remove(h);
    s.hands.push({ principal: issuer });
    s.marble = marble;
    s.door = ledge(marble.height);
    s.beat = 1;
    s.hit = 0;
    if (s.down === 6) s.down = 0;
    s.visits = s.visits + 1;
    s.turns = s.turns + 1;
  },
);

const turn = handler<AdmitsSender<void>, State>((_, s, { issuer }) => {
  for (const h of s.hands.slice()) s.hands.remove(h);
  s.hands.push({ principal: issuer });
  const m = s.marble;
  if (m === undefined || s.beat >= 4) throw new Error("No marble here.");
  s.beat = s.beat + 1;
  s.turns = s.turns + 1;
  if (s.beat === 3) {
    const force = m.pace === "fast" ? 3 : m.pace === "steady" ? 2 : 1;
    s.hit = s.down + force > 6 ? 6 - s.down : force;
    s.down = s.down + s.hit;
  }
  if (s.beat < 4) return;
  s.marble = {
    run: m.run,
    stop: m.stop,
    height: "middle",
    pace: "steady",
    coat: m.coat,
    hair: m.hair,
    pocket: m.pocket,
  };
});

/** What the sign over the lane says. */
function sign(beat: number, hit: number, down: number, visit: number): string {
  if (beat === 1) {
    const advice = ["ELBOW IN", "WRIST LOOSE", "MIND YOUR THUMB", "KNEES BENT"];
    return advice.at((visit - 1) % 4) ?? "";
  }
  if (beat === 2) return "OOOOOOH";
  if (beat === 3) {
    if (down === 6) return "STRIKE*";
    return hit === 1 ? "ONE!" : hit === 2 ? "TWO!" : "THREE!";
  }
  return beat === 4 ? "SHOES PLEASE" : "LANE 1 OF 1";
}

function says(beat: number, hit: number, down: number, visit: number): string {
  if (beat === 1) {
    const missing = ["elbow", "wrist", "thumb", "knee"];
    return `Lena gives advice. The marble does not have ${
      visit % 4 === 3 ? "a" : visit % 4 === 1 ? "an" : "a"
    } ${missing.at((visit - 1) % 4) ?? ""}.`;
  }
  if (beat === 2) return "It is both the bowler and the ball.";
  if (beat === 3) {
    if (down === 6) {
      return "*A strike, if you count every marble since the last one.";
    }
    return hit === 1
      ? "One pin, out of politeness."
      : hit === 2
      ? "Two pins. Lena writes 2 and underlines her own 300."
      : "Three pins! Somebody must have flicked it in here.";
  }
  if (beat === 4) {
    return "The ball return takes it. It is still wearing the shoes.";
  }
  return "The pins get put back when all six are down. Those are the rules.";
}

/** A standing pin drops out of sight as the lying one appears. */
function standing(up: boolean, at: number): string {
  return `position:absolute;left:${188 + at * 19}px;top:${
    up ? 146 : 158
  }px;width:16px;height:50px;opacity:${
    up ? 1 : 0
  };transition:opacity 90ms linear ${400 + (at % 3) * 90}ms,top 160ms ease-in ${
    360 + (at % 3) * 90
  }ms`;
}

function lying(up: boolean, at: number): string {
  return `position:absolute;left:${180 + at * 19}px;top:${
    up ? 150 : at % 2 === 0 ? 184 : 179
  }px;width:44px;height:16px;opacity:${
    up ? 0 : 1
  };transition:opacity 60ms linear ${430 + (at % 3) * 90}ms,top 300ms ease-in ${
    430 + (at % 3) * 90
  }ms`;
}

function tube(color: string, on: boolean): string {
  return `border:3px solid ${color};opacity:${
    on ? 1 : 0.35
  };transition:opacity 120ms linear`;
}

/** Rolls the marble at whatever is still standing. */
export const Lanes = pattern((s: PatternState<State>) => {
  const m = s.marble ?? noMarble();
  const x = s.beat >= 3 ? 344 : s.beat === 2 ? 14 : 56;
  const hops = s.beat === 1 ? 1 : 0;
  const rolling = s.beat >= 3
    ? "620ms ease-in"
    : s.beat === 2
    ? "700ms ease-in-out"
    : "700ms ease-out";
  return {
    title: "Lane One of One",
    builder: s.builder,
    note: "Shoes on. Fingers clear.",
    says: says(s.beat, s.hit, s.down, s.visits),
    sound: s.beat === 3 ? "clatter" : s.beat === 1 ? "tock" : "roll",
    marble: m,
    done: s.beat === 4,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),
    [TITLE]: "Lane One of One, by Lena",
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#1d0f33;color:#ffffff;font-family:Avenir Next Condensed,Arial Narrow,Impact,sans-serif">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <path d="M176 92 H320 V196 H176 Z" fill="#0c0518" />
            <path d="M170 86 H320 V98 H170 Z" fill="#ff3d8b" />
            <path d="M0 196 H320 V220 H0 Z" fill="#e2a24b" />
            <path
              d="M0 203 H320 M0 211 H320"
              stroke="#c17f2c"
              stroke-width="2"
            />
            <path d="M84 196 h5 v24 h-5 Z" fill="#1d0f33" />
            <path
              d="M112 210 l8 -3 v6 Z M132 210 l8 -3 v6 Z M152 210 l8 -3 v6 Z"
              fill="#7c4a12"
            />
            <path
              d="M12 92 l6 12 l13 2 l-9 9 l2 13 l-12 -6 l-12 6 l2 -13 l-9 -9 l13 -2 Z"
              fill="#37e0d0"
              opacity="0.18"
            />
            <path
              d="M150 150 l5 9 l10 2 l-7 7 l2 10 l-10 -5 l-9 5 l2 -10 l-7 -7 l10 -2 Z"
              fill="#ffd23f"
              opacity="0.16"
            />
          </svg>
        </div>
        <div
          style={`position:absolute;left:12px;top:12px;width:170px;height:58px;box-sizing:border-box;border-radius:12px;${
            tube("#37e0d0", s.turns % 2 === 0)
          }`}
        />
        <div
          style={`position:absolute;left:18px;top:18px;width:158px;height:46px;box-sizing:border-box;border-radius:8px;${
            tube("#ff3d8b", s.turns % 2 === 1)
          }`}
        />
        <p style="position:absolute;left:18px;top:18px;width:158px;height:46px;margin:0px;display:flex;align-items:center;justify-content:center;text-align:center;font-size:23px;line-height:0.95;font-weight:700;letter-spacing:1px;color:#fff6c9">
          {sign(s.beat, s.hit, s.down, s.visits)}
        </p>
        <div style="position:absolute;left:194px;top:12px;width:114px;height:58px;padding:6px 10px;box-sizing:border-box;background-color:#0c0518;font-size:15px;line-height:1.25;font-weight:700">
          <div style="display:flex;justify-content:space-between;color:#ffd23f">
            <span>LENA</span>
            <span>300</span>
          </div>
          <div style="display:flex;justify-content:space-between">
            <span>{s.visits === 0 ? "YOU" : `MARBLE ${m.run}`}</span>
            <span>{s.hit}</span>
          </div>
        </div>
        {[0, 1, 2, 3, 4, 5].map((at) => (
          <div>
            <div style={standing(s.down <= at, at)}>
              <svg viewBox="0 0 16 50" width="16" height="50">
                <path
                  d="M8 0 C13 0 13 7 11 13 C10 18 16 24 16 34 C16 42 13 50 12 50 H4 C3 50 0 42 0 34 C0 24 6 18 5 13 C3 7 3 0 8 0 Z"
                  fill="#fffaf0"
                />
                <path
                  d="M4 12 H12 M4 16 H12"
                  stroke="#ff3d8b"
                  stroke-width="2.5"
                />
              </svg>
            </div>
            <div style={lying(s.down <= at, at)}>
              <svg viewBox="0 0 50 16" width="44" height="16">
                <path
                  d="M50 8 C50 13 43 13 37 11 C32 10 26 16 16 16 C8 16 0 13 0 12 V4 C0 3 8 0 16 0 C26 0 32 6 37 5 C43 3 50 3 50 8 Z"
                  fill="#e9dcc6"
                />
                <path
                  d="M38 4 V12 M34 4 V12"
                  stroke="#ff3d8b"
                  stroke-width="2.5"
                />
              </svg>
            </div>
          </div>
        ))}
        <div style="position:absolute;left:306px;top:98px;width:14px;height:98px;background-color:#37204f;z-index:6" />
        <div style={landing(s.door, "#37e0d0", 40)} />
        <div style={track}>
          {[1, 0].map((side) => (
            <div style={roll(s.visits, side, s.door, x, rolling)}>
              <div
                style={fall(s.visits, side, s.door, 168, "260ms ease-in 120ms")}
              >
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
      </div>
    ),
  };
});

export default Lanes;
