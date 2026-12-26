/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The round in words, with the repeat as tiles in the colors of the yarn. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { period, yarnName } from "./knitting.ts";
import {
  beginWords,
  endWords,
  steps,
  stepWords,
  timesWords,
} from "./wording.ts";
import { ink, onYarn } from "./yarn.ts";

/** The round to put into words. */
interface RoundTextInput {
  /** Stitches in the round. */
  size: number;
  /** The twelve stitches the round repeats. */
  repeat: string;
}

/** Shows a step as a tile, or hides a place beyond the last one. */
function tile(step: string): string {
  const yarn = step.slice(-1);
  return `display:${step === "" ? "none" : "inline-block"};padding:5px 11px;` +
    `border-radius:9px;border:1px solid #16283d2e;font-size:19px;` +
    `font-weight:700;background-color:${ink(yarn)};color:${onYarn(yarn)}`;
}

/** Reads like a written pattern: begin, repeat, end. */
export const RoundText = pattern((s: PatternState<RoundTextInput>) => {
  const line = steps(s.size, s.repeat);
  return {
    [UI]: period(s.repeat) === 1
      ? (
        <p style="margin: 0; font-size: 22px; font-weight: 700">
          All {yarnName(s.repeat.slice(0, 1))}, {s.size} stitches.
        </p>
      )
      : (
        <div>
          <p style="margin: 0 0 8px; font-size: 17px">
            {beginWords(s.size, s.repeat)}
          </p>
          <p style="margin: 0; display: flex; flex-wrap: wrap; gap: 6px; align-items: center">
            {[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map((i) => (
              <span style={tile(line.split(" ").at(i) ?? "")}>
                {stepWords(line.split(" ").at(i) ?? "")}
              </span>
            ))}
            <strong style="font-size: 20px">
              {timesWords(s.size, s.repeat)}
            </strong>
          </p>
          <p style="margin: 8px 0 0; font-size: 17px">
            {endWords(s.size, s.repeat)}
          </p>
        </div>
      ),
  };
});
