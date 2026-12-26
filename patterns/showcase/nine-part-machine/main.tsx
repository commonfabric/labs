/**
 * A machine with a crank. It holds panels made by other people, hands the
 * marble from each one to the next, and knows only what `panel.ts` promises.
 */

import {
  type AdmitsSender,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Crank } from "./crank.tsx";
import { paint } from "./marble.ts";
import type { AnyPanel, Coat } from "./panel.ts";
import { circle, Initial, letter } from "./people.tsx";

/** Somebody who has taken a seat, and perhaps left it again. */
interface Person {
  readonly principal: Principal;

  /** The name in their profile when they took the seat. */
  name: string;
  seated: boolean;
}

/** A window in the front of the machine, with one panel behind it. */
interface Slot {
  panel: AnyPanel;

  /** Who brought the panel, and who moved it last. */
  hung: Principal;
  moved?: Principal;
}

type State = {
  slots: Default<Slot[], []>;

  /** The covers are off, and the crank turns. */
  open: Default<boolean, false>;

  /** A window this person chose to look at, counted from 1; 0 follows. */
  look: PerSession<Default<number, 0>>;

  people: Default<Person[], []>;
};

/** Orders all the marbles there have been, latest highest. */
function when(slot: Slot): number {
  return slot.panel.marble.run * 1000 + slot.panel.marble.stop;
}

/**
 * The window with the marble in it, or -1. The machine does not write this
 * down: a panel keeps the last marble it was handed, so the panel with the
 * latest one has it now, wherever the panel has been moved to since.
 */
function holding(slots: Slot[]): number {
  return slots.findIndex((x) =>
    when(x) > 0 && !slots.some((y) => when(y) > when(x))
  );
}

/** Each marble comes out of the box in a different color. */
function coat(run: number): Coat {
  const n = run % 6;
  if (n === 1) return "orange";
  if (n === 2) return "teal";
  if (n === 3) return "yellow";
  if (n === 4) return "pink";
  return n === 5 ? "green" : "purple";
}

/**
 * Seats whoever sends this. The box office sends the name from their profile.
 * The machine does not look at profiles itself, because each is in a space of
 * its owner. Following those spaces nearly doubles the server's work for every
 * turn, and it refuses a press while somebody else is using one of them.
 */
const sit = handler<AdmitsSender<{ name: string }>, State>(
  ({ name }, s, { issuer }) => {
    if (name.trim() === "") throw new Error("A seat needs a name.");
    const known = s.people.find((p) => p.principal === issuer);
    if (known === undefined) {
      s.people.push({ principal: issuer, name, seated: true });
      return;
    }
    known.name = name;
    known.seated = true;
  },
);

/** Leaves the seat or takes it again. The machine remembers the name. */
const shift = handler<AdmitsSender<void>, State>((_, s, { issuer }) => {
  const known = s.people.find((p) => p.principal === issuer);
  if (known === undefined) throw new Error("Take a seat first.");
  known.seated = !known.seated;
});

/** Hangs a finished panel, whatever program it is. */
const add = handler<{ panel: AnyPanel }, State>(({ panel }, s, { issuer }) => {
  if (s.slots.some((x) => x.panel === panel)) {
    throw new Error("That panel is already in the machine.");
  }
  s.slots.push({ panel, hung: issuer });
});

/** Takes a panel out. The panel itself and its memory stay with its builder. */
const takeOut = handler<{ slot: Slot }, State>(({ slot }, s) => {
  s.slots.remove(slot);
});

/** Moves a panel one window to the right, marble and all. */
const later = handler<{ slot: Slot }, State>(({ slot }, s, { issuer }) => {
  const next = s.slots.at(s.slots.findIndex((x) => x === slot) + 1);
  if (next === undefined) return;
  s.slots.moveAfter(slot, next);
  slot.moved = issuer;
});

/** Moves a panel one window to the left. */
const earlier = handler<{ slot: Slot }, State>(({ slot }, s, { issuer }) => {
  const at = s.slots.findIndex((x) => x === slot);
  if (at < 1) return;
  const before = s.slots.at(at - 1);
  if (before === undefined) return;
  s.slots.moveAfter(before, slot);
  slot.moved = issuer;
});

const uncover = handler<void, State>((_, s) => {
  s.open = true;
});

const cover = handler<void, State>((_, s) => {
  s.open = false;
});

const lookAt = handler<AdmitsSender<{ window: number }>, State>(
  ({ window }, s) => {
    s.look = s.look === window ? 0 : window;
  },
);

/**
 * One turn. The machine sends exactly one message to exactly one panel: turn,
 * or take this marble. Everything else follows from what the panels export.
 * The panel notes who turned it, because a handler that sends a message may
 * not change anything here that others can see.
 */
const crank = handler<AdmitsSender<void>, State>((_, s) => {
  if (!s.open) throw new Error("The covers are still on.");
  const first = s.slots.at(0);
  if (first === undefined) throw new Error("There are no panels yet.");
  const at = holding(s.slots);
  const here = s.slots.at(at);
  if (at < 0 || here === undefined) {
    first.panel.take({
      marble: {
        run: 1,
        stop: 1,
        height: "middle",
        pace: "steady",
        coat: coat(1),
        hair: "",
        pocket: "",
      },
    });
    return;
  }
  if (!here.panel.done) {
    here.panel.turn();
    return;
  }
  const m = here.panel.marble;
  const next = s.slots.at(at + 1);
  if (next === undefined) {
    first.panel.take({
      marble: {
        run: m.run + 1,
        stop: 1,
        height: "middle",
        pace: "steady",
        coat: coat(m.run + 1),
        hair: "",
        pocket: "",
      },
    });
    return;
  }
  next.panel.take({
    marble: {
      run: m.run,
      stop: m.stop + 1,
      height: m.height,
      pace: m.pace,
      coat: m.coat,
      hair: m.hair,
      pocket: m.pocket,
    },
  });
});

/**
 * Three windows to a row on a wide screen; one row that slides on a narrow one.
 * There are no media queries in a view. Instead the box around the windows is
 * either 0 or 1000 pixels wide, and 0 or `tall` high, depending on the width of
 * the screen. Each window adds a share of that to its place in the single row.
 */
function place(at: number, camera: number, tall: number): string {
  const x = (at - camera) * 330 - 160;
  const wallX = 10 + (at % 3) * 330;
  const wallY = ((at - at % 3) / 3) * 230;
  return `position:absolute;width:320px;height:220px;left:calc(${x}px + ${
    (wallX - x) / 10
  }%);top:calc(10px + ${
    (wallY * 100) / tall
  }%);transition:left 700ms ease-in-out,top 700ms ease-in-out`;
}

/** 0 on a narrow screen and `size` on a wide one. */
function wide(size: number): string {
  return `calc((100vw - 1030px) * 999);min-width:0px;max-width:${size}px`;
}

function wall(tall: number): string {
  return `position:relative;flex:0 0 auto;width:${
    wide(1000)
  };height:calc((100vw - 1030px) * 999);min-height:0px;max-height:${tall}px`;
}

function stage(tall: number): string {
  return `position:relative;flex:1000 1 366px;max-width:1000px;min-width:0px;display:flex;justify-content:center;overflow:hidden;height:calc((100vw - 1030px) * 999);min-height:240px;max-height:${tall}px`;
}

/** Covers drop one after the other, and go back up together. */
function sheet(open: boolean, at: number): string {
  const colors = [
    "#f4c430",
    "#2f6f9f",
    "#f7efe0",
    "#f7efe0",
    "#20304a",
    "#f4c430",
    "#2f6f9f",
    "#f7efe0",
    "#20304a",
  ];
  return `position:absolute;left:0px;top:${
    open ? 230 : 0
  }px;width:320px;height:220px;z-index:20;background-color:${
    colors.at(at % 9) ?? "#f4c430"
  };color:${
    at % 9 === 1 || at % 9 === 4 || at % 9 === 6 || at % 9 === 8
      ? "#f7efe0"
      : "#20304a"
  };transition:top ${open ? `620ms ease-in ${at * 130}ms` : "500ms ease-out"}`;
}

/** The cover over one window: the builder's name and what they wrote. */
const Cover = pattern((
  s: PatternState<{ open: boolean; at: number; name: string; note: string }>,
) => ({
  [UI]: (
    <div style={sheet(s.open, s.at)}>
      <div style="position:absolute;left:0px;top:0px;width:320px;height:220px">
        <svg viewBox="0 0 320 220" width="320" height="220">
          <circle cx="14" cy="14" r="5" fill="#d5352b" />
          <circle cx="306" cy="14" r="5" fill="#d5352b" />
          <path
            d="M14 14 C60 26 110 20 160 24 C210 20 260 26 306 14"
            stroke="#d5352b"
            stroke-width="2"
            fill="none"
          />
        </svg>
      </div>
      <p style="position:absolute;left:20px;top:32px;margin:0px;font-size:15px;font-weight:700">
        {s.at + 1}
      </p>
      <p style="position:absolute;left:18px;top:60px;width:290px;margin:0px;font-family:Impact,Haettenschweiler,Arial Narrow,sans-serif;font-size:64px;line-height:1;text-transform:uppercase;white-space:nowrap">
        {s.name}
      </p>
      <p style="position:absolute;left:20px;bottom:20px;width:270px;margin:0px;font-size:17px;line-height:1.25">
        {s.note}
      </p>
    </div>
  ),
}));

function lamp(on: boolean): string {
  return `position:absolute;left:-7px;top:-7px;width:16px;height:16px;border-radius:50%;box-sizing:border-box;border:3px solid #8e1c17;z-index:30;background-color:${
    on ? "#ffe45c" : "#8e1c17"
  };transition:background-color 200ms linear`;
}

/** The tray under the machine has room for twelve; the first ones move up. */
function finished(n: number, through: number): string {
  const first = through > 12 ? through - 12 : 0;
  return `position:relative;display:inline-block;width:26px;height:26px;border-radius:50%;background-color:${
    paint(coat(first + n))
  };box-shadow:inset -4px -5px 0px rgba(0,0,0,0.22);opacity:${
    n <= through ? 1 : 0
  };transition:opacity 400ms linear 600ms`;
}

const button =
  "min-height:44px;padding:10px 16px;border:0px;border-radius:6px;background-color:#ffc629;color:#20304a;font-size:16px;font-weight:700;cursor:pointer";

const small =
  "min-width:44px;padding:0px 10px;min-height:44px;border:2px solid #20304a;border-radius:6px;background-color:transparent;color:#20304a;font-size:16px;font-weight:700;cursor:pointer";

function dot(here: boolean, looked: boolean): string {
  return `width:44px;height:44px;padding:0px;border-radius:50%;border:3px solid ${
    looked ? "#ffe45c" : "#8e1c17"
  };background-color:${here ? "#ffe45c" : "#8e1c17"};color:${
    here ? "#20304a" : "#f7efe0"
  };font-size:15px;font-weight:700;cursor:pointer`;
}

/** One theater seat, seen from the stage: a head above the back of it. */
const seat =
  "position:relative;width:92px;height:96px;text-align:center;overflow:hidden";

const back =
  "position:absolute;left:4px;top:48px;width:84px;height:48px;box-sizing:border-box;padding:8px 6px 0px;border-radius:14px 14px 0px 0px;background-color:#d5352b;font-size:14px;line-height:1.2;font-weight:700;overflow:hidden";

const light =
  "min-height:44px;padding:8px 16px;border:2px solid #f7efe0;border-radius:6px;background-color:transparent;color:#f7efe0;font-size:16px;font-weight:700;cursor:pointer";

/** Room for what a press says before the machine answers. */
const soon =
  "min-height:20px;margin:6px 0px 0px;font-size:15px;line-height:20px;font-weight:700;text-align:center";

/** Shows the machine to everyone in the space, and lets any of them crank. */
export const Machine = pattern((s: PatternState<State>, { viewer }) => {
  const look = lookAt(s);
  const left = earlier(s);
  const right = later(s);
  const out = takeOut(s);
  const me = s.people.find((p) => p.principal === viewer);
  const at = holding(s.slots);
  const hand = at < 0 ? undefined : s.slots.at(at)?.panel.hand;
  const turner = hand === undefined
    ? undefined
    : s.people.find((p) =>
      p.principal === principalOf(hand.principal, "represents-principal")
    );
  const here = at < 0 ? 0 : at;
  const camera = s.look > 0 ? s.look - 1 : here;
  const shown = s.slots.at(camera);
  const last = s.slots.at(s.slots.length - 1);
  const run = s.slots.reduce(
    (n, x) => x.panel.marble.run > n ? x.panel.marble.run : n,
    0,
  );
  const turns = s.slots.reduce((n, x) => n + x.panel.turns, 0);
  const tall = 10 + 230 * Math.max(3, Math.ceil(s.slots.length / 3));
  const through = last === undefined
    ? 0
    : last.panel.done
    ? last.panel.marble.run
    : last.panel.marble.run - 1;
  return {
    title: "Nine-Part Machine",

    /** What anybody can see from the front, in order. */
    windows: s.slots.map((x) => ({
      title: x.panel.title,
      builder: x.panel.builder,
      says: x.panel.says,
      run: x.panel.marble.run,
      done: x.panel.done,
    })),
    slots: s.slots,

    /** The window with the marble, counted from 1; 0 before the first. */
    window: at + 1,
    run,
    open: s.open,

    /** Who turned the crank last. */
    turner: hand === undefined
      ? ""
      : turner === undefined
      ? "somebody without a seat"
      : turner.name,

    people: s.people.map((p) => ({
      principal: p.principal,
      name: p.name,
      seated: p.seated,
    })),
    sit: sit(s),
    add: add(s),
    takeOut: out,
    earlier: left,
    later: right,
    uncover: uncover(s),
    cover: cover(s),
    crank: crank(s),
    lookAt: look,

    [TITLE]: "Nine-Part Machine",
    [UI]: (
      <section style="margin:0px calc(50% - 50vw);padding:0px 0px 40px;color:#20304a;font-family:Futura,Avenir Next,Century Gothic,sans-serif">
        <div style="display:flex;flex-wrap:wrap;justify-content:center;background-color:#d5352b">
          <div style={stage(tall)}>
            <div style={wall(tall)}>
              {s.slots.map((slot) => {
                const n = s.slots.findIndex((x) => x === slot);
                return (
                  <div style={place(n, camera, tall)}>
                    <div style="position:absolute;left:0px;top:0px;width:320px;height:220px;overflow:hidden;background-color:#20304a">
                      {s.open ? <div>{slot.panel}</div> : null}
                      <Cover
                        open={s.open}
                        at={n}
                        name={slot.panel.builder}
                        note={slot.panel.note}
                      />
                    </div>
                    <div style={lamp(s.open && n === at)} />
                  </div>
                );
              })}
            </div>
          </div>
          <div style="flex:1 1 250px;max-width:460px;box-sizing:border-box;padding:12px 16px 20px;display:flex;flex-wrap:wrap;gap:14px;justify-content:center;align-items:center;color:#f7efe0">
            <h1 style="flex:1 1 100%;margin:0px;font-family:Impact,Haettenschweiler,Arial Narrow,sans-serif;font-weight:400;font-size:46px;line-height:0.95;text-transform:uppercase">
              Nine-Part Machine
            </h1>
            <div
              role="status"
              style="flex:1 1 100%;box-sizing:border-box;min-height:132px;padding:12px 14px;border-radius:4px;background-color:#f7efe0;color:#20304a"
            >
              {shown === undefined
                ? <p style="margin:0px">Nobody has brought a panel yet.</p>
                : !s.open
                ? (
                  <p style="margin:0px;font-size:17px;line-height:1.35">
                    Each part was built by somebody who has not seen the others.
                  </p>
                )
                : run === 0 && s.look === 0
                ? (
                  <p style="margin:0px;font-size:18px;line-height:1.3;font-weight:700">
                    The covers are off. Turn the crank, and keep turning it.
                  </p>
                )
                : (
                  <div>
                    <p style="margin:0px;font-size:14px;line-height:1.3">
                      {camera + 1}. {shown.panel.title}, by{" "}
                      {shown.panel.builder}
                    </p>
                    <p style="margin:6px 0px 0px;font-size:18px;line-height:1.3;font-weight:700">
                      {shown.panel.says}
                    </p>
                    <p style="margin:6px 0px 0px;font-size:14px;line-height:1.3">
                      {shown.panel.marble.run === 0
                        ? ""
                        : `[${shown.panel.sound}]`}
                    </p>
                  </div>
                )}
              {!s.open || hand === undefined
                ? null
                : turner === undefined
                ? (
                  <p style="margin:8px 0px 0px;font-size:14px;line-height:1.3">
                    Turned by somebody without a seat
                  </p>
                )
                : (
                  <div style="display:flex;align-items:center;gap:8px;margin:8px 0px 0px;font-size:14px;line-height:1.3">
                    <Initial name={turner.name} size={28} />
                    <span>Turned by {turner.name}</span>
                  </div>
                )}
            </div>
            <div style="display:grid;grid-template-columns:repeat(3, 44px);gap:6px">
              {s.slots.map((slot) => {
                const n = s.slots.findIndex((x) => x === slot);
                return (
                  <button
                    type="button"
                    aria-label={`Look at panel ${n + 1}`}
                    aria-pressed={s.look === n + 1}
                    style={dot(s.open && n === at, s.look === n + 1)}
                    onClick={() => look({ window: n + 1 })}
                  >
                    {n + 1}
                  </button>
                );
              })}
            </div>
            {!s.open
              ? (
                <div>
                  <button
                    type="button"
                    style={button}
                    data-pending-group="covers"
                    data-pending-text="Pulling the sheets…"
                    onClick={uncover(s)}
                  >
                    Take the covers off
                  </button>
                  <p style={soon}>
                    <span data-pending-output="covers" />
                  </p>
                </div>
              )
              : (
                <div style="width:190px;font-size:14px;line-height:1.35">
                  <button
                    type="button"
                    aria-label="Turn the crank"
                    style="padding:0px;border:0px;border-radius:50%;background-color:transparent;cursor:pointer"
                    data-pending-group="crank"
                    data-pending-text="Creak…"
                    onClick={crank(s)}
                  >
                    <Crank turns={turns} />
                  </button>
                  <p style={soon}>
                    <span data-pending-output="crank" />
                  </p>
                  {me !== undefined ? null : (
                    <p style="margin:8px 0px 0px">
                      Take a seat at the box office, on the front page of this
                      space, and the others see your name when you turn it.
                    </p>
                  )}
                </div>
              )}
          </div>
        </div>
        <div style="display:flex;flex-wrap:wrap;align-items:center;gap:8px;min-height:52px;padding:10px 16px;box-sizing:border-box;background-color:#8e1c17;color:#f7efe0;justify-content:center">
          <span style="font-size:15px;margin-right:6px">
            {through < 1
              ? "Marbles that have made it through go here."
              : `${through} through:`}
          </span>
          <div style="display:flex;gap:4px">
            {[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((n) => (
              <span style={finished(n, through)}>
                <span style="position:absolute;left:13px;top:9px;width:3px;height:5px;border-radius:2px;background-color:#1d1d22" />
                <span style="position:absolute;left:19px;top:9px;width:3px;height:5px;border-radius:2px;background-color:#1d1d22" />
              </span>
            ))}
          </div>
        </div>
        <section
          aria-label="Audience"
          style="display:flex;flex-wrap:wrap;justify-content:center;align-items:flex-end;gap:16px;padding:16px 16px 0px;background-color:#20304a;color:#f7efe0"
        >
          {s.people.filter((p) => p.seated).map((p) => (
            <div style={seat}>
              <span style={circle(56)}>{letter(p.name)}</span>
              <div style={back}>{p.name}</div>
            </div>
          ))}
          <div style="flex:0 1 300px;padding:0px 0px 16px;font-size:15px;line-height:1.4">
            {me === undefined
              ? (
                <span>
                  Seats are given out at the box office, on the front page of
                  this space.
                </span>
              )
              : (
                <div>
                  <button
                    type="button"
                    style={light}
                    data-pending-group="seat"
                    data-pending-text={me.seated
                      ? "Excuse me, sorry…"
                      : "Finding your seat…"}
                    onClick={shift(s)}
                  >
                    {me.seated ? "Leave my seat" : "Take my seat again"}
                  </button>{" "}
                  <span data-pending-output="seat" />
                </div>
              )}
          </div>
        </section>
        <div style="max-width:960px;margin:32px auto 0px;padding:0px 16px;box-sizing:border-box;display:flex;flex-wrap:wrap;gap:36px">
          <div style="flex:3 1 340px">
            <h2 style="margin:0px 0px 6px;font-size:22px">
              Behind the machine
            </h2>
            <p style="margin:0px 0px 12px;font-size:16px;line-height:1.45">
              Move a panel and the marble meets it at a different moment, with
              different hair.
            </p>
            {s.slots.map((slot) => {
              const bringer = s.people.find((p) => p.principal === slot.hung);
              const mover = s.people.find((p) => p.principal === slot.moved);
              const latest = slot.moved === undefined ? bringer : mover;
              const n = s.slots.findIndex((x) => x === slot);
              return (
                <div style="display:flex;align-items:center;gap:6px;padding:5px 0px;border-top:1px solid #b9c3d2">
                  <div style="flex:1 1 0px;font-size:16px;line-height:1.3">
                    <p style="margin:0px">
                      {s.open
                        ? (
                          <a
                            href={slot.panel}
                            style="color:#20304a;font-weight:700"
                          >
                            {slot.panel.builder}
                          </a>
                        )
                        : <b>{slot.panel.builder}</b>}
                      {s.open ? ` made ${slot.panel.title}` : ""}
                    </p>
                    <div style="display:flex;align-items:center;gap:6px;margin:4px 0px 0px;font-size:14px">
                      {latest === undefined
                        ? null
                        : <Initial name={latest.name} size={22} />}
                      <span data-pending-output={`panel ${n}`}>
                        {`Brought by ${
                          bringer === undefined
                            ? "somebody without a seat"
                            : bringer.name
                        }${
                          slot.moved === undefined
                            ? ""
                            : mover === undefined
                            ? ", moved by somebody without a seat"
                            : `, moved by ${mover.name}`
                        }`}
                      </span>
                    </div>
                  </div>
                  <button
                    type="button"
                    aria-label={`Move ${slot.panel.builder}\u2019s panel earlier`}
                    style={small}
                    data-pending-group={`panel ${n}`}
                    data-pending-text="Moving it earlier…"
                    onClick={() => left({ slot })}
                  >
                    ←
                  </button>
                  <button
                    type="button"
                    aria-label={`Move ${slot.panel.builder}\u2019s panel later`}
                    style={small}
                    data-pending-group={`panel ${n}`}
                    data-pending-text="Moving it later…"
                    onClick={() => right({ slot })}
                  >
                    →
                  </button>
                  <button
                    type="button"
                    aria-label={`Take out ${slot.panel.builder}\u2019s panel`}
                    style={small}
                    data-pending-group={`panel ${n}`}
                    data-pending-text="Unscrewing it…"
                    onClick={() => out({ slot })}
                  >
                    ×
                  </button>
                </div>
              );
            })}
          </div>
          <div style="flex:2 1 260px">
            <h2 style="margin:0px 0px 6px;font-size:22px">Add a panel</h2>
            <p style="margin:0px 0px 12px;font-size:16px;line-height:1.45">
              Anything that can take a marble and pass it on will fit. Two kinds
              can be built out of parts, at the bench, which is reached from the
              front page of this space.
            </p>
            {s.open
              ? (
                <div style="margin-top:28px">
                  <button
                    type="button"
                    style={small}
                    data-pending-group="covers"
                    data-pending-text="Finding the sheets…"
                    onClick={cover(s)}
                  >
                    Put the covers back on
                  </button>
                  <p style={soon}>
                    <span data-pending-output="covers" />
                  </p>
                </div>
              )
              : null}
          </div>
        </div>
      </section>
    ),
  };
});

export default Machine;
