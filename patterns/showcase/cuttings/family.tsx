/** @jsxImportSource @commonfabric/pattern-language */

/** The whole family drawn as one plant, and the portrait of a single one. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { inWords, yearsOf } from "./dates.ts";
import { H2, LEAD } from "./look.ts";
import {
  called,
  firstOf,
  form,
  plateStyle,
  potStyle,
  shootStyle,
  short,
  spoken,
  stemStyle,
  tipOf,
  tipStyle,
  yearStyle,
} from "./plate.ts";
import {
  Dead,
  Old,
  OldBlooms,
  OldLeaves,
  Slip,
  Young,
  YoungBlooms,
} from "./plants.tsx";
import {
  BareTip,
  BloomTip,
  BluePot,
  ClayPot,
  DryTip,
  FullTip,
  Jar,
  Mug,
  Tin,
  YoungTip,
} from "./pots.tsx";
import {
  adviceOf,
  bloomsOf,
  endedOf,
  givesOf,
  levelOf,
  nameOf,
  nth,
  pageOf,
  pathOf,
  pestOf,
  potOf,
  relation,
  startedOf,
  townOf,
} from "./record.ts";
import type { Place } from "./schemas.ts";

export const PotPicture = pattern(({ pot }: PatternState<{ pot: number }>) => ({
  [UI]: (
    <div>
      {pot === 0 && <ClayPot />}
      {pot === 1 && <Jar />}
      {pot === 2 && <Mug />}
      {pot === 3 && <Tin />}
      {pot === 4 && <BluePot />}
    </div>
  ),
}));

/** One plant in its pot. */
export const Portrait = pattern((
  { started, ended, now, pot, blooms, label }: PatternState<{
    started: string;
    ended: string;
    now: string;
    pot: number;
    blooms: boolean;
    label: string;
  }>,
) => {
  const shape = form(started, ended, now);
  return {
    [UI]: (
      <div
        role="img"
        aria-label={label}
        style={`position:relative;width:100%;aspect-ratio:320 / ${
          shape === 1 ? 300 : 420
        }`}
      >
        <div style="position:absolute;left:0;right:0;bottom:0">
          {shape === 0 && <Dead />}
          {shape === 1 && <Slip />}
          {shape === 2 && <Young />}
          {shape === 3 && <Old />}
        </div>
        <div style="position:absolute;left:0;right:0;bottom:0">
          {shape === 3 && <OldLeaves />}
        </div>
        <div style="position:absolute;left:0;right:0;bottom:0">
          {blooms && shape === 2 && <YoungBlooms />}
          {blooms && shape === 3 && <OldBlooms />}
        </div>
        <div style="position:absolute;left:0;right:0;bottom:0">
          <PotPicture pot={pot} />
        </div>
      </div>
    ),
  };
});

/** The picture at the end of a shoot. */
const Tip = pattern(({ kind }: PatternState<{ kind: number }>) => ({
  [UI]: (
    <span style="display:block;width:62px;margin:0 auto">
      {kind === 0 && <BareTip />}
      {kind === 1 && <DryTip />}
      {kind === 2 && <YoungTip />}
      {kind === 3 && <FullTip />}
      {kind === 4 && <BloomTip />}
    </span>
  ),
}));

/**
 * One plant of the drawing. It gets only its own record, because every step
 * that reads a part of a text costs more the longer the text is.
 */
const Shoot = pattern((
  { r, mine, now, chosen, look }: PatternState<{
    /** A record that `layout` wrote. */
    r: string;
    mine: string;
    now: string;
    chosen: string;
    look: Verb<{ path: string }>;
  }>,
) => ({
  [UI]: (
    <div>
      {pathOf(r) !== "" && <div style={shootStyle(r, now, mine)} />}
      <div style={stemStyle(r, now, mine)} />
      <button
        type="button"
        aria-label={spoken(r, mine)}
        aria-pressed={pathOf(r) === chosen}
        onClick={() => look({ path: pathOf(r) })}
        style={tipStyle(r, now, chosen)}
      >
        <span
          style={`display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap${
            pathOf(r) === mine ? ";font-weight:700" : ""
          }`}
        >
          {short(nameOf(r))}
        </span>
        <span style="display:block;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;color:#b9d3c6">
          {townOf(r)}
        </span>
        <Tip kind={tipOf(r, now)} />
      </button>
    </div>
  ),
}));

export const Family = pattern((
  { places, drawn, mine, now, chosen, look }: PatternState<{
    places: Place[];

    /** The records that `layout` wrote. */
    drawn: string;
    mine: string;
    now: string;
    chosen: string;
    look: Verb<{ path: string }>;
  }>,
) => {
  const years = [1970, 1980, 1990, 2000, 2005, 2010, 2015, 2020, 2025];
  const first = nth(drawn, 0);
  return {
    [UI]: (
      <div
        role="group"
        aria-label="The family, drawn as one plant"
        style="background:#12302a;border-radius:16px;padding:14px 14px 20px;overflow-x:auto"
      >
        <div style={plateStyle(first)}>
          {years.map((year) =>
            year > yearsOf(firstOf(first)) && (
              <div style={yearStyle(firstOf(first), year, now)}>{year}</div>
            )
          )}
          <div style={potStyle(first)}>
            <div style="position:absolute;left:0;right:0;bottom:0">
              <PotPicture pot={potOf(first)} />
            </div>
          </div>
          {places.map(({ n }) =>
            nth(drawn, n) !== "" && (
              <Shoot
                r={nth(drawn, n)}
                mine={mine}
                now={now}
                chosen={chosen}
                look={look}
              />
            )
          )}
        </div>
      </div>
    ),
  };
});

/** What relatives can learn about the plant that is selected. */
export const Relative = pattern((
  { r, mine, now }: PatternState<{
    /** The record of that plant. */
    r: string;
    mine: string;
    now: string;
  }>,
) => {
  const other = pathOf(r);
  return {
    [UI]: (
      <div style="flex:3 1 420px;min-width:0;display:flex;flex-wrap:wrap;gap:22px;align-items:center">
        <div style="flex:0 0 112px;width:112px">
          {levelOf(r) === 2
            ? (
              <Portrait
                started={startedOf(r)}
                ended={endedOf(r)}
                now={now}
                pot={potOf(r)}
                blooms={bloomsOf(r)}
                label={called(r)}
              />
            )
            : levelOf(r) === 1
            ? (
              <div style="background:#12302a;border-radius:12px;padding:14px 20px">
                <YoungTip />
              </div>
            )
            : (
              <div style="background:#12302a;border-radius:12px;padding:14px 20px">
                <BareTip />
              </div>
            )}
        </div>
        <div style="flex:1 1 320px;min-width:0">
          <h3 style={H2}>
            {other === mine ? "This plant" : called(r)}
          </h3>
          <p style="margin:4px 0 0">
            {other === mine ? "" : `The ${relation(mine, other)}. `}
            {other === "" ? "Bought" : "Cut"} in {inWords(startedOf(r))}.{" "}
            {endedOf(r) === "" ? "" : `Died in ${inWords(endedOf(r))}. `}
            {pestOf(r) === "" ? "" : `Has ${pestOf(r)}. `}
            {givesOf(r)
              ? "Its owner gives cuttings."
              : pageOf(r)
              ? ""
              : "It has no page of its own yet."}
          </p>
          {adviceOf(r) !== "" && (
            <p style={`${LEAD};margin-top:8px`}>
              “{adviceOf(r)}”
            </p>
          )}
        </div>
      </div>
    ),
  };
});
