/**
 * Inès's panel: a museum of the marbles that have been to this museum. The
 * collection holds four portraits, and the oldest one goes on loan.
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
  paint,
  roll,
  track,
  up,
} from "../marble.ts";
import {
  type Coat,
  type Hair,
  type Hand,
  handOf,
  ledge,
  type Marble,
  noMarble,
} from "../panel.ts";

interface Portrait {
  run: number;
  coat: Coat;
  hair: Hair;
  pocket: string;
}

type State = {
  builder: Default<string, "In\u00E8s">;
  marble?: Marble;
  door: Default<number, 108>;

  /** 1 in, 2 has its picture taken, 3 reads the label, 4 out by the shop. */
  beat: Default<number, 0>;
  portraits: Default<Portrait[], []>;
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
  if (s.beat === 2) {
    const oldest = s.portraits.at(0);
    if (s.portraits.length > 3 && oldest !== undefined) {
      s.portraits.remove(oldest);
    }
    s.portraits.push({
      run: m.run,
      coat: m.coat,
      hair: m.hair,
      pocket: m.pocket,
    });
  }
  if (s.beat < 4) return;
  s.marble = {
    run: m.run,
    stop: m.stop,
    height: "middle",
    pace: "slow",
    coat: m.coat,
    hair: m.hair,
    pocket: m.pocket === "" ? "a postcard of itself" : m.pocket,
  };
});

/** The label under the new portrait. */
function label(run: number, hair: Hair, pocket: string): string {
  const head = hair === "wet"
    ? "Hair lost at sea."
    : hair === ""
    ? "Bald, by choice."
    : `Hair: ${hair}, artist unknown.`;
  const hands = pocket === "" ? "Carrying nothing." : `Carrying ${pocket}.`;
  return `Marble No. ${run}. Glass. ${head} ${hands}`;
}

function says(beat: number, visit: number): string {
  if (beat === 1) {
    return visit === 1
      ? "The museum opens. The collection is empty, and very well lit."
      : "The marble is asked not to roll. It does its best.";
  }
  if (beat === 2) return "Hold that expression. It has only the one.";
  if (beat === 3) {
    return visit > 4
      ? "In\u00E8s hangs it on the left. The oldest marble is on loan to Leeds."
      : "In\u00E8s hangs it on the wall and writes the label.";
  }
  if (beat === 4) return "Out through the gift shop, like everybody.";
  return "Silence. Something is about to be acquired.";
}

function frame(at: number): string {
  return `position:absolute;left:${
    14 + at * 58
  }px;top:26px;width:48px;height:62px;box-sizing:border-box;border:4px solid ${
    at % 2 === 0 ? "#b8902f" : "#1c1c1c"
  };background-color:#e8ece9;transition:left 700ms ease-in-out,border-color 700ms linear`;
}

/** White over everything for a tenth of a second. */
function flash(on: boolean, part: "comes" | "goes"): string {
  const base = "position:absolute;left:0px;top:0px;width:320px;height:220px;";
  if (part === "comes") {
    return `${base}z-index:15;opacity:${
      on ? 1 : 0
    };transition:opacity 1ms linear ${on ? 250 : 0}ms;`;
  }
  return `${base}background-color:#ffffff;opacity:${
    on ? 0 : 1
  };transition:opacity ${on ? "420ms ease-out 330ms" : "1ms linear 20ms"}`;
}

/** Adds the marble to the collection, and sells it a postcard. */
export const Museum = pattern((s: PatternState<State>) => {
  const m = s.marble ?? noMarble();
  const x = s.beat === 4 ? 346 : s.beat === 3 ? 96 : 56;
  const hops = s.beat >= 3 ? 1 : 0;
  const rolling = s.beat === 4 ? "1300ms ease-in" : "900ms ease-out";
  return {
    title: "The Permanent Collection",
    builder: s.builder,
    note: "Silence, please. Exit through the gift shop.",
    says: says(s.beat, s.visits),
    sound: s.beat === 2 ? "flick" : s.beat === 4 ? "ding" : "nothing",
    marble: m,
    done: s.beat === 4,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),

    portraits: s.portraits,
    [TITLE]: "The Permanent Collection, by In\u00E8s",
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#f4f4f1;color:#1c1c1c;font-family:Didot,Bodoni MT,Georgia,serif">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <path d="M0 0 H320 V6 H0 Z" fill="#d9d9d4" />
            <path
              d="M38 6 l-10 10 h20 Z M96 6 l-10 10 h20 Z M154 6 l-10 10 h20 Z M212 6 l-10 10 h20 Z"
              fill="#1c1c1c"
            />
            <path
              d="M28 16 L4 100 H72 L48 16 Z M86 16 L62 100 H130 L106 16 Z M144 16 L120 100 H188 L164 16 Z M202 16 L178 100 H246 L222 16 Z"
              fill="#fffdf0"
            />
            <path d="M0 196 H320 V220 H0 Z" fill="#c9c6bd" />
            <path d="M0 190 H320 V197 H0 Z" fill="#ffffff" />
            <path
              d="M256 220 V96 C256 66 312 66 312 96 V220 Z"
              fill="#c22f4e"
            />
            <path
              d="M264 220 V100 C264 78 304 78 304 100 V220 Z"
              fill="#6e1429"
            />
            <path
              d="M30 196 V160 M108 196 V160"
              stroke="#b8902f"
              stroke-width="4"
              stroke-linecap="round"
            />
            <circle cx="30" cy="158" r="4" fill="#b8902f" />
            <circle cx="108" cy="158" r="4" fill="#b8902f" />
          </svg>
        </div>
        <p style="position:absolute;left:250px;top:40px;width:68px;margin:0px;text-align:center;font-size:13px;line-height:1;font-style:italic;color:#c22f4e">
          Gift shop
        </p>
        {s.portraits.map((x) => (
          <div style={frame(s.portraits.findIndex((y) => y === x))}>
            <div style="position:absolute;left:6px;top:22px">
              <div style="position:relative;width:28px;height:28px">
                <div style={glass(x.coat)} />
                <div style={face} />
                <div style={hairdo(x.hair)} />
              </div>
            </div>
            <span style="position:absolute;left:0px;top:59px;width:40px;text-align:center;font-size:9px;line-height:1">
              No. {x.run}
            </span>
          </div>
        ))}
        <p
          style={`position:absolute;left:124px;top:102px;width:122px;margin:0px;padding:7px 9px;box-sizing:border-box;background-color:#ffffff;box-shadow:1px 2px 0px #c9c6bd;font-size:11px;line-height:1.3;opacity:${
            s.beat >= 3 ? 1 : 0
          };transition:opacity 260ms linear`}
        >
          {label(m.run, m.hair, m.pocket)}
        </p>
        <div style="position:absolute;left:270px;top:112px;width:28px;height:62px;display:flex;flex-direction:column;gap:3px">
          {[0, 1, 2].map((n) => (
            <div
              style={`width:28px;height:18px;box-sizing:border-box;padding:4px 9px;background-color:#ffffff;opacity:${
                s.visits > n ? 1 : 0.25
              };transition:opacity 300ms linear`}
            >
              <div
                style={`width:10px;height:10px;border-radius:50%;background-color:${
                  paint(m.coat)
                }`}
              />
            </div>
          ))}
        </div>
        <div style={landing(s.door, "#1c1c1c", 26)} />
        <div style={track}>
          {[1, 0].map((side) => (
            <div style={roll(s.visits, side, s.door, x, rolling)}>
              <div
                style={fall(s.visits, side, s.door, 162, "300ms ease-in 150ms")}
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
        {/* The rope goes in front of whatever is on show. */}
        <div style="position:absolute;left:30px;top:160px;width:78px;height:30px;z-index:7">
          <svg viewBox="0 0 78 30" width="78" height="30">
            <path
              d="M0 4 C20 24 58 24 78 4"
              stroke="#c22f4e"
              stroke-width="5"
              fill="none"
            />
          </svg>
        </div>
        <div style={flash(s.beat === 2, "comes")}>
          <div style={flash(s.beat === 2, "goes")} />
        </div>
      </div>
    ),
  };
});

export default Museum;
