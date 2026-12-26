/**
 * Consuelo's panel: a hair salon with one chair. It remembers how many cuts it
 * has given, and never gives the same one twice in a row.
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

type State = {
  builder: Default<string, "Consuelo">;
  marble?: Marble;

  /** How high the opening was that it came through. */
  door: Default<number, 108>;

  /** 1 in, 2 under the dryer, 3 finished, 4 out. */
  beat: Default<number, 0>;

  /** Cuts given, which is also how many stamps are on the loyalty card. */
  visits: Default<number, 0>;
  turns: Default<number, 0>;

  /** One row: who turned the crank the last time. */
  hands: Default<Hand[], []>;
};

/** The sixth cut takes everything off, and then the list starts again. */
function cut(visit: number): Hair {
  const n = visit % 6;
  if (n === 1) return "quiff";
  if (n === 2) return "beehive";
  if (n === 3) return "mohawk";
  if (n === 4) return "perm";
  return n === 5 ? "bob" : "";
}

/** What Consuelo writes on the mirror in lipstick. */
function mirror(beat: number, visit: number): string {
  const n = visit % 6;
  if (beat === 1) return visit === 1 ? "Sit. New?" : "The usual?";
  if (beat === 2) {
    const chat = [
      "Hm.",
      "Hold still.",
      "And your mother?",
      "Going somewhere nice?",
      "No split ends.",
      "No ends at all.",
    ];
    return chat.at(n) ?? "";
  }
  if (beat === 3) {
    const verdicts = [
      "Bald. Very fast.",
      "A quiff!",
      "Taller!",
      "I was angry. It works.",
      "Perm. No refunds.",
      "You look like my aunt.",
    ];
    return verdicts.at(n) ?? "";
  }
  return beat === 4 ? "NEXT!" : "Open";
}

function says(beat: number, visit: number): string {
  const n = visit % 6;
  if (beat === 1) {
    return visit === 1
      ? "The marble has an appointment, apparently."
      : "Consuelo asks if it wants the usual. There has never been a usual.";
  }
  if (beat === 2) return "The dryer comes down. It is hot in there.";
  if (beat === 3) {
    const cuts = [
      "Consuelo has removed everything.",
      "The marble has a quiff now.",
      "The marble has a beehive now. It is taller than the marble.",
      "The marble has a mohawk, and has started standing differently.",
      "The marble has a perm. This cannot be undone.",
      "The marble has a bob and would like to speak to somebody.",
    ];
    return cuts.at(n) ?? "";
  }
  if (beat === 4) return "It leaves no tip. Consuelo writes this down.";
  return "The chair is free.";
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
    pace: "slow",
    coat: m.coat,
    hair: cut(s.visits),
    pocket: m.pocket,
  };
});

/** The dryer hums by moving sideways four times, one element for each move. */
function hum(on: boolean, step: number): string {
  return on
    ? `position:relative;left:${
      step % 2 === 0 ? 3 : -3
    }px;transition:left 90ms linear ${520 + step * 90}ms`
    : "position:relative;left:0px;transition:left 1ms linear";
}

function dryer(down: boolean): string {
  return `position:absolute;left:122px;top:${
    down ? -40 : -128
  }px;width:76px;height:196px;z-index:8;transition:top 520ms ease-in-out`;
}

/** One place on the loyalty card. */
function stamp(at: number, filled: boolean): string {
  return `position:absolute;left:${7 + (at % 3) * 17}px;top:${
    at < 3 ? 15 : 31
  }px;width:13px;height:13px;border-radius:50%;border:1px solid #b7385a;box-sizing:border-box;background-color:${
    filled ? "#b7385a" : "#fff7f0"
  };transition:background-color 200ms linear 700ms`;
}

function bulb(lit: boolean): string {
  return `width:7px;height:7px;border-radius:50%;background-color:${
    lit ? "#fff3a8" : "#d98ba0"
  };transition:background-color 200ms linear 300ms`;
}

/** One row of bulbs above the mirror and one below it, lit in turns. */
function row(top: number): string {
  return `position:absolute;left:212px;top:${top}px;width:96px;display:flex;justify-content:space-between`;
}

function xAt(beat: number): number {
  return beat === 4 ? 344 : 146;
}

/** Gives each marble a new hairdo and sends it out along the floor. */
export const Salon = pattern((s: PatternState<State>) => {
  const m = s.marble ?? noMarble();
  const inChair = s.beat >= 1 && s.beat <= 3;
  const x = xAt(s.beat);
  const y = inChair ? 122 : 168;
  const hops = s.beat >= 3 ? s.visits * 2 + 1 : s.visits * 2;
  const hair: Hair = s.beat >= 3 ? cut(s.visits) : m.hair;
  const rolling = s.beat === 4 ? "950ms ease-in" : "800ms ease-out";
  const falling = s.beat === 4 ? "260ms ease-in 420ms" : "320ms ease-in 380ms";
  return {
    title: "The Usual",
    builder: s.builder,
    note: "By appointment only.",
    says: says(s.beat, s.visits),
    sound: s.beat === 2 ? "hum" : s.beat === 3 ? "ding" : "roll",
    marble: m,
    done: s.beat === 4,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),
    [TITLE]: "The Usual, by Consuelo",
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#f6a9bb;color:#7b2d3f;font-family:Georgia,serif">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <rect x="0" y="0" width="320" height="14" fill="#e4572e" />
            <path
              d="M0 14 A16 12 0 0 0 32 14 A16 12 0 0 0 64 14 A16 12 0 0 0 96 14 A16 12 0 0 0 128 14 A16 12 0 0 0 160 14 A16 12 0 0 0 192 14 A16 12 0 0 0 224 14 A16 12 0 0 0 256 14 A16 12 0 0 0 288 14 A16 12 0 0 0 320 14 Z"
              fill="#e4572e"
            />
            <rect x="0" y="196" width="320" height="24" fill="#fdf0e6" />
            <path
              d="M14 204 l8 3 l-5 5 Z M52 212 l9 -4 l2 6 Z M96 203 l7 1 l-3 7 Z M150 211 l10 -2 l-3 6 Z M232 204 l8 2 l-6 6 Z M280 211 l9 -5 l3 6 Z M302 202 l7 3 l-6 4 Z"
              fill="#e4572e"
            />
            <path
              d="M32 211 l7 -3 l1 6 Z M74 205 l8 1 l-5 5 Z M120 208 l7 2 l-6 4 Z M178 204 l8 4 l-8 2 Z M206 212 l7 -5 l3 5 Z M258 206 l8 -2 l-2 7 Z"
              fill="#2f7f79"
            />
            <rect x="152" y="166" width="16" height="26" fill="#94b7ba" />
            <rect x="130" y="190" width="60" height="7" rx="3" fill="#7b2d3f" />
            <path
              d="M112 104 C112 96 126 96 126 104 V150 H192 C200 150 200 166 192 166 H124 C114 166 112 160 112 152 Z"
              fill="#2f7f79"
            />
            <path
              d="M116 108 V150"
              stroke="#5fb0a6"
              stroke-width="3"
              stroke-linecap="round"
            />
            <rect
              x="206"
              y="30"
              width="108"
              height="86"
              rx="12"
              fill="#7b2d3f"
            />
            <rect x="214" y="44" width="92" height="58" rx="6" fill="#e6f3f1" />
            <path
              d="M224 98 L252 48 M236 98 L264 48"
              stroke="#ffffff"
              stroke-width="6"
            />
          </svg>
        </div>
        <div style={row(34)}>
          {[1, 2, 3, 4, 5, 6, 7].map((n) => (
            <span style={bulb((s.turns + n) % 2 === 1)} />
          ))}
        </div>
        <div style={row(105)}>
          {[1, 2, 3, 4, 5, 6, 7].map((n) => (
            <span style={bulb((s.turns + n) % 2 === 0)} />
          ))}
        </div>
        <p style="position:absolute;left:214px;top:44px;width:92px;height:58px;margin:0px;display:flex;align-items:center;justify-content:center;text-align:center;font-family:Snell Roundhand,Brush Script MT,cursive;font-weight:700;font-size:15px;line-height:1.05;color:#c81d4e">
          {mirror(s.beat, s.visits)}
        </p>
        <p style="position:absolute;left:10px;top:30px;width:100px;margin:0px;font-size:19px;line-height:0.95;font-style:italic;font-weight:700">
          Salon Consuelo
        </p>
        <div style="position:absolute;left:236px;top:134px;width:62px;height:50px;background-color:#fff7f0;box-shadow:2px 2px 0px #d9758d">
          <span style="position:absolute;left:0px;top:2px;width:62px;text-align:center;white-space:nowrap;font-size:8px;line-height:1.3">
            6th cut free
          </span>
          {[0, 1, 2, 3, 4, 5].map((at) => (
            <span
              style={stamp(
                at,
                s.visits % 6 > at || (s.visits > 0 && s.visits % 6 === 0),
              )}
            />
          ))}
        </div>
        <div style={landing(s.door, "#7b2d3f", 60)} />
        <div style={dryer(s.beat === 2)}>
          <div style={hum(s.beat === 2, 0)}>
            <div style={hum(s.beat === 2, 1)}>
              <div style={hum(s.beat === 2, 2)}>
                <div style={hum(s.beat === 2, 3)}>
                  <svg viewBox="0 0 76 196" width="76" height="196">
                    <path d="M38 0 V126" stroke="#7b2d3f" stroke-width="5" />
                    <path
                      d="M4 190 C2 140 18 122 38 122 C58 122 74 140 72 190 Z"
                      fill="#cfe3e4"
                    />
                    <path
                      d="M52 128 C66 138 68 160 67 190 L72 190 C74 146 64 130 52 128 Z"
                      fill="#94b7ba"
                    />
                    <path
                      d="M14 172 C14 150 20 140 28 135"
                      stroke="#ffffff"
                      stroke-width="5"
                      stroke-linecap="round"
                      fill="none"
                    />
                    <rect
                      x="0"
                      y="186"
                      width="76"
                      height="10"
                      rx="5"
                      fill="#e4572e"
                    />
                    <circle cx="38" cy="120" r="8" fill="#e4572e" />
                  </svg>
                </div>
              </div>
            </div>
          </div>
        </div>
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

export default Salon;
