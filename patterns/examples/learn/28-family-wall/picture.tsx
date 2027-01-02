/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A picture made of stamps. A press on the sheet puts a stamp there. It does not
 * know the wall, and it has a page of its own like every instance.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

/** A stamp on the picture. `x` and `y` go from 0 to 1. */
interface Stamp {
  shape: string;
  x: number;
  y: number;
}

interface State {
  title: Default<string, "A picture">;
  stamps: Default<Stamp[], []>;

  /** The stamp in each person's hand. */
  shape: PerUser<Default<string, "🌳">>;
}

const choose = handler<{ shape: string }, State>(({ shape }, s) => {
  s.shape = shape;
});

/** An event can hold any number, and no stamp belongs beside the picture. */
function inside(place: number): number {
  return Math.max(0, Math.min(1, place));
}

/** A press with the keyboard has no place, so chance decides. */
const stamp = handler<{ x?: number; y?: number }, State>(
  ({ x, y }, s, { random }) => {
    const left = inside(x ?? 0.1 + 0.8 * random());
    const top = inside(y ?? 0.1 + 0.8 * random());
    s.stamps.push({ shape: s.shape, x: left, y: top });
  },
);

/** Moves the last stamp, also for a person who cannot point at a place. */
const move = handler<{ x: number; y: number }, State>(({ x, y }, s) => {
  const last = s.stamps.at(-1);
  if (last === undefined) return;
  last.x = inside(last.x + x);
  last.y = inside(last.y + y);
});

const peelOff = handler<void, State>((_, s) => {
  const last = s.stamps.at(-1);
  if (last !== undefined) s.stamps.remove(last);
});

export const Picture = pattern((s: PatternState<State>) => {
  const press = stamp(s);
  const shapes = ["🌳", "🏠", "☀️", "🐈", "🌷"];
  const moves = [
    { arrow: "←", to: "left", x: -0.05, y: 0 },
    { arrow: "↑", to: "up", x: 0, y: -0.05 },
    { arrow: "↓", to: "down", x: 0, y: 0.05 },
    { arrow: "→", to: "right", x: 0.05, y: 0 },
  ];
  return {
    title: s.title,
    count: s.stamps.length,
    stamps: s.stamps,
    stamp: press,
    [TITLE]: s.title,
    [UI]: (
      <section style="display:grid;gap:0.5rem">
        <button
          type="button"
          aria-label={`${s.title}. Press where the ${s.shape} belongs.`}
          style="position:relative;display:block;width:100%;aspect-ratio:4/3;padding:0;border:0;overflow:hidden;border-radius:var(--cf-theme-border-radius);background:#bfe3f5;cursor:crosshair"
          onClick={(e) => press({ x: e.fractionX, y: e.fractionY })}
        >
          <span
            aria-hidden="true"
            style="position:absolute;left:0;right:0;bottom:0;height:38%;background:#a9cf86"
          />
          {s.stamps.map((mark) => (
            <span
              aria-hidden="true"
              style={`position:absolute;left:${mark.x * 100}%;top:${
                mark.y * 100
              }%;transform:translate(-50%, -50%);font-size:3rem;line-height:1`}
            >
              {mark.shape}
            </span>
          ))}
        </button>
        <div style="display:flex;flex-wrap:wrap;gap:0.25rem">
          {shapes.map((shape) => (
            <cf-button
              size="sm"
              variant={shape === s.shape ? "solid" : "ghost"}
              aria-label={`Stamp ${shape}`}
              aria-pressed={shape === s.shape}
              onClick={() => choose(s)({ shape })}
            >
              {shape}
            </cf-button>
          ))}
          {moves.map(({ arrow, to, x, y }) => (
            <cf-button
              size="sm"
              variant="ghost"
              aria-label={`Move the last stamp ${to}`}
              onClick={() => move(s)({ x, y })}
            >
              {arrow}
            </cf-button>
          ))}
          <cf-button size="sm" variant="ghost" onClick={peelOff(s)}>
            Peel one off
          </cf-button>
        </div>
      </section>
    ),
  };
});
