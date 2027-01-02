/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The parts of a page that only show something. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { long, short } from "./calendar.ts";
import { ClioPicture } from "./clio.tsx";
import { FACT, FIGURE, HEADING, PLATE } from "./styles.ts";
import type { Zoom } from "./state.ts";
import { count, inView } from "./words.ts";

/** The number of a line. The page defines its two colors. */
export const Plate = pattern((p: PatternState<{ number: number }>) => ({
  [UI]: (
    <span
      style={`--b${p.number}:inherit;--o${p.number}:inherit;${PLATE};background-color:var(--b${p.number});color:var(--o${p.number})`}
    >
      {p.number}
    </span>
  ),
}));

interface ReportProps {
  year: number;
  stops: number;
  /** The line with the most stops, and how many. */
  busiest: string;
  meetings: number;
  /** Days without service. */
  closed: number;
}

/** What the whole network says about its year. */
export const ServiceReport = pattern((p: PatternState<ReportProps>) => ({
  [UI]: (
    <div>
      <h2 style={HEADING}>Service report {p.year}</h2>
      <p style={FACT}>
        <strong style={FIGURE}>{p.stops}</strong>
        <span>days worth a stop. Busiest: {p.busiest}.</span>
      </p>
      <p style={FACT}>
        <strong style={FIGURE}>{p.meetings}</strong>
        <span>of them on two lines at once.</span>
      </p>
      <p style={FACT}>
        <strong style={FIGURE}>{p.closed}</strong>
        <span>days without service.</span>
      </p>
      <p style="margin:18px 0 0;color:#55637a">
        Press a line to follow it and change it. Press a stop to read it.
      </p>
    </div>
  ),
}));

interface StoryProps {
  name: string;
  date: string;
  note: string;
  /** Whether to show the drawing of the Clio. */
  drawing: boolean;
  /** What to say about closed track before the stop, or "". */
  closed: string;
}

/** What happened at a stop. */
export const StopStory = pattern((p: PatternState<StoryProps>) => ({
  [UI]: (
    <div role="status">
      {p.drawing && (
        <ClioPicture label="Drawing of a yellow Clio with its hood open on a hill road, and two people beside a spare wheel" />
      )}
      <div style="padding:12px 14px 0">
        <h2 style="margin:0;font-size:26px;line-height:29px;font-weight:700">
          {p.name}
        </h2>
        <p style="margin:3px 0 0;color:#55637a">{long(p.date)}</p>
        {p.note !== "" && (
          <p style="margin:9px 0 0;font-size:18px;line-height:24px">{p.note}</p>
        )}
        {p.closed !== "" && <p style="margin:9px 0 0">{p.closed}</p>}
      </div>
    </div>
  ),
}));

interface DiagramProps {
  date: string;
  name: string;
  line: number;
}

/** One stop in the diagram of its line, which runs downward. */
export const DiagramStop = pattern((p: PatternState<DiagramProps>) => ({
  [UI]: (
    <div style="display:flex">
      <span style="display:block;flex-shrink:0;width:58px;padding:5px 0;color:#55637a;font-variant-numeric:tabular-nums">
        {short(p.date)}
      </span>
      <span
        style={`--b${p.line}:inherit;display:block;flex-shrink:0;width:10px;margin:0 16px 0 10px;background-color:var(--b${p.line})`}
      >
        <span style="display:block;width:8px;height:8px;margin:12px 1px 0;border-radius:4px;background-color:#ffffff" />
      </span>
      <span style="display:block;padding:5px 0;font-weight:600">{p.name}</span>
    </div>
  ),
}));

interface LetterProps {
  line: number;
  /** Whether this installation has the address of an empty line. */
  possible: boolean;
  /** The text the person gets, or "" if it cannot say who gives the line. */
  text: string;
  /** How many stops of the line are also on another one. */
  meetings: number;
}

/** Shows what a person gets with a line, and says what they do not get. */
export const Letter = pattern((p: PatternState<LetterProps>) => ({
  [UI]: (
    <div>
      <h3 style="margin:0;font-size:21px;line-height:26px">
        Give line {p.line} away
      </h3>
      {p.text === ""
        ? (
          <p style="margin:8px 0 0">
            You have no profile yet, so the line cannot say who gives it. Make a
            profile in Home, and then come back to this line.
          </p>
        )
        : (
          <div>
            <p style="margin:8px 0 0">
              This is all they get. The line gets a page of its own, which both
              of you can change. New stops on that page, and what they write
              under “No service”, show on your map.
            </p>
            <div style="margin:10px 0 0;padding:10px 12px;max-height:220px;overflow-y:auto;background-color:#f1f4f8;border-radius:4px;font-size:14px;line-height:19px;white-space:pre-wrap;overflow-wrap:anywhere">
              {p.text}
            </div>
            <p style="margin:10px 0 0">
              They do not get your other lines, their names, your photos, or
              that {count(p.meetings, "of these days is", "of these days are")}
              {" "}
              also on another line. The number {p.line}{" "}
              does say that there are others.
            </p>
            <p style="margin:10px 0 0">
              {p.possible
                ? "Say who gets it, and then press “create…”. A window with technical details asks you to confirm. The new page takes a moment."
                : "Lines cannot be given here yet. Whoever installed this map has to add the address of an empty line to it."}
            </p>
          </div>
        )}
    </div>
  ),
}));

/** Says what became of the pasted rows that hold no day. */
export const Unread = pattern((p: PatternState<{ rows: number }>) => ({
  [UI]: (
    <div
      role="status"
      style="margin:14px 0 0;padding:10px 12px;border-left:6px solid #d7263d;background-color:#fbeef0"
    >
      No day found in{" "}
      {count(p.rows, "row", "rows")}. The text is still in the box above. Put a
      date in front, such as “14 March”, and try again.
    </div>
  ),
}));

interface GapProps {
  line: number;
  /** The days without service, as text. */
  days: string;
  why: string;
}

/** Closed track in the diagram of a line. */
export const DiagramGap = pattern((p: PatternState<GapProps>) => ({
  [UI]: (
    <div
      style={`--b${p.line}:inherit;margin:0 0 0 72px;padding:8px 0 8px 22px;border-left:2px dashed var(--b${p.line});color:#55637a`}
    >
      No service, {p.days}
      {p.why !== "" && <br />}
      {p.why}
    </div>
  ),
}));

interface FoundProps {
  date: string;
  name: string;
  /** Whether it goes on the map. */
  taken: boolean;
}

/** A day that was found in pasted text. */
export const FoundDay = pattern((p: PatternState<FoundProps>) => ({
  [UI]: (
    <div style="display:flex;flex:1;gap:8px">
      <span style="flex-shrink:0;width:54px;color:#55637a">
        {short(p.date)}
      </span>
      <span
        style={`flex:1;${
          p.taken
            ? "font-weight:600"
            : "color:#66727f;text-decoration:line-through"
        }`}
      >
        {p.name}
      </span>
    </div>
  ),
}));

interface ViewProps {
  zoom: Zoom;
  month: number;
  year: number;
}

/** The months in view, in words. */
export const InView = pattern((p: PatternState<ViewProps>) => ({
  [UI]: (
    <span
      role="status"
      style="margin:0 0 0 6px;font-size:20px;font-weight:600"
    >
      {inView(p.zoom, p.month, p.year)}
    </span>
  ),
}));
