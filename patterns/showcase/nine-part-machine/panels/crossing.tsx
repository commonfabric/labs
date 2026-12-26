/**
 * Tove's panel: a crossing in a small boat. Every marble makes the sea a little
 * higher, and the wind keeps the hair of each one, which the fish then wear.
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
import {
  type Hair,
  type Hand,
  handOf,
  ledge,
  type Marble,
  noMarble,
} from "../panel.ts";

/** Hair the sea has kept. A fish has it on. */
interface Catch {
  hair: Hair;
}

type State = {
  builder: Default<string, "Tove">;
  marble?: Marble;
  door: Default<number, 108>;

  /** 1 aboard, 2 halfway, 3 the wind, 4 ashore. */
  beat: Default<number, 0>;

  /** How far the sea has risen, from 0 to 4. The fifth marble finds the plug. */
  tide: Default<number, 0>;
  caught: Default<Catch[], []>;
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
    s.tide = s.visits % 5;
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
  if (s.beat === 3 && m.hair !== "" && m.hair !== "wet") {
    const oldest = s.caught.at(0);
    if (s.caught.length > 2 && oldest !== undefined) s.caught.remove(oldest);
    s.caught.push({ hair: m.hair });
  }
  if (s.beat < 4) return;
  s.marble = {
    run: m.run,
    stop: m.stop,
    height: s.tide < 2 ? "low" : s.tide < 4 ? "middle" : "high",
    pace: "slow",
    coat: m.coat,
    hair: "wet",
    pocket: m.pocket,
  };
});

function says(beat: number, tide: number, visit: number, hair: Hair): string {
  if (beat === 1) {
    if (visit === 1) {
      return "The marble boards. Tove does not say how deep it is.";
    }
    return tide === 0
      ? "Somebody has found the plug. The sea starts again."
      : "The sea is one marble higher than last time.";
  }
  if (beat === 2) return "Halfway. The marble has never been a boat person.";
  if (beat === 3) {
    return hair === "" || hair === "wet"
      ? "The wind looks for some hair, and leaves it at a look."
      : `The wind takes the ${hair}. A fish has wanted one for ages.`;
  }
  if (beat === 4) return "Land. The marble dries off by continuing.";
  return "Tove cut the sea from one piece of linoleum. It took a while.";
}

function water(tide: number): number {
  return 172 - tide * 13;
}

/** Each strip of waves slides back and forth against the one behind it. */
function wave(tide: number, back: boolean, turns: number): string {
  const x = back === (turns % 2 === 0) ? -8 : -40;
  return `position:absolute;left:${x}px;top:${
    water(tide) - (back ? 14 : 0)
  }px;width:400px;height:140px;z-index:${
    back ? 1 : 7
  };transition:left 1000ms ease-in-out,top 1400ms ease-in-out`;
}

function boatX(beat: number): number {
  return beat === 0 || beat === 1 ? 34 : beat === 4 ? 214 : 116;
}

function boat(beat: number, tide: number): string {
  return `position:absolute;left:${boatX(beat)}px;top:${
    water(tide) - 78
  }px;width:86px;height:96px;z-index:6;transition:left ${
    beat === 1 ? "500ms" : "1000ms"
  } ease-in-out,top 1400ms ease-in-out`;
}

/** The hair leaves the marble's head, goes up, and is not seen again. */
function gust(gone: boolean, tide: number): string {
  return gone
    ? `position:absolute;left:330px;top:-30px;z-index:9;transition:left 1000ms ease-in 150ms,top 1000ms ease-out 150ms`
    : `position:absolute;left:137px;top:${
      water(tide) - 40
    }px;opacity:0;z-index:9;transition:left 1ms linear,top 1ms linear`;
}

/** Fish keep to their own depth, and come up when the boat passes. */
function fish(at: number, tide: number, turns: number): string {
  const x = at === 0 ? 236 : at === 1 ? 20 : 128;
  const up = (turns + at) % 3 === 0;
  return `position:absolute;left:${x + (up ? 8 : 0)}px;top:${
    water(tide) + (up ? 2 : 16)
  }px;width:64px;height:44px;z-index:8;transition:left 900ms ease-in-out,top 900ms ease-in-out ${
    at * 120
  }ms`;
}

/** Sails each marble across and returns it without its hair. */
export const Crossing = pattern((s: PatternState<State>) => {
  const m = s.marble ?? noMarble();
  const x = s.beat === 4 ? 346 : boatX(s.beat) + 38;
  const y = s.beat === 4 ? ledgeOut(s.tide) : water(s.tide) - 32;
  const hops = s.beat === 1 ? 1 : 0;
  const hair: Hair = s.beat >= 3 ? "wet" : m.hair;
  const rolling = s.beat === 4
    ? "1100ms ease-in"
    : s.beat === 1
    ? "700ms ease-out"
    : "1000ms ease-in-out";
  const falling = s.beat === 4
    ? "300ms ease-out 700ms"
    : "700ms ease-in-out 200ms";
  return {
    title: "The Crossing",
    builder: s.builder,
    note: "Bring a towel.",
    says: says(s.beat, s.tide, s.visits, m.hair),
    sound: s.beat === 3 ? "wind" : "splash",
    marble: m,
    done: s.beat === 4,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),
    [TITLE]: "The Crossing, by Tove",
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#f3e7cf;color:#12343b">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <circle cx="246" cy="58" r="34" fill="#e4572e" />
            <path
              d="M212 48 h26 M218 58 h16 M214 68 h36 M224 78 h20 M250 40 h22"
              stroke="#f3e7cf"
              stroke-width="3"
              stroke-linecap="round"
            />
            <path
              d="M196 20 l12 8 M190 58 h-14 M196 92 l-12 8 M246 12 v-10 M292 26 l10 -8 M304 58 h12 M292 92 l12 8"
              stroke="#e4572e"
              stroke-width="4"
              stroke-linecap="round"
            />
            <path
              d="M18 34 C30 24 40 30 46 34 C56 24 74 26 78 38 H14 Z M92 22 C100 14 112 16 116 24 H88 Z"
              fill="#12343b"
            />
            <path
              d="M26 33 h14 M52 33 h16 M98 21 h10"
              stroke="#f3e7cf"
              stroke-width="2"
            />
            <path
              d="M120 58 q7 -7 12 0 q6 -7 13 0 M150 40 q6 -6 10 0 q5 -6 11 0"
              stroke="#12343b"
              stroke-width="3"
              fill="none"
            />
          </svg>
        </div>
        <div style={wave(s.tide, true, s.turns)}>
          <svg viewBox="0 0 400 140" width="400" height="140">
            <path
              d="M0 12 Q10 0 20 12 T40 12 T60 12 T80 12 T100 12 T120 12 T140 12 T160 12 T180 12 T200 12 T220 12 T240 12 T260 12 T280 12 T300 12 T320 12 T340 12 T360 12 T380 12 T400 12 V140 H0 Z"
              fill="#5b9a9b"
            />
          </svg>
        </div>
        <div style={boat(s.beat, s.tide)}>
          <svg viewBox="0 0 86 96" width="86" height="96">
            <path d="M30 4 V74" stroke="#12343b" stroke-width="4" />
            <path d="M26 8 L26 58 L4 58 Z" fill="#e4572e" />
            <path
              d="M22 26 L22 52 M16 40 V52"
              stroke="#f3e7cf"
              stroke-width="2"
            />
            <path
              d="M2 72 H84 C80 90 72 96 60 96 H24 C12 96 6 88 2 72 Z"
              fill="#12343b"
            />
            <path
              d="M12 80 H74 M18 87 H66"
              stroke="#f3e7cf"
              stroke-width="2"
            />
          </svg>
        </div>
        <div style={wave(s.tide, false, s.turns)}>
          <svg viewBox="0 0 400 140" width="400" height="140">
            <path
              d="M0 12 Q10 0 20 12 T40 12 T60 12 T80 12 T100 12 T120 12 T140 12 T160 12 T180 12 T200 12 T220 12 T240 12 T260 12 T280 12 T300 12 T320 12 T340 12 T360 12 T380 12 T400 12 V140 H0 Z"
              fill="#12343b"
            />
            <path
              d="M10 26 q10 -8 20 0 M50 34 q10 -8 20 0 M96 24 q10 -8 20 0 M140 36 q10 -8 20 0 M186 26 q10 -8 20 0 M230 36 q10 -8 20 0 M276 25 q10 -8 20 0 M320 35 q10 -8 20 0 M360 25 q10 -8 20 0 M28 50 q10 -8 20 0 M84 54 q10 -8 20 0 M130 58 q10 -8 20 0 M206 52 q10 -8 20 0 M262 56 q10 -8 20 0 M340 54 q10 -8 20 0"
              stroke="#f3e7cf"
              stroke-width="2.5"
              stroke-linecap="round"
              fill="none"
            />
          </svg>
        </div>
        {s.caught.map((x) => (
          <div
            style={fish(
              s.caught.findIndex((y) => y === x),
              s.tide,
              s.turns,
            )}
          >
            <svg viewBox="0 0 64 44" width="64" height="44">
              <path
                d="M8 26 C16 12 38 12 48 26 L62 16 V38 L48 28 C38 42 16 42 8 26 Z"
                fill="#e4572e"
              />
              <circle cx="19" cy="24" r="3" fill="#f3e7cf" />
              <path
                d="M28 18 q6 8 0 16 M36 19 q6 7 0 14"
                stroke="#f3e7cf"
                stroke-width="2"
                fill="none"
              />
            </svg>
            <div style="position:absolute;left:10px;top:10px">
              <div style={hairdo(x.hair)} />
            </div>
          </div>
        ))}
        <div style={gust(s.beat === 3, s.tide)}>
          <div style={hairdo(s.beat === 3 ? m.hair : "")} />
        </div>
        <div style={landing(s.door, "#12343b", 34)} />
        <div style={track}>
          {[1, 0].map((side) => (
            <div style={roll(s.visits, side, s.door, x, rolling)}>
              <div style={fall(s.visits, side, s.door, y, falling)}>
                <div style={up(hops)}>
                  <div style={down(hops)}>
                    <div style={glass(m.coat)} />
                    <div style={face} />
                    <div style={hairdo(hair)} />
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

function ledgeOut(tide: number): number {
  return ledge(tide < 2 ? "low" : tide < 4 ? "middle" : "high");
}

export default Crossing;
