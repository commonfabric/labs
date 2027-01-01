/** @jsxImportSource @commonfabric/pattern-language */

/** What lies over a bar of the score: the marks in pencil and the button. */

import {
  pattern,
  type PatternState,
  type Principal,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { BREAK, CELL, CLEF, LAYER, PENCIL, shade, staff } from "./look.ts";
import type { Mark } from "./schemas.ts";

/** What the page gives to the overlay. */
export interface Overlay {
  /** The first bar of the line. */
  from: number;
  voice: number;
  now: number;
  chosen: number;
  mode: number;
  start: number;
  owns: boolean;

  /** All marks. The view shows only those that this person may read. */
  marks: Mark[];
  viewer: Principal;
  choose: Verb<{ bar: number }>;
  tap: Verb<{ bar: number }>;
  plan: Verb<{ bar: number; first: number }>;
}

/** The rim of a bar: thick red while the conductor shows it to everybody. */
function rim(shown: boolean, chosen: boolean): string {
  return `position:absolute;left:0;top:0;width:100%;height:100%;padding:0;cursor:pointer;background:transparent;border-radius:6px;border:${
    shown
      ? "4px solid #b3261e"
      : chosen
      ? "3px solid #3b5382"
      : "1px solid transparent"
  }`;
}

/** What this singer has written at a bar. A singer has one mark for each. */
function wordsAt(
  marks: readonly Mark[],
  viewer: Principal,
  bar: number,
): string {
  return marks.find((m) => m.bar === bar && m.singer === viewer && !m.sample)
    ?.words ?? "";
}

function countAt(marks: readonly Mark[], bar: number, voice: number): number {
  return marks.filter((m) => m.bar === bar && m.voice === voice).length;
}

/** Where a singer reads their own words again. */
function pencil(voice: number, words: string): string {
  return words === ""
    ? "display:none"
    : `${PENCIL};position:absolute;left:5%;right:4%;top:${
      staff(voice) - 8
    }%;border-bottom:2px solid #3b5382;padding-bottom:2px`;
}

/** How many singers of one voice have trouble here, for the conductor. */
function count(voice: number, singers: number): string {
  return singers === 0
    ? "display:none"
    : `position:absolute;right:4px;top:${
      staff(voice) - 1
    }%;min-width:21px;text-align:center;font-size:13.5px;line-height:21px;background:#3b5382;color:#ffffff;border-radius:11px`;
}

/** One bar that a singer sees: the own line, the own words and the button. */
export const Singers = pattern((s: PatternState<Overlay>) => ({
  [UI]: (
    <div style={LAYER}>
      <div style={CLEF}></div>
      {[0, 1].map((k) => (
        <div style={CELL}>
          <div style={shade(s.voice)}></div>
          <span style="position:absolute;left:4px;top:-1px;font-size:12.5px;color:#7b2d26">
            {s.from + k}
          </span>
          <span style={pencil(s.voice, wordsAt(s.marks, s.viewer, s.from + k))}>
            {wordsAt(s.marks, s.viewer, s.from + k)}
          </span>
          <button
            type="button"
            aria-label={`Bar ${s.from + k}`}
            aria-pressed={s.chosen === s.from + k}
            onClick={() =>
              s.choose({ bar: s.chosen === s.from + k ? 0 : s.from + k })}
            style={rim(s.now === s.from + k, s.chosen === s.from + k)}
          />
        </div>
      ))}
      <div style={BREAK}></div>
      {[2, 3].map((k) => (
        <div style={CELL}>
          <div style={shade(s.voice)}></div>
          <span style="position:absolute;left:4px;top:-1px;font-size:12.5px;color:#7b2d26">
            {s.from + k}
          </span>
          <span style={pencil(s.voice, wordsAt(s.marks, s.viewer, s.from + k))}>
            {wordsAt(s.marks, s.viewer, s.from + k)}
          </span>
          <button
            type="button"
            aria-label={`Bar ${s.from + k}`}
            aria-pressed={s.chosen === s.from + k}
            onClick={() =>
              s.choose({ bar: s.chosen === s.from + k ? 0 : s.from + k })}
            style={rim(s.now === s.from + k, s.chosen === s.from + k)}
          />
        </div>
      ))}
    </div>
  ),
}));

/** One bar that the conductor sees: how many of each voice have trouble. */
export const Conductors = pattern((s: PatternState<Overlay>) => ({
  [UI]: (
    <div style={LAYER}>
      <div style={CLEF}></div>
      {[0, 1].map((k) => (
        <div style={CELL}>
          <div style={shade(s.voice)}></div>
          <span style="position:absolute;left:4px;top:-1px;font-size:12.5px;color:#7b2d26">
            {s.from + k}
          </span>
          {[1, 2, 3, 4, 5].map((v) => (
            <span
              style={count(
                v,
                countAt(s.marks, s.from + k, v),
              )}
            >
              {countAt(s.marks, s.from + k, v)}
            </span>
          ))}
          {s.mode === 0 && (
            <button
              type="button"
              aria-label={`Bar ${s.from + k}`}
              aria-pressed={s.chosen === s.from + k}
              onClick={() =>
                s.choose({ bar: s.chosen === s.from + k ? 0 : s.from + k })}
              style={rim(s.now === s.from + k, s.chosen === s.from + k)}
            />
          )}
          {s.mode === 1 && (
            <button
              type="button"
              aria-label={`Rehearse bar ${s.from + k}`}
              onClick={() => s.plan({ bar: s.from + k, first: s.start })}
              style={rim(s.now === s.from + k, s.start === s.from + k)}
            />
          )}
          {s.mode === 2 && (
            <button
              type="button"
              aria-label={`Show bar ${s.from + k} to everybody`}
              onClick={() => s.tap({ bar: s.from + k })}
              style={rim(s.now === s.from + k, false)}
            />
          )}
        </div>
      ))}
      <div style={BREAK}></div>
      {[2, 3].map((k) => (
        <div style={CELL}>
          <div style={shade(s.voice)}></div>
          <span style="position:absolute;left:4px;top:-1px;font-size:12.5px;color:#7b2d26">
            {s.from + k}
          </span>
          {[1, 2, 3, 4, 5].map((v) => (
            <span
              style={count(
                v,
                countAt(s.marks, s.from + k, v),
              )}
            >
              {countAt(s.marks, s.from + k, v)}
            </span>
          ))}
          {s.mode === 0 && (
            <button
              type="button"
              aria-label={`Bar ${s.from + k}`}
              aria-pressed={s.chosen === s.from + k}
              onClick={() =>
                s.choose({ bar: s.chosen === s.from + k ? 0 : s.from + k })}
              style={rim(s.now === s.from + k, s.chosen === s.from + k)}
            />
          )}
          {s.mode === 1 && (
            <button
              type="button"
              aria-label={`Rehearse bar ${s.from + k}`}
              onClick={() => s.plan({ bar: s.from + k, first: s.start })}
              style={rim(s.now === s.from + k, s.start === s.from + k)}
            />
          )}
          {s.mode === 2 && (
            <button
              type="button"
              aria-label={`Show bar ${s.from + k} to everybody`}
              onClick={() => s.tap({ bar: s.from + k })}
              style={rim(s.now === s.from + k, false)}
            />
          )}
        </div>
      ))}
    </div>
  ),
}));
