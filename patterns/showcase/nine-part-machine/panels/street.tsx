/**
 * Juno's panel. Juno is eight. It is a street with four plots, and the marble
 * calls at each one. Anything can be built on a plot, and every building
 * remembers who has been.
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
import { type Hand, handOf, ledge, type Marble, noMarble } from "../panel.ts";

type Kind = "bakery" | "school" | "dog" | "castle" | "pond";

/** What stands on one plot, counted from the left. */
interface Lot {
  plot: number;
  kind: Kind;

  /** Marbles that have called here. */
  calls: number;
}

type State = {
  builder: Default<string, "Juno">;
  lots: Default<Lot[], []>;

  /** Whoever builds first is the only one who may build here. */
  maker?: Principal;

  marble?: Marble;
  door: Default<number, 108>;

  /** Plots reached: 1 to 4 on the street, 5 gone. */
  beat: Default<number, 0>;

  /** What the last building said, and to whom. */
  said: Default<string, "">;
  pocket: Default<string, "">;
  visits: Default<number, 0>;
  turns: Default<number, 0>;

  /** One row: who turned the crank the last time. */
  hands: Default<Hand[], []>;

  /**
   * Kept per person and not per tab, because a control in an embedded view may
   * not change state that belongs to a tab.
   */
  editing: PerUser<Default<boolean, false>>;
  tool: PerUser<Default<Kind, "bakery">>;
};

function inBox(n: number): Kind {
  return n === 0
    ? "bakery"
    : n === 1
    ? "school"
    : n === 2
    ? "dog"
    : n === 3
    ? "castle"
    : "pond";
}

const take = handler<AdmitsSender<{ marble: Marble }>, State>(
  ({ marble }, s, { issuer }) => {
    for (const h of s.hands.slice()) s.hands.remove(h);
    s.hands.push({ principal: issuer });
    s.marble = marble;
    s.door = ledge(marble.height);
    s.beat = 1;
    s.said = "";
    s.pocket = marble.pocket;
    s.visits = s.visits + 1;
    s.turns = s.turns + 1;
  },
);

const turn = handler<AdmitsSender<void>, State>((_, s, { issuer }) => {
  for (const h of s.hands.slice()) s.hands.remove(h);
  s.hands.push({ principal: issuer });
  const m = s.marble;
  if (m === undefined || s.beat >= 5) throw new Error("No marble here.");
  const plot = s.beat - 1;
  const lot = s.lots.find((x) => x.plot === plot);
  if (lot === undefined) {
    s.said = "grass";
  } else {
    lot.calls = lot.calls + 1;
    if (lot.kind === "bakery") {
      s.said = s.pocket === "" ? "FREE BUN" : "you alredy have a thing";
      if (s.pocket === "") s.pocket = "a bun";
    } else if (lot.kind === "school") {
      s.said = lot.calls === 1 ? "YOUR LATE" : `LATE x${lot.calls}`;
    } else if (lot.kind === "dog") {
      if (lot.calls % 2 === 0) {
        s.said = "zzz (full)";
      } else if (s.pocket === "a bun") {
        s.said = "chomp";
        s.pocket = "";
      } else {
        s.said = "WOOF (hello)";
      }
    } else if (lot.kind === "castle") {
      s.said = lot.calls === 1
        ? "the king is out"
        : lot.calls === 2
        ? "still out"
        : "the king has MOVED";
    } else {
      s.said = "kwak";
      if (s.pocket === "") s.pocket = "a feather";
    }
  }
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
    pocket: s.pocket,
  };
});

/** Builds on a plot, or knocks down the same kind of building. */
const build = handler<AdmitsSender<{ kind: Kind; plot: number }>, State>(
  ({ kind, plot }, s, ctx) => {
    if (s.maker !== undefined && s.maker !== ctx.issuer) {
      throw new Error("Only the builder may build here.");
    }
    if (![0, 1, 2, 3].includes(plot)) throw new Error("There are four plots.");
    s.maker = ctx.issuer;
    const old = s.lots.find((x) => x.plot === plot);
    const same = old !== undefined && old.kind === kind;
    if (old !== undefined) s.lots.remove(old);
    if (!same) s.lots.push({ plot, kind, calls: 0 });
  },
);

const edit = handler<AdmitsSender<void>, State>((_, s) => {
  s.editing = !s.editing;
});

const pick = handler<AdmitsSender<{ kind: Kind }>, State>(({ kind }, s) => {
  s.tool = kind;
});

function says(beat: number, said: string, visit: number): string {
  if (beat === 0) return "Everything on this street is open all the time.";
  if (beat === 1) {
    return visit === 1
      ? "The marble walks down Juno\u2019s street. It is always sunny."
      : `The street remembers the marble. That is ${visit} marbles now.`;
  }
  if (said === "grass") {
    return "Nothing is built here yet. The marble admires it.";
  }
  if (said === "FREE BUN") return "The bakery gives the marble a bun.";
  if (said === "you alredy have a thing") {
    return "One thing each. It is a strict bakery.";
  }
  if (said === "chomp") return "The dog has eaten the bun. It is a good dog.";
  if (said === "zzz (full)") return "The dog is still full from last time.";
  if (said === "WOOF (hello)") return "The dog says hello at full volume.";
  if (said === "kwak") return "The duck is called Kevin. Kevin knows.";
  if (said === "the king is out") return "Nobody opens the castle.";
  if (said === "still out") return "The king is still out. It is a long shop.";
  if (said === "the king has MOVED") {
    return "The king has moved in with the dog.";
  }
  return "The marble is late for school, a school it does not go to.";
}

function sound(beat: number, said: string): string {
  if (beat < 2 || said === "grass") return "roll";
  if (said === "chomp" || said === "WOOF (hello)") return "woof";
  if (said === "kwak") return "quack";
  return said === "zzz (full)" ? "nothing" : "ding";
}

/** The speech of the building the marble has just left. */
function speech(beat: number): string {
  const plot = beat - 2;
  const left = plot <= 0 ? 8 : plot >= 3 ? 206 : 12 + plot * 72;
  return `position:absolute;left:${left}px;top:44px;min-width:50px;max-width:106px;padding:5px 9px;box-sizing:border-box;border:3px solid #22223a;border-radius:16px;background-color:#ffffff;font-size:15px;line-height:1.05;text-align:center;z-index:8;opacity:${
    beat >= 2 ? 1 : 0
  };transition:opacity 120ms linear`;
}

function boxButton(on: boolean): string {
  return `height:36px;padding:0px 6px;border:2px solid #22223a;border-radius:8px;background-color:${
    on ? "#ffd93b" : "#ffffff"
  };color:#22223a;font-size:12px;font-weight:700;cursor:pointer`;
}

/** Every drawing is in crayon and as wide as its plot. */
function plotAt(plot: number): string {
  return `position:absolute;left:${
    16 + plot * 72
  }px;top:92px;width:72px;height:104px`;
}

/** Walks a marble past whatever Juno has built. */
export const Street = pattern((s: PatternState<State>, { viewer }) => {
  const m = s.marble ?? noMarble();
  const building = build(s);
  const picking = pick(s);
  const mine = s.maker === undefined || s.maker === viewer;
  const x = s.beat >= 5 ? 346 : 38 + (s.beat - 1) * 72;
  return {
    title: `${s.builder}\u2019s Street`,
    builder: s.builder,
    note: "NO GRONE UPS",
    says: says(s.beat, s.said, s.visits),
    sound: sound(s.beat, s.said),
    marble: m,
    done: s.beat === 5,
    turns: s.turns,
    hand: handOf(s.hands.at(0)),
    take: take(s),
    turn: turn(s),

    lots: s.lots,
    build: building,
    edit: edit(s),
    pick: picking,
    [TITLE]: `${s.builder}\u2019s Street`,
    [UI]: (
      <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#9fdcff;color:#22223a;font-family:Chalkboard SE,Marker Felt,Comic Sans MS,cursive">
        <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
          <svg viewBox="0 0 320 220" width="320" height="220">
            <path
              d="M0 8 L70 3 M0 17 L58 12 M90 6 L170 2 M120 14 L230 8 M250 5 L320 9"
              stroke="#7cc8f5"
              stroke-width="5"
              stroke-linecap="round"
            />
            <circle cx="296" cy="22" r="30" fill="#ffd93b" />
            <path
              d="M262 34 l-14 6 M272 50 l-9 13 M290 57 l-1 14 M309 53 l6 12"
              stroke="#ffb300"
              stroke-width="6"
              stroke-linecap="round"
            />
            <rect x="277" y="14" width="15" height="10" rx="3" fill="#22223a" />
            <rect x="297" y="14" width="15" height="10" rx="3" fill="#22223a" />
            <path
              d="M291 18 h7 M286 33 q9 9 18 0"
              stroke="#22223a"
              stroke-width="3"
              fill="none"
            />
            <path
              d="M0 190 Q40 183 80 189 T160 188 T240 190 T320 187 V220 H0 Z"
              fill="#5fc25a"
            />
            <path
              d="M6 200 l5 -9 M22 206 l4 -10 M70 202 l5 -9 M96 208 l4 -10 M148 202 l5 -9 M170 209 l4 -10 M226 202 l5 -9 M248 208 l4 -10 M296 203 l5 -9"
              stroke="#3a9a3a"
              stroke-width="3"
              stroke-linecap="round"
            />
            <path d="M0 197 H320" stroke="#4a4a5e" stroke-width="5" />
          </svg>
        </div>
        {s.lots.filter((x) => x.kind === "bakery").map((x) => (
          <div style={plotAt(x.plot)}>
            <svg viewBox="0 0 72 104" width="72" height="104">
              <path d="M6 40 L66 37 L67 103 L5 103 Z" fill="#ff9ec4" />
              <path d="M1 42 L36 10 L71 40 Z" fill="#d4502e" />
              <rect x="40" y="66" width="18" height="37" fill="#7a4a2b" />
              <rect x="12" y="68" width="20" height="18" fill="#fff6c9" />
              <path d="M14 82 q8 -11 16 0 Z" fill="#e0a04a" />
              <circle cx="55" cy="86" r="2" fill="#ffd93b" />
            </svg>
            <span style="position:absolute;left:4px;top:44px;width:64px;text-align:center;font-size:14px;line-height:1">
              BAKREY
            </span>
          </div>
        ))}
        {s.lots.filter((x) => x.kind === "school").map((x) => (
          <div style={plotAt(x.plot)}>
            <svg viewBox="0 0 72 104" width="72" height="104">
              <path d="M3 46 L69 44 L70 103 L4 103 Z" fill="#e4572e" />
              <path d="M24 46 L36 24 L48 46 Z" fill="#ffd93b" />
              <path d="M36 24 V6" stroke="#22223a" stroke-width="3" />
              <path d="M37 6 L55 11 L37 17 Z" fill="#2667c9" />
              <rect x="28" y="76" width="16" height="27" fill="#22223a" />
              <rect x="8" y="72" width="13" height="13" fill="#d6f1ff" />
              <rect x="51" y="72" width="13" height="13" fill="#d6f1ff" />
            </svg>
            <span style="position:absolute;left:4px;top:52px;width:64px;text-align:center;font-size:14px;line-height:1;color:#ffffff">
              SKOOL
            </span>
          </div>
        ))}
        {s.lots.filter((x) => x.kind === "castle").map((x) => (
          <div style={plotAt(x.plot)}>
            <svg viewBox="0 0 72 104" width="72" height="104">
              <path
                d="M4 36 V24 H12 V30 H18 V24 H26 V48 H46 V24 H54 V30 H60 V24 H68 V103 H4 Z"
                fill="#8d8ba8"
              />
              <path d="M26 103 V76 C26 62 46 62 46 76 V103 Z" fill="#4a3426" />
              <path
                d="M31 70 V103 M36 66 V103 M41 70 V103 M26 84 H46"
                stroke="#22223a"
                stroke-width="2"
              />
              <path
                d="M15 24 V6 M57 24 V6"
                stroke="#22223a"
                stroke-width="2.5"
              />
              <path
                d="M15 6 L30 11 L15 16 Z M57 6 L70 11 L57 16 Z"
                fill="#e8447a"
              />
              <rect x="11" y="44" width="7" height="12" fill="#22223a" />
              <rect x="54" y="44" width="7" height="12" fill="#22223a" />
            </svg>
          </div>
        ))}
        {s.lots.filter((x) => x.kind === "dog").map((x) => (
          <div style={plotAt(x.plot)}>
            <svg viewBox="0 0 72 104" width="72" height="104">
              <path
                d="M14 68 C14 58 48 56 54 66 L60 58 L62 72 L56 80 V103 H48 V88 H26 V103 H18 V84 C14 80 12 74 14 68 Z"
                fill="#a8672e"
              />
              <path
                d="M12 72 C2 70 0 58 4 50 L10 40 L16 48 L28 48 C36 54 34 70 24 74 Z"
                fill="#c98544"
              />
              <path d="M10 40 L4 56 L14 50 Z" fill="#7a4a1f" />
              <circle cx="20" cy="56" r="2.5" fill="#22223a" />
              <circle cx="33" cy="60" r="4" fill="#22223a" />
              <path
                d="M22 68 q6 4 10 -2"
                stroke="#22223a"
                stroke-width="2"
                fill="none"
              />
              <path
                d="M56 66 C64 60 70 50 66 42"
                stroke="#a8672e"
                stroke-width="6"
                stroke-linecap="round"
                fill="none"
              />
            </svg>
          </div>
        ))}
        {s.lots.filter((x) => x.kind === "pond").map((x) => (
          <div style={plotAt(x.plot)}>
            <svg viewBox="0 0 72 104" width="72" height="104">
              <path
                d="M1 94 C6 80 66 78 71 94 C70 104 2 104 1 94 Z"
                fill="#2f8fe0"
              />
              <path
                d="M12 94 q6 -4 12 0 M44 97 q6 -4 12 0"
                stroke="#d6f1ff"
                stroke-width="2.5"
                fill="none"
              />
              <path
                d="M20 84 C18 74 34 72 40 74 C38 66 40 56 49 56 C58 56 60 66 54 72 C60 80 54 92 40 92 C28 92 20 90 20 84 Z"
                fill="#fffdf0"
              />
              <path d="M56 62 L69 65 L56 69 Z" fill="#ff9f1c" />
              <circle cx="51" cy="62" r="2.3" fill="#22223a" />
              <path
                d="M28 80 q8 6 15 0"
                stroke="#c9c4b0"
                stroke-width="2.5"
                fill="none"
              />
            </svg>
          </div>
        ))}
        <p style={speech(s.beat)}>{s.said === "grass" ? "(grass)" : s.said}</p>
        <div style={landing(s.door, "#4a4a5e", 16)} />
        <div style={track}>
          {[1, 0].map((side) => (
            <div style={roll(s.visits, side, s.door, x, "850ms ease-in-out")}>
              <div
                style={fall(s.visits, side, s.door, 168, "280ms ease-in 60ms")}
              >
                <div style={up(s.turns)}>
                  <div style={down(s.turns)}>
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
            <div style="position:absolute;left:12px;top:8px;width:230px;display:flex;gap:10px;align-items:center;z-index:9">
              <span style="font-size:16px;line-height:1">
                {`${s.builder.toUpperCase()}S STREET`}
              </span>
              {mine
                ? (
                  <button
                    type="button"
                    style="min-width:44px;height:28px;padding:0px 8px;border:3px solid #22223a;border-radius:8px;background-color:#ffffff;color:#22223a;font-size:13px;font-weight:700;cursor:pointer"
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
              <div style="position:absolute;left:0px;top:0px;width:320px;height:88px;padding:4px;box-sizing:border-box;background-color:#22223a;display:flex;flex-wrap:wrap;gap:4px;align-items:center;justify-content:center">
                {[0, 1, 2, 3, 4].map((n) => (
                  <button
                    type="button"
                    aria-pressed={s.tool === inBox(n)}
                    style={boxButton(s.tool === inBox(n))}
                    onClick={() => picking({ kind: inBox(n) })}
                  >
                    {inBox(n)}
                  </button>
                ))}
                <button
                  type="button"
                  style="height:36px;padding:0px 14px;border:0px;border-radius:8px;background-color:#e8447a;color:#ffffff;font-size:13px;font-weight:700;cursor:pointer"
                  onClick={edit(s)}
                >
                  Done
                </button>
              </div>
              {[0, 1, 2, 3].map((plot) => (
                <button
                  type="button"
                  aria-label={`Plot ${plot + 1}`}
                  style={`position:absolute;left:${
                    18 + plot * 72
                  }px;top:94px;width:68px;height:104px;border:3px solid rgba(34,34,58,0.5);border-radius:10px;background-color:rgba(255,255,255,0.2);cursor:pointer`}
                  onClick={() => building({ kind: s.tool, plot })}
                />
              ))}
            </div>
          )}
      </div>
    ),
  };
});

export default Street;
