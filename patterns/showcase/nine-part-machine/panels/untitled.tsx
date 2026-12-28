/**
 * Gethin's panel. He planned two loops and a fire, and ran out of week. It
 * remembers which excuses it has already used.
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
  builder: Default<string, "Gethin">;
  marble?: Marble;

  /** How high the opening was that it came through. */
  door: Default<number, 108>;

  /** 1 in, 2 nothing, 3 a hand, 4 out. */
  beat: Default<number, 0>;
  visits: Default<number, 0>;
  turns: Default<number, 0>;

  /** One row: who turned the crank the last time. */
  hands: Default<Hand[], []>;
};

/** The note that comes down over the plan. */
function excuse(visit: number): string {
  const excuses = [
    "sorry, marble. ramp is coming thursday",
    "it is thursday. ramp is in the hall",
    "hall is locked",
    "ramp is HERE. it is for a different machine",
    "turned ramp round. do not breathe near it",
    "we have all agreed the hand is fine",
  ];
  return excuses.at(visit > 6 ? 5 : visit - 1) ?? "";
}

function says(beat: number, visit: number): string {
  if (beat === 1) return "The marble arrives, slows down, and stops.";
  if (beat === 2) {
    return visit === 1
      ? "Nothing happens."
      : visit === 2
      ? "Nothing happens again."
      : `Nothing happens. This is the ${visit}${
        visit === 3 ? "rd" : "th"
      } time.`;
  }
  if (beat === 3) return "Nothing goes on happening, and then there is a hand.";
  if (beat === 4) return "Flick. Gethin says that was the plan.";
  return "It is not finished. Please do not look at it yet.";
}

const take = handler<AdmitsSender<{ marble: Marble }>, State>(
  ({ marble }, s, { issuer }) => {
    for (const h of s.hands.slice()) s.hands.remove(h);
    s.hands.push({ principal: issuer });
    s.marble = marble;
    s.door = ledge(marble.height);
    s.beat = 1;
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
  if (s.beat < 4) return;
  s.marble = {
    run: m.run,
    stop: m.stop,
    height: "low",
    pace: "fast",
    coat: m.coat,
    hair: m.hair,
    pocket: m.pocket,
  };
});

/** Crosses a word out of the plan once Gethin has given up on it. */
function crossed(out: boolean): string {
  return `position:absolute;left:-3px;top:6px;height:2px;background-color:#c0392b;width:${
    out ? "calc(100% + 6px)" : "0px"
  };transition:width 350ms ease-out 500ms`;
}

/** The hand waits below the panel and comes up behind the marble. */
function hand(beat: number): string {
  return `position:absolute;left:${beat === 4 ? 78 : 62}px;top:${
    beat === 3 || beat === 4 ? 142 : 226
  }px;width:64px;height:84px;z-index:7;transition:top 600ms ease-out${
    beat === 3 ? " 250ms" : ""
  },left 90ms ease-out`;
}

/** Stops every marble, apologizes, and sends it on by hand. */
export const Untitled = pattern((s: PatternState<State>) => {
  const m = s.marble ?? noMarble();
  const x = s.beat === 4 ? 348 : 112;
  const rolling = s.beat === 4 ? "260ms linear 90ms" : "1500ms ease-out";
  return {
    title: "Untitled (sorry)",
    builder: s.builder,
    note: "nearly done. please do not look",
    says: says(s.beat, s.visits),
    sound: s.beat === 4 ? "flick" : s.beat === 1 ? "roll" : "nothing",
    marble: m,
    done: s.beat === 4,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),
    [TITLE]: "Untitled (sorry), by Gethin",
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#c99b62;color:#4d3a24;font-family:Marker Felt,Chalkboard SE,Comic Sans MS,cursive">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <path
              d="M0 22 H320 M0 44 H320 M0 66 H320 M0 88 H320 M0 110 H320 M0 132 H320 M0 154 H320 M0 176 H320"
              stroke="#bd8e55"
              stroke-width="2"
            />
            <path
              d="M0 0 H320 V8 L300 5 L286 9 L262 4 L240 8 L200 5 L170 9 L120 5 L80 8 L40 4 L0 7 Z"
              fill="#a87a44"
            />
            <path
              d="M6 60 C50 62 62 120 96 122 C142 124 146 48 108 46 C70 46 78 120 134 122 C190 122 196 34 158 32 C120 32 128 112 186 118 C232 122 226 74 262 72 C288 72 292 96 316 96"
              stroke="#6b5230"
              stroke-width="1.5"
              fill="none"
            />
            <path
              d="M224 118 l6 -16 l5 9 l6 -14 l5 13 l5 -7 l3 15"
              stroke="#6b5230"
              stroke-width="1.5"
              fill="none"
            />
            <path
              d="M268 112 L300 112 M272 112 L268 124 M296 112 L300 124"
              stroke="#6b5230"
              stroke-width="1.5"
            />
            <rect x="0" y="196" width="320" height="24" fill="#b2834c" />
            <path
              d="M0 197 H214 L220 201 L320 199"
              stroke="#8c6433"
              stroke-width="3"
              fill="none"
            />
            <rect x="196" y="190" width="46" height="13" fill="#e9dfae" />
            <rect x="-6" y="191" width="40" height="13" fill="#e9dfae" />
          </svg>
        </div>
        {[
          { word: "LOOP", left: 86, top: 28, until: 4 },
          { word: "BIGGER LOOP", left: 136, top: 14, until: 2 },
          { word: "fire", left: 218, top: 124, until: 3 },
          { word: "trampoline", left: 250, top: 52, until: 5 },
        ].map((plan) => (
          <span
            style={`position:absolute;left:${plan.left}px;top:${plan.top}px;font-size:13px;line-height:1;white-space:nowrap`}
          >
            {plan.word}
            <span style={crossed(s.visits >= plan.until)} />
          </span>
        ))}
        <span style="position:absolute;left:240px;top:204px;font-size:12px;line-height:1">
          flat bit ✓
        </span>
        {s.visits >= 4
          ? (
            <div style="position:absolute;left:250px;top:148px;width:64px;height:50px">
              <svg viewBox="0 0 64 50" width="64" height="50">
                {/* The ramp that belongs to a different machine. */}
                <path d="M4 48 H60 V8 Z" fill="#3f7cac" />
                <path
                  d="M16 48 V40 M30 48 V30 M44 48 V20"
                  stroke="#2c5a80"
                  stroke-width="3"
                />
              </svg>
            </div>
          )
          : null}
        <div
          style={`position:absolute;left:150px;top:${
            s.beat >= 2 ? 40 : -110
          }px;width:104px;height:96px;padding:10px;box-sizing:border-box;background-color:#ffe45c;box-shadow:3px 4px 0px rgba(60,40,10,0.3);font-size:15px;line-height:1.15;z-index:6;transition:top ${
            s.beat >= 2 ? "380ms ease-in 900ms" : "300ms ease-in"
          }`}
        >
          {excuse(s.visits)}
        </div>
        <div style={landing(s.door, "#8c6433", 34)} />
        <div style={track}>
          {[1, 0].map((side) => (
            <div style={roll(s.visits, side, s.door, x, rolling)}>
              <div
                style={fall(s.visits, side, s.door, 168, "300ms ease-in 150ms")}
              >
                <div style={up(0)}>
                  <div style={down(0)}>
                    <div style={glass(m.coat)} />
                    <div style={face} />
                    <div style={hairdo(m.hair)} />
                  </div>
                </div>
              </div>
            </div>
          ))}
        </div>
        <div style={hand(s.beat)}>
          <svg viewBox="0 0 64 84" width="64" height="84">
            <path
              d="M10 84 V50 C6 38 12 32 20 34 L42 34 C50 34 50 44 42 45 L34 46 C46 48 44 58 36 58 C42 62 38 70 32 69 L36 84 Z"
              fill="#f0b48c"
            />
            <path
              d="M22 46 H34 M22 58 H36 M22 68 H32"
              stroke="#c98560"
              stroke-width="2"
              stroke-linecap="round"
            />
            <rect x="6" y="74" width="34" height="10" fill="#3d8b57" />
          </svg>
        </div>
      </div>
    ),
  };
});

export default Untitled;
