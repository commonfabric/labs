/**
 * Dmitri's panel, written from his sentence "The marble has to persuade an
 * owl." The owl remembers how many marbles have talked their way past it.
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
  builder: Default<string, "Dmitri">;
  marble?: Marble;

  /** How high the opening was that it came through. */
  door: Default<number, 108>;

  /** 1 stopped, 2 a claim, 3 a doubt, 4 a better claim, 5 let through. */
  beat: Default<number, 0>;
  visits: Default<number, 0>;
  turns: Default<number, 0>;

  /** One row: who turned the crank the last time. */
  hands: Default<Hand[], []>;
};

/** Conversations with the first seven marbles. Later ones get the last. */
function line(visit: number, beat: number): string {
  const n = visit > 7 ? 7 : visit;
  const first = [
    "Who?",
    "A marble. May I come past?",
    "Give me one good reason.",
    "I can't stop. I'm round.",
    "That is honest. Pass.",
  ];
  const second = [
    "You again.",
    "You're thinking of the other marble.",
    "It promised to write.",
    "It has no hands.",
    "Nor have I. Pass.",
  ];
  const third = [
    "Password.",
    "There's a password?",
    "There is now.",
    "Is it \u201Cpassword\u201D?",
    "I shall have to change it. Pass.",
  ];
  const fourth = [
    "We're closed.",
    "You're an owl. It's night.",
    "Then we have just opened.",
    "So I'm your first customer.",
    "Fourth. But pass.",
  ];
  const fifth = [
    "Tell me something I don't know.",
    "There's a leaf on your head.",
    "Since when?",
    "Since the first marble.",
    "Four marbles let me talk like that. Pass.",
  ];
  const sixth = [
    "I'm not guarding anything, you know.",
    "I know. I looked round the side.",
    "Then why do you all stop?",
    "You seem to like the company.",
    "\u2026Take your time.",
  ];
  const later = [
    "Ah. There you are.",
    "Here I am.",
    "What is it like out there?",
    "Mostly downhill.",
    "Lovely. Off you go.",
  ];
  const script = n === 1
    ? first
    : n === 2
    ? second
    : n === 3
    ? third
    : n === 4
    ? fourth
    : n === 5
    ? fifth
    : n === 6
    ? sixth
    : later;
  return script.at(beat - 1) ?? "";
}

/** The owl speaks on turns 1, 3 and 5, and its last line stays up. */
function owlLine(visit: number, beat: number): string {
  if (beat === 0) return "";
  return line(visit, beat >= 5 ? 5 : beat >= 3 ? 3 : 1);
}

function marbleLine(visit: number, beat: number): string {
  if (beat < 2) return "";
  return line(visit, beat >= 4 ? 4 : 2);
}

function says(beat: number, visit: number): string {
  if (beat === 0) return "The owl is asleep, or is being clever.";
  return `The ${beat % 2 === 1 ? "owl" : "marble"} says: ${line(visit, beat)}`;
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
  if (m === undefined || s.beat >= 5) throw new Error("No marble here.");
  s.beat = s.beat + 1;
  s.turns = s.turns + 1;
  if (s.beat < 5) return;
  s.marble = {
    run: m.run,
    stop: m.stop,
    height: "low",
    pace: "steady",
    coat: m.coat,
    hair: m.hair,
    pocket: m.pocket,
  };
});

/** Where the pupils look: at the marble, at the sky, or after the marble. */
function gaze(beat: number): string {
  const x = beat === 5 ? 15 : beat === 0 ? 11 : beat === 3 ? 6 : 4;
  const y = beat === 0 ? 14 : beat === 3 ? 13 : 17;
  return `position:absolute;left:${x}px;top:${y}px;width:17px;height:17px;border-radius:50%;background-color:#14131a;transition:left ${
    beat === 5 ? "900ms" : "260ms"
  } ease-in-out,top 260ms ease-in-out`;
}

/** How far the upper eyelid is down, in pixels of a 40 pixel eye. */
function lid(beat: number): string {
  const drop = beat === 0 ? 40 : beat === 3 ? 17 : beat === 4 ? 12 : 3;
  return `position:absolute;left:0px;top:0px;width:40px;height:${drop}px;background-color:#8a4b2a;transition:height 240ms ease-in-out`;
}

/** Comes down and goes up again within one turn. */
function blink(turns: number): string {
  return turns % 2 === 1
    ? "position:absolute;left:0px;top:40px;width:40px;height:40px;background-color:#8a4b2a;transition:top 210ms linear 620ms"
    : "position:absolute;left:0px;top:-40px;width:40px;height:40px;background-color:#8a4b2a;transition:top 210ms linear 620ms";
}

function eye(left: number): string {
  return `position:absolute;left:${left}px;top:26px;width:40px;height:40px;border-radius:50%;overflow:hidden;background-color:#ffd23f`;
}

/** The head leans toward whoever is talking. */
function lean(beat: number): string {
  const x = beat === 1 ? -8 : beat === 3 ? 7 : beat === 5 ? 10 : -4;
  const y = beat === 1 ? 6 : beat === 2 ? 3 : beat === 0 ? 5 : 0;
  return `position:absolute;left:${182 + x}px;top:${
    20 + y
  }px;width:124px;height:96px;transition:left 420ms ease-in-out,top 420ms ease-in-out`;
}

/** The leaf stays on the owl's head until the fifth marble mentions it. */
function leaf(visit: number, beat: number): string {
  const gone = visit > 5 || (visit === 5 && beat === 5);
  return `position:absolute;left:${gone ? 210 : 226}px;top:${
    gone ? 178 : 10
  }px;width:30px;height:20px;z-index:4;transition:top 1400ms ease-in 300ms,left 1400ms ease-in-out 300ms`;
}

function bubble(shown: boolean, wait: string): string {
  return `opacity:${shown ? 1 : 0};transition:opacity 160ms linear ${wait}`;
}

/** Keeps the bar down until the owl has been given two reasons. */
export const Persuasion = pattern((s: PatternState<State>) => {
  const m = s.marble ?? noMarble();
  const x = s.beat === 5 ? 346 : 118;
  const hops = s.beat >= 4 ? 2 : s.beat >= 2 ? 1 : 0;
  const rolling = s.beat === 5 ? "1100ms ease-in 550ms" : "800ms ease-out";
  return {
    title: "The Marble Has to Persuade an Owl",
    builder: s.builder,
    note: "The marble has to persuade an owl.",
    says: says(s.beat, s.visits),
    sound: s.beat === 5 ? "hoot" : s.beat % 2 === 1 ? "low hoot" : "squeak",
    marble: m,
    done: s.beat === 5,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),
    [TITLE]: "The Marble Has to Persuade an Owl, by Dmitri",
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#1c2454;color:#1c2454;font-family:Futura,Avenir Next,Century Gothic,sans-serif">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <circle cx="170" cy="34" r="19" fill="#f4e9c8" />
            <circle cx="178" cy="29" r="17" fill="#1c2454" />
            <circle cx="16" cy="150" r="1.5" fill="#f4e9c8" />
            <circle cx="60" cy="14" r="1.5" fill="#f4e9c8" />
            <circle cx="308" cy="16" r="2" fill="#f4e9c8" />
            <circle cx="296" cy="52" r="1.2" fill="#f4e9c8" />
            <circle cx="150" cy="84" r="1.5" fill="#f4e9c8" />
            <circle cx="172" cy="124" r="1.2" fill="#f4e9c8" />
            <path d="M0 196 H320 V220 H0 Z" fill="#0f1538" />
            {/* The branch, and the post that holds it up. */}
            <path
              d="M320 150 C280 146 220 156 168 150 L166 143 C220 146 270 138 320 140 Z"
              fill="#4b2f27"
            />
            <path
              d="M300 142 C306 170 300 190 304 196 H320 V140 Z"
              fill="#4b2f27"
            />
            {/* Body, wings and feet. */}
            <path
              d="M196 96 C192 134 214 150 244 150 C274 150 296 134 292 96 Z"
              fill="#a85f35"
            />
            <path
              d="M214 104 C212 132 226 146 244 146 C262 146 276 132 274 104 Z"
              fill="#f0c48a"
            />
            <path
              d="M226 116 l6 6 l6 -6 M240 116 l6 6 l6 -6 M233 128 l6 6 l6 -6 M247 128 l6 6 l6 -6"
              stroke="#a85f35"
              stroke-width="2.5"
              fill="none"
            />
            <path
              d="M196 92 C186 110 192 138 208 144 C206 126 206 112 208 98 Z"
              fill="#8a4b2a"
            />
            <path
              d="M292 92 C302 110 296 138 280 144 C282 126 282 112 280 98 Z"
              fill="#8a4b2a"
            />
            <path
              d="M226 146 v10 M232 146 v11 M238 146 v10 M252 146 v10 M258 146 v11 M264 146 v10"
              stroke="#ffb020"
              stroke-width="4"
              stroke-linecap="round"
            />
          </svg>
        </div>
        <div style={lean(s.beat)}>
          <div style="position:absolute;left:0px;top:0px;width:124px;height:96px">
            <svg viewBox="0 0 124 96" width="124" height="96">
              <path
                d="M8 2 C26 10 40 14 62 14 C84 14 98 10 116 2 C120 22 122 40 118 56 C112 82 88 92 62 92 C36 92 12 82 6 56 C2 40 4 22 8 2 Z"
                fill="#a85f35"
              />
              <circle cx="38" cy="46" r="27" fill="#f0c48a" />
              <circle cx="86" cy="46" r="27" fill="#f0c48a" />
            </svg>
          </div>
          {[18, 66].map((x) => (
            <div style={eye(x)}>
              <div style={gaze(s.beat)}>
                <div style="position:absolute;left:4px;top:3px;width:5px;height:5px;border-radius:50%;background-color:#ffffff" />
              </div>
              <div style={lid(s.beat)} />
              <div style={blink(s.turns)} />
            </div>
          ))}
          <div style="position:absolute;left:53px;top:56px;width:18px;height:22px">
            <svg viewBox="0 0 18 22" width="18" height="22">
              <path d="M9 0 C16 4 18 12 9 22 C0 12 2 4 9 0 Z" fill="#ffb020" />
            </svg>
          </div>
        </div>
        <div style={leaf(s.visits, s.beat)}>
          <svg viewBox="0 0 30 20" width="30" height="20">
            <path d="M2 16 C4 4 16 0 28 4 C26 16 14 20 2 16 Z" fill="#6cc04a" />
            <path
              d="M2 16 C10 12 18 8 26 5"
              stroke="#3f8a2b"
              stroke-width="1.5"
              fill="none"
            />
          </svg>
        </div>
        {/* The bar. After the sixth marble the owl stops putting it down. */}
        <div
          style={`position:absolute;left:158px;top:${
            s.beat === 5 || s.visits > 6 ? 70 : 150
          }px;width:9px;height:46px;border-radius:4px;overflow:hidden;background-color:#f4e9c8;z-index:3;transition:top 420ms ease-in-out 200ms`}
        >
          <div style="height:9px;background-color:#e4422e" />
          <div style="height:9px;margin-top:9px;background-color:#e4422e" />
          <div style="height:9px;margin-top:9px;background-color:#e4422e" />
        </div>
        <div style="position:absolute;left:153px;top:118px;width:19px;height:36px;border-radius:4px;background-color:#4b2f27;z-index:4" />
        <p
          style={`position:absolute;left:12px;top:12px;width:134px;margin:0px;padding:8px 10px;box-sizing:border-box;border-radius:14px 14px 2px 14px;background-color:#ffd23f;font-size:14px;line-height:1.2;font-weight:700;z-index:6;${
            bubble(s.beat >= 1, s.beat === 1 ? "650ms" : "0ms")
          }`}
        >
          {owlLine(s.visits, s.beat)}
        </p>
        <p
          style={`position:absolute;left:12px;top:94px;width:134px;margin:0px;padding:8px 10px;box-sizing:border-box;border-radius:14px 14px 14px 2px;background-color:#ffffff;font-size:13px;line-height:1.2;z-index:6;${
            bubble(s.beat >= 2, "60ms")
          }`}
        >
          {marbleLine(s.visits, s.beat)}
        </p>
        <div style={landing(s.door, "#4b2f27", 30)} />
        <div style={track}>
          {[1, 0].map((side) => (
            <div style={roll(s.visits, side, s.door, x, rolling)}>
              <div
                style={fall(s.visits, side, s.door, 168, "280ms ease-in 60ms")}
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

export default Persuasion;
