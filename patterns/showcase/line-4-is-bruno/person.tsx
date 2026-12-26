/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Signed-in people. A line has a square plate, and a person a round one. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { initials } from "./people.ts";
import { count } from "./words.ts";

const PERSON = "display:inline-flex;align-items:center;gap:10px";
const ROUND =
  "flex-shrink:0;width:32px;height:32px;box-sizing:border-box;border:3px solid #14213d;border-radius:16px;background-color:#ffffff;color:#14213d;font-size:13px;line-height:26px;font-weight:700;text-align:center";

interface HeadingProps {
  /** The person whose year the map shows, or "" if they have no name yet. */
  owner: string;
  year: number;
  stops: number;
  lines: number;
}

export const Heading = pattern((p: PatternState<HeadingProps>) => ({
  [UI]: (
    <div>
      <h1 style="margin:0;font-size:52px;line-height:52px;font-weight:700;letter-spacing:-0.01em">
        {p.owner === "" ? "A year" : p.owner} {p.year}
      </h1>
      <p style="margin:4px 0 0;color:#55637a">
        {count(p.stops, "stop", "stops")}, {count(p.lines, "line", "lines")}
      </p>
    </div>
  ),
}));

interface RiderProps {
  line: number;
  /** Whether the person who got the line has opened it. */
  opened: boolean;
  keeper: string;
}

/** Who got a line of the map. */
export const Rider = pattern((p: PatternState<RiderProps>) => ({
  [UI]: (
    <p style="display:flex;flex-wrap:wrap;align-items:center;gap:10px;margin:14px 0 0">
      {p.opened && <span style={ROUND}>{initials(p.keeper)}</span>}
      {p.opened
        ? `${p.keeper} keeps line ${p.line} with you.`
        : `Line ${p.line} is given away. It has not been opened yet.`}
    </p>
  ),
}));

interface PairProps {
  giver: string;
  aboutGiver: string;
  keeper: string;
  aboutKeeper: string;
}

/** The person who gave a line, and the person who got it. */
export const Pair = pattern((p: PatternState<PairProps>) => ({
  [UI]: (
    <div style="display:flex;flex-wrap:wrap;gap:10px 32px;margin:18px 0 0">
      <span
        role="img"
        aria-label={`${p.giver} ${p.aboutGiver}`}
        style={PERSON}
      >
        <span style={ROUND}>{initials(p.giver)}</span>
        <span>
          <strong>{p.giver}</strong> {p.aboutGiver}
        </span>
      </span>
      <span
        role="img"
        aria-label={`${p.keeper} ${p.aboutKeeper}`}
        style={PERSON}
      >
        <span style={ROUND}>{initials(p.keeper)}</span>
        <span>
          <strong>{p.keeper}</strong> {p.aboutKeeper}
        </span>
      </span>
    </div>
  ),
}));
