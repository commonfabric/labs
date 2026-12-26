/** @jsxImportSource @commonfabric/pattern-language */

/** The parts of the shop that show no row and so stand on their own. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { Coins, crayon, Drawing, Portrait, square } from "./drawing.tsx";
import { CLOSED } from "./icons.ts";
import {
  AWNING,
  CARD,
  H2,
  NOTE,
  PRESS,
  QUIET,
  SHEET,
  stripeStyle,
  TAPE,
} from "./look.ts";

/** What a relative sees while the shop is closed. */
// deno-lint-ignore ban-types -- the compiler wants a state record, also an empty one
export const ShutDoor = pattern((_: PatternState<{}>) => ({
  [UI]: (
    <div style="min-height:420px;display:grid;place-items:center;text-align:center;background:#9c6d3e;border-radius:4px;box-shadow:inset 0 14px 16px rgba(61,42,28,0.4)">
      <div style={`${SHEET};padding:22px`}>
        <span style={square(170)}>
          <i style={crayon(CLOSED)} />
        </span>
        <p style={H2}>Mika has shut the door.</p>
        <p style={NOTE}>He may be drawing something.</p>
      </div>
    </div>
  ),
}));

/** Asks once who the child is. */
export const Claim = pattern(
  ({ keep }: PatternState<{ keep: Verb<{ empty: boolean }> }>) => ({
    [UI]: (
      <section style={`${CARD};margin-bottom:20px`}>
        <h2 style={H2}>Who keeps this shop?</h2>
        <p style="margin:8px 0 14px">
          Do this once, on the device of the child who draws. That person then
          sees a shop without any words.
        </p>
        <div style="display:grid;gap:10px">
          <button
            type="button"
            onClick={() => keep({ empty: false })}
            style={PRESS}
          >
            Open with these nine samples
          </button>
          <button
            type="button"
            onClick={() => keep({ empty: true })}
            style={QUIET}
          >
            Open with an empty shelf
          </button>
        </div>
      </section>
    ),
  }),
);

/** The striped roof over the shelves. */
// deno-lint-ignore ban-types -- as above
export const Awning = pattern((_: PatternState<{}>) => {
  const stripes = [
    "#d8503f",
    "#fff6e2",
    "#d8503f",
    "#fff6e2",
    "#d8503f",
    "#fff6e2",
    "#d8503f",
    "#fff6e2",
    "#d8503f",
  ];
  return {
    [UI]: (
      <div style={AWNING}>
        {stripes.map((stripe) => <div style={stripeStyle(stripe)} />)}
      </div>
    ),
  };
});

/** The same roof for relatives. One view may use a component only once. */
// deno-lint-ignore ban-types -- as above
export const StreetAwning = pattern((_: PatternState<{}>) => ({
  [UI]: <Awning />,
}));

/** A thing on the shelf of another relative. */
export const Belonging = pattern(
  ({ picture, label, owner }: PatternState<
    { picture: string; label: string; owner: string }
  >) => ({
    [UI]: (
      <div style="width:110px">
        <div
          role="img"
          aria-label={label}
          style={`${SHEET};border-bottom:7px solid #dcae76`}
        >
          <Drawing picture={picture} size={110} />
        </div>
        <span style="display:block;margin-top:6px;font-size:15px;line-height:1.3">
          {owner}
        </span>
      </div>
    ),
  }),
);

/** What the customer at the counter has just bought. */
export const Bought = pattern(
  ({ picture, price }: PatternState<{ picture: string; price: number }>) => ({
    [UI]: (
      <div style="display:grid;justify-items:center">
        <div style={SHEET}>
          <Drawing picture={picture} size={84} />
        </div>
        <div style={`${TAPE};padding:3px 6px`}>
          <Coins count={price} size={13} />
        </div>
      </div>
    ),
  }),
);

/** The customer who looks at the page, as Mika has drawn them. */
export const Visitor = pattern(
  ({ name, picture }: PatternState<{ name: string; picture: string }>) => ({
    [UI]: (
      <div style="display:flex;gap:14px;align-items:center">
        {picture !== "" && (
          <div style={SHEET}>
            <Portrait picture={picture} size={92} />
          </div>
        )}
        <div style="display:grid;gap:4px">
          <h2 style={H2}>{name}</h2>
          <p style={NOTE}>
            {picture === ""
              ? "Mika has not drawn you yet."
              : "Mika drew this of you."}
          </p>
        </div>
      </div>
    ),
  }),
);
