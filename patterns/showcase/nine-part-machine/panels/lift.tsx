/**
 * Kwame's panel: a department store lift with three floors and an operator.
 * The car waits where the last marble got out, so a marble may have to wait.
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

import { down, face, fall, glass, hairdo, roll, track, up } from "../marble.ts";
import {
  type Hand,
  handOf,
  type Height,
  ledge,
  type Marble,
  noMarble,
} from "../panel.ts";

type State = {
  builder: Default<string, "Kwame">;
  marble?: Marble;
  door: Default<number, 108>;

  /** 1 waiting, 2 inside, 3 the wrong floor, 4 the right floor, 5 out. */
  beat: Default<number, 0>;

  /** Floors count from the top: 0, 1 and 2. */
  from: Default<number, 1>;
  car: Default<number, 0>;

  /** The car was already there when this marble rang for it. */
  ready: Default<boolean, false>;
  visits: Default<number, 0>;
  turns: Default<number, 0>;

  /** One row: who turned the crank the last time. */
  hands: Default<Hand[], []>;
};

function floorOf(height: Height): number {
  return height === "high" ? 0 : height === "middle" ? 1 : 2;
}

function heightOf(floor: number): Height {
  return floor === 0 ? "high" : floor === 1 ? "middle" : "low";
}

const take = handler<AdmitsSender<{ marble: Marble }>, State>(
  ({ marble }, s, { issuer }) => {
    for (const h of s.hands.slice()) s.hands.remove(h);
    s.hands.push({ principal: issuer });
    s.marble = marble;
    s.door = ledge(marble.height);
    s.from = floorOf(marble.height);
    s.ready = s.car === s.from;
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

  // It always tries the floor the marble does not want first.
  const wrong = (s.from + 1 + s.visits % 2) % 3;
  if (s.beat === 2) s.car = s.from;
  if (s.beat === 3) s.car = wrong;
  if (s.beat === 4) s.car = 3 - s.from - wrong;
  if (s.beat < 5) return;
  s.marble = {
    run: m.run,
    stop: m.stop,
    height: heightOf(s.car),
    pace: "slow",
    coat: m.coat,
    hair: m.hair,
    pocket: m.pocket,
  };
});

/** What each floor sells. The directory never agrees with the operator. */
function goods(floor: number, visit: number): string {
  const top = [
    "Hats for tall marbles",
    "The complaints orchard",
    "Clouds, seconds",
  ];
  const middle = ["Gloves, single", "Regret", "Hard soft furnishings"];
  const ground = ["Umbrellas for indoors", "Lost property, found", "Stairs"];
  const list = floor === 0 ? top : floor === 1 ? middle : ground;
  return list.at((visit + floor) % 3) ?? "";
}

function says(
  beat: number,
  ready: boolean,
  car: number,
  visit: number,
): string {
  if (beat === 1) {
    return ready
      ? "The lift is already here. Kwame has waited all year for this."
      : "The marble rings. The lift is on another floor, and says so.";
  }
  if (beat === 2) return "Mind the gap. Mind the other gap.";
  if (beat === 3) return `${goods(car, visit)}. Nobody gets out.`;
  if (beat === 4) return `${goods(car, visit)}. This is apparently the one.`;
  if (beat === 5) return "Going up. Or was. The operator bows either way.";
  return "Kwame would like you to know it is not an elevator.";
}

function lamp(on: boolean): string {
  return `width:15px;height:15px;border-radius:50%;box-sizing:border-box;border:2px solid #d9a441;background-color:${
    on ? "#fff1b8" : "#12332c"
  };transition:background-color 120ms linear ${on ? 700 : 100}ms`;
}

/** The car's floor, which is also where its cable ends. */
function car(floor: number, beat: number): string {
  return `position:absolute;left:122px;top:${
    30 + floor * 60 - 220
  }px;width:76px;height:274px;transition:top ${
    beat === 3 ? 1100 : 900
  }ms ease-in-out`;
}

/** Inside, the marble moves with the car and on the same timing. */
function ride(beat: number): string {
  return beat === 2
    ? "10ms linear"
    : `${beat === 3 ? 1100 : 900}ms ease-in-out`;
}

/** Takes the marble to the wrong floor, and then to another one. */
export const Lift = pattern((s: PatternState<State>) => {
  const m = s.marble ?? noMarble();
  const x = s.beat === 5 ? 346 : s.beat >= 2 ? 134 : 58;
  const y = s.beat >= 2 ? 48 + s.car * 60 : s.door;
  const hops = s.beat === 1 ? 1 : 0;
  const rolling = s.beat === 2
    ? `450ms ease-in-out ${s.ready ? 100 : 850}ms`
    : s.beat === 5
    ? "900ms ease-in 150ms"
    : "750ms ease-out";
  const falling = ride(s.beat);
  return {
    title: "Not an Elevator",
    builder: s.builder,
    note: "Going up. Possibly.",
    says: says(s.beat, s.ready, s.car, s.visits),
    sound: s.beat === 1 || s.beat >= 3 ? "ding" : "hum",
    marble: m,
    done: s.beat === 5,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),
    [TITLE]: "Not an Elevator, by Kwame",
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#1d4d43;color:#f3dfae;font-family:Copperplate,Optima,Gill Sans,sans-serif">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <path
              d="M0 22 L24 0 M0 46 L50 0 M0 70 L76 0 M320 22 L296 0 M320 46 L270 0 M320 70 L244 0"
              stroke="#2c6a5d"
              stroke-width="3"
            />
            <rect x="112" y="26" width="96" height="194" fill="#d9a441" />
            <rect x="118" y="32" width="84" height="188" fill="#0b1f1b" />
            <path d="M136 26 L160 2 L184 26 Z" fill="#d9a441" />
            <path d="M144 26 L160 10 L176 26 Z" fill="#1d4d43" />
            <path
              d="M0 76 H112 M0 136 H112 M0 196 H112 M208 76 H320 M208 136 H320 M208 196 H320"
              stroke="#d9a441"
              stroke-width="5"
            />
            <path
              d="M0 82 H112 M0 142 H112 M208 82 H320 M208 142 H320"
              stroke="#12332c"
              stroke-width="6"
            />
            <path
              d="M118 76 h6 M118 136 h6 M118 196 h6 M196 76 h6 M196 136 h6 M196 196 h6"
              stroke="#d9a441"
              stroke-width="5"
            />
          </svg>
        </div>
        {[0, 1, 2].map((floor) => (
          <p
            style={`position:absolute;left:216px;top:${
              36 + floor * 60
            }px;width:100px;margin:0px;font-size:11px;line-height:1.15`}
          >
            <strong style="font-size:15px;color:#ffffff">{2 - floor}</strong>
            {" "}
            {goods(floor, s.visits + 1)}
          </p>
        ))}
        <div
          style={`position:absolute;left:92px;top:${
            s.door - 14
          }px;width:12px;height:12px;border-radius:50%;border:2px solid #d9a441;background-color:${
            s.beat === 1 ? "#ff5a36" : "#12332c"
          };transition:background-color 100ms linear 700ms`}
        />
        <div style="position:absolute;left:8px;top:8px;display:flex;gap:5px;align-items:center">
          <span style={lamp(s.car === 2)} />
          <span style={lamp(s.car === 1)} />
          <span style={lamp(s.car === 0)} />
        </div>
        <div style={car(s.car, s.beat)}>
          <svg viewBox="0 0 76 274" width="76" height="274">
            <path d="M38 0 V214" stroke="#8f7a45" stroke-width="3" />
            <rect x="0" y="214" width="76" height="60" rx="4" fill="#f3dfae" />
            <rect x="0" y="214" width="76" height="8" fill="#b8862f" />
            <rect x="0" y="266" width="76" height="8" fill="#b8862f" />
            <path
              d="M12 226 V262 M64 226 V262"
              stroke="#d9c08a"
              stroke-width="4"
            />
            <path
              d="M52 262 V246 C52 240 62 240 62 246 V262 Z"
              fill="#a32638"
            />
            <circle cx="57" cy="237" r="5" fill="#7a4a2b" />
            <path d="M51 234 H63 V230 H54 V227 H60 V230" fill="#a32638" />
          </svg>
        </div>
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
      </div>
    ),
  };
});

export default Lift;
