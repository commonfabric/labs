/** @jsxImportSource @commonfabric/pattern-language */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { JAR, JAR_COIN, JAR_ROOM, PURSE, PURSE_COIN } from "./icons.ts";

/** Places a layer so that its shadows count from the corner of the paper. */
const LAYER =
  "position:absolute;left:0;top:0;width:4em;height:4em;margin:-2em;border-radius:50%;";

/** The style of a square piece of paper with a side of `size` pixels. */
export function square(size: number): string {
  return `display:block;position:relative;overflow:hidden;width:200em;height:200em;font-size:${
    size / 200
  }px`;
}

/** Reads the most frequent color and the dots out of one stored layer. */
export function crayon(ink: string): string {
  return ink === ""
    ? "display:none"
    : `${LAYER}color:${ink.slice(0, 4)};box-shadow:${ink.slice(4)}`;
}

/** A drawing on white paper with a side of `size` pixels. */
export const Drawing = pattern(
  ({ picture, size }: PatternState<{ picture: string; size: number }>) => {
    const layers = picture.split("|");
    return {
      [UI]: (
        <div style={square(size)}>
          <i style={crayon(layers.at(0) ?? "")} />
          <i style={crayon(layers.at(1) ?? "")} />
          <i style={crayon(layers.at(2) ?? "")} />
          <i style={crayon(layers.at(3) ?? "")} />
          <i style={crayon(layers.at(4) ?? "")} />
          <i style={crayon(layers.at(5) ?? "")} />
          <i style={crayon(layers.at(6) ?? "")} />
          <i style={crayon(layers.at(7) ?? "")} />
        </div>
      ),
    };
  },
);

/**
 * A drawing of a person. One view cannot use `Drawing` twice side by side, so
 * a portrait next to a thing needs a declaration of its own.
 */
export const Portrait = pattern(
  ({ picture, size }: PatternState<{ picture: string; size: number }>) => ({
    [UI]: <Drawing picture={picture} size={size} />,
  }),
);

/** The one drawing that somebody looks at closely, for the same reason. */
export const Poster = pattern(
  ({ picture, size }: PatternState<{ picture: string; size: number }>) => ({
    [UI]: <Drawing picture={picture} size={size} />,
  }),
);

/** Places round coins. A second layer below them is the edge of each coin. */
const COINS =
  "position:absolute;left:0;width:4em;height:4em;margin:-2em;border-radius:50%;";

/** One to six coins in a row. */
export const Coins = pattern(
  ({ count, size }: PatternState<{ count: number; size: number }>) => {
    const shadows = PURSE.slice(0, count * PURSE_COIN - 1);
    return {
      [UI]: (
        <span
          style={`display:inline-block;vertical-align:middle;position:relative;overflow:hidden;width:${
            count * 33 + 3
          }em;height:38em;font-size:${size / 34}px`}
        >
          <i
            style={`${COINS}top:-158em;color:#b8791a;box-shadow:${shadows}`}
          />
          <i
            style={`${COINS}top:-162em;color:#ffcf33;box-shadow:${shadows}`}
          />
        </span>
      ),
    };
  },
);

/** The jar with everything that Mika has earned, until it is full. */
export const Jar = pattern(
  ({ count, size }: PatternState<{ count: number; size: number }>) => {
    const shown = count > JAR_ROOM ? JAR_ROOM : count;
    const shadows = shown === 0
      ? "0 0 0 0"
      : JAR.slice(0, shown * JAR_COIN - 1);
    return {
      [UI]: (
        <span
          style={`display:block;position:relative;overflow:hidden;width:186em;height:200em;font-size:${
            size / 200
          }px;border:8em solid #a9cfd0;border-top:0 solid #a9cfd0;border-radius:0 0 34em 34em;background:#eef8f6`}
        >
          <i
            style={`${COINS}top:2em;color:#b8791a;box-shadow:${shadows}`}
          />
          <i
            style={`${COINS}top:0;color:#ffcf33;box-shadow:${shadows}`}
          />
        </span>
      ),
    };
  },
);
