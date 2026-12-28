/** @jsxImportSource @commonfabric/pattern-language */

/** The crayons and the price of the thing on Mika's desk. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { coinText } from "./look.ts";

interface DeskInput {
  ink: string;
  spread: number;
  price: number;

  /** Whether a customer sits for a portrait, which has no price. */
  portrait: boolean;
  takeCrayon: Verb<{ ink: string }>;
  takeWidth: Verb<{ spread: number }>;
  setPrice: Verb<{ price: number }>;
}

export const Desk = pattern((s: PatternState<DeskInput>) => {
  // A view maps only a literal list that it declares itself.
  const crayons = [
    { ink: "#333", name: "Black" },
    { ink: "#d43", name: "Red" },
    { ink: "#f83", name: "Orange" },
    { ink: "#fc2", name: "Yellow" },
    { ink: "#3a4", name: "Green" },
    { ink: "#8cf", name: "Light blue" },
    { ink: "#27c", name: "Blue" },
    { ink: "#84b", name: "Purple" },
    { ink: "#f8a", name: "Pink" },
    { ink: "#fca", name: "Peach" },
    { ink: "#863", name: "Brown" },
    { ink: "#fff", name: "White" },
  ];
  const widths = [
    { spread: 0.5, dot: 12, name: "Thin line" },
    { spread: 3, dot: 22, name: "Thick line" },
    { spread: 8, dot: 36, name: "Very thick line" },
  ];
  const prices = [1, 2, 3, 4, 5, 6];
  return {
    [UI]: (
      <div style="display:grid;gap:18px">
        <div style="display:grid;grid-template-columns:repeat(6, 1fr);gap:9px">
          {crayons.map(({ ink, name }) => (
            <button
              type="button"
              aria-label={name}
              aria-pressed={s.ink === ink}
              onClick={() => s.takeCrayon({ ink })}
              style={`height:58px;border:${
                s.ink === ink ? "7px solid #3d2a1c" : "3px solid #fffdf6"
              };border-radius:14px;background:${ink};cursor:pointer;box-shadow:0 4px 0 #a98a63`}
            />
          ))}
        </div>
        <div style="display:flex;gap:10px">
          {widths.map(({ spread, dot, name }) => (
            <button
              type="button"
              aria-label={name}
              aria-pressed={s.spread === spread}
              onClick={() => s.takeWidth({ spread })}
              style={`flex:1 1 60px;height:66px;display:grid;place-items:center;border:${
                s.spread === spread ? "6px solid #3d2a1c" : "3px solid #fffdf6"
              };border-radius:18px;background:#fffdf6;cursor:pointer;box-shadow:0 4px 0 #a98a63`}
            >
              <span
                style={`display:block;width:${dot}px;height:${dot}px;border-radius:50%;background:#3d2a1c`}
              />
            </button>
          ))}
        </div>
        {!s.portrait && (
          <div style="display:flex;justify-content:space-between;padding:12px;background:#ffe9a3;border-radius:14px">
            {prices.map((price) => (
              <button
                type="button"
                aria-label={`It costs ${coinText(price)}`}
                aria-pressed={s.price === price}
                onClick={() => s.setPrice({ price })}
                style={`padding:0;width:48px;height:48px;border-radius:50%;cursor:pointer;border:5px solid ${
                  price <= s.price ? "#b8791a" : "#e3cf94"
                };background:${price <= s.price ? "#ffcf33" : "#fff3c9"}`}
              />
            ))}
          </div>
        )}
      </div>
    ),
  };
});
