/** @jsxImportSource @commonfabric/pattern-language */

/** Eight bars of the score at a time, on two lines. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { Line1, Line2, Line3, Line4, Line5 } from "./lines1.tsx";
import { Line10, Line6, Line7, Line8, Line9 } from "./lines2.tsx";
import { Line11, Line12, Line13, Line14 } from "./lines3.tsx";
import { edge, LENS, QUIET, ROW, shade, SHEET, under, WIDE } from "./look.ts";
import { Conductors, type Overlay, Singers } from "./over.tsx";

/** The first line on the page. */
const Upper = pattern((s: PatternState<Overlay>) => ({
  [UI]: (
    <div style="position:relative;margin-bottom:10px">
      {s.from === 1 && <Line1 />}
      {s.from === 5 && <Line2 />}
      {s.from === 9 && <Line3 />}
      {s.from === 13 && <Line4 />}
      {s.from === 17 && <Line5 />}
      {s.from === 21 && <Line6 />}
      {s.from === 25 && <Line7 />}
      {s.from === 29 && <Line8 />}
      {s.from === 33 && <Line9 />}
      {s.from === 37 && <Line10 />}
      {s.from === 41 && <Line11 />}
      {s.from === 45 && <Line12 />}
      {s.from === 49 && <Line13 />}
      {s.from === 53 && <Line14 />}
      {!s.owns && (
        <Singers
          from={s.from}
          voice={s.voice}
          now={s.now}
          chosen={s.chosen}
          mode={s.mode}
          start={s.start}
          owns={s.owns}
          marks={s.marks}
          viewer={s.viewer}
          choose={s.choose}
          tap={s.tap}
          plan={s.plan}
        />
      )}
      {s.owns && (
        <Conductors
          from={s.from}
          voice={s.voice}
          now={s.now}
          chosen={s.chosen}
          mode={s.mode}
          start={s.start}
          owns={s.owns}
          marks={s.marks}
          viewer={s.viewer}
          choose={s.choose}
          tap={s.tap}
          plan={s.plan}
        />
      )}
    </div>
  ),
}));

/** The second line. The last page has none. */
const Lower = pattern((s: PatternState<Overlay>) => ({
  [UI]: (
    <div style="position:relative;margin-bottom:10px">
      {s.from === 1 && <Line2 />}
      {s.from === 5 && <Line3 />}
      {s.from === 9 && <Line4 />}
      {s.from === 13 && <Line5 />}
      {s.from === 17 && <Line6 />}
      {s.from === 21 && <Line7 />}
      {s.from === 25 && <Line8 />}
      {s.from === 29 && <Line9 />}
      {s.from === 33 && <Line10 />}
      {s.from === 37 && <Line11 />}
      {s.from === 41 && <Line12 />}
      {s.from === 45 && <Line13 />}
      {s.from === 49 && <Line14 />}
      {!s.owns && (
        <Singers
          from={s.from + 4}
          voice={s.voice}
          now={s.now}
          chosen={s.chosen}
          mode={s.mode}
          start={s.start}
          owns={s.owns}
          marks={s.marks}
          viewer={s.viewer}
          choose={s.choose}
          tap={s.tap}
          plan={s.plan}
        />
      )}
      {s.owns && (
        <Conductors
          from={s.from + 4}
          voice={s.voice}
          now={s.now}
          chosen={s.chosen}
          mode={s.mode}
          start={s.start}
          owns={s.owns}
          marks={s.marks}
          viewer={s.viewer}
          choose={s.choose}
          tap={s.tap}
          plan={s.plan}
        />
      )}
    </div>
  ),
}));

export const Pages = pattern((
  s: PatternState<Overlay & { leaf: Verb<{ from: number }> }>,
) => ({
  [UI]: (
    <div style={WIDE}>
      <div style={SHEET}>
        <Upper
          from={s.from}
          voice={s.voice}
          now={s.now}
          chosen={s.chosen}
          mode={s.mode}
          start={s.start}
          owns={s.owns}
          marks={s.marks}
          viewer={s.viewer}
          choose={s.choose}
          tap={s.tap}
          plan={s.plan}
        />
        {s.from < 53 && (
          <Lower
            from={s.from}
            voice={s.voice}
            now={s.now}
            chosen={s.chosen}
            mode={s.mode}
            start={s.start}
            owns={s.owns}
            marks={s.marks}
            viewer={s.viewer}
            choose={s.choose}
            tap={s.tap}
            plan={s.plan}
          />
        )}
        <p style={`${ROW};justify-content:space-between`}>
          <button
            type="button"
            disabled={s.from === 1}
            onClick={() => s.leaf({ from: s.from <= 8 ? 1 : s.from - 8 })}
            style={QUIET}
          >
            Back
          </button>
          <span>
            Bars {s.from} to {s.from + 7 > 56 ? 56 : s.from + 7}
          </span>
          <button
            type="button"
            disabled={s.from + 7 >= 56}
            onClick={() => s.leaf({ from: s.from + 8 > 53 ? 53 : s.from + 8 })}
            style={QUIET}
          >
            On
          </button>
        </p>
      </div>
    </div>
  ),
}));

/** The singer's own staff at the bar that the conductor shows. */
export const Lens = pattern((
  s: PatternState<{ from: number; place: number; voice: number }>,
) => ({
  [UI]: (
    <div style={LENS}>
      <div style={under(s.voice, s.place)}>
        {s.from === 1 && <Line1 />}
        {s.from === 5 && <Line2 />}
        {s.from === 9 && <Line3 />}
        {s.from === 13 && <Line4 />}
        {s.from === 17 && <Line5 />}
        {s.from === 21 && <Line6 />}
        {s.from === 25 && <Line7 />}
        {s.from === 29 && <Line8 />}
        {s.from === 33 && <Line9 />}
        {s.from === 37 && <Line10 />}
        {s.from === 41 && <Line11 />}
        {s.from === 45 && <Line12 />}
        {s.from === 49 && <Line13 />}
        {s.from === 53 && <Line14 />}
        <div style={shade(s.voice)}></div>
        <div style={edge(s.place)}></div>
      </div>
    </div>
  ),
}));
