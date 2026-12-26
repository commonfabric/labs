/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The front of the pub beside the harbor. One pixel is one centimeter, so the
 * snow in the drawing reaches as high as it did or as people say it did.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { snowDepth } from "./words.ts";

/** Pixels of ground below the wall. */
const GROUND = 26;

/** The drawing's frame. */
const SCENE =
  "position:relative;overflow:hidden;height:250px;border-radius:14px;background-color:#cfd9e2";

/**
 * The sky and the harbor, by how warm it was. Two of these lie over each other:
 * one for what the viewer chooses, and one for what the station measured.
 */
function skyStyle(temperature: number, shown: boolean): string {
  const color = temperature < -8
    ? "#8fb4d6"
    : temperature < -2
    ? "#b4cadb"
    : temperature < 4
    ? "#a9b3bb"
    : temperature < 10
    ? "#c3d0d6"
    : temperature < 16
    ? "#a9d3ea"
    : "#7cc4ec";
  return "position:absolute;left:0;right:252px;top:0;height:150px;" +
    `background-color:${color};opacity:${shown ? 1 : 0};` +
    "transition:background-color 900ms ease,opacity 500ms ease";
}

/** The water below the sky, which turns white when it freezes. */
function seaStyle(temperature: number, shown: boolean): string {
  const color = temperature < -8
    ? "#f1f7fb"
    : temperature >= 10
    ? "#3f86a8"
    : "#4c6b7f";
  return "position:absolute;left:0;right:252px;top:150px;height:74px;" +
    `background-color:${color};opacity:${shown ? 1 : 0};` +
    "transition:background-color 900ms ease,opacity 500ms ease";
}

/** The ground in front of the wall. */
function groundStyle(week: number): string {
  return `position:absolute;left:0;right:0;bottom:0;height:${GROUND}px;` +
    `background-color:${week < 16 || week > 43 ? "#7d9460" : "#8b8069"}`;
}

/** Snow that lies as deep as the given number of centimeters. */
function snowStyle(depth: number, shown: boolean): string {
  return "position:absolute;left:0;right:0;bottom:0;" +
    `height:${depth > 0 ? depth + GROUND : 0}px;` +
    `background-color:#ffffff;opacity:${shown ? 0.95 : 0};` +
    "box-shadow:0 -3px 6px #dce8f1;border-radius:7px 9px 0 0;" +
    "transition:height 1400ms ease-in-out";
}

/** A line at the height that some people remember. */
export function levelStyle(depth: number): string {
  return "position:absolute;left:0;right:0;z-index:2;" +
    `bottom:${depth + GROUND - 2}px;border-top:2px dashed #14233a`;
}

/** The name on such a line. Names stand side by side in the order of writing. */
export function levelNameStyle(order: number): string {
  return "position:absolute;bottom:3px;padding:1px 7px;border-radius:999px;" +
    "background-color:#14233a;color:#ffffff;font-size:12px;line-height:1.4;" +
    `font-weight:600;white-space:nowrap;left:${order * 74 + 6}px`;
}

/** The glass of the thermometer on the wall. */
const GLASS =
  "position:absolute;right:122px;top:28px;width:12px;height:104px;border-radius:6px;background-color:#f7f3ea;border:1px solid #d8cfbd;box-sizing:border-box";

/** The column in the thermometer. */
function columnStyle(temperature: number, shown: boolean): string {
  const height = Math.max(2, Math.min(94, (temperature + 16) * 2.4));
  return "position:absolute;right:126px;width:4px;border-radius:2px;" +
    `bottom:122px;height:${shown ? height : 2}px;` +
    "background-color:#c1272d;transition:height 1200ms ease-in-out";
}

/** What the scene shows. The viewer's choices are -1 when there is none. */
interface SceneInput {
  week: number;
  warmth: number;
  snow: number;
  /** Whether the viewer may see the reading. */
  open: boolean;
  temperature: number;
  depth: number;
}

/**
 * The viewer's choice lies under the reading. When a memory is written down, the
 * snow moves from the remembered depth to the measured one.
 */
export const Scene = pattern((s: PatternState<SceneInput>) => ({
  [UI]: (
    <div style={SCENE}>
      <div style={skyStyle(s.warmth * 6 - 11, s.warmth >= 0)} />
      <div style={seaStyle(s.warmth < 0 ? 0 : s.warmth * 6 - 11, true)} />
      <div style={skyStyle(s.temperature, s.open)} />
      <div style={seaStyle(s.temperature, s.open)} />
      <div style="position:absolute;right:0;top:0">
        <svg
          viewBox="-180 0 560 250"
          width="560"
          height="250"
        >
          <path
            d="M-180 126 L-148 116 L-112 130 L-66 102 L-26 124 L0 132 L30 112 L62 124 L98 100 L128 118 L128 150 L-180 150 Z"
            fill="#7d93a6"
          />
          <rect x="40" y="96" width="9" height="30" fill="#f4f6f8" />
          <rect x="40" y="104" width="9" height="7" fill="#b3372b" />
          <path d="M38 96 L51 96 L44.5 89 Z" fill="#b3372b" />
          <path d="M52 176 L100 176 L92 188 L60 188 Z" fill="#f4f6f8" />
          <path d="M57 180 L96 180 L95 182 L58 182 Z" fill="#2c6e8f" />
          <path d="M74 176 L74 150 L76 150 L76 176 Z" fill="#5d4a3a" />
          <path d="M77 153 L92 173 L77 173 Z" fill="#e8dcc6" />
          <rect x="128" y="0" width="252" height="224" fill="#a63a2c" />
          <path
            d="M128 18 H380 M128 36 H380 M128 54 H380 M128 72 H380 M128 90 H380 M128 108 H380 M128 126 H380 M128 144 H380 M128 162 H380 M128 180 H380 M128 198 H380"
            stroke="#8f2f23"
            strokeWidth="1.5"
            fill="none"
          />
          <rect x="128" y="0" width="10" height="224" fill="#f7f3ea" />
          <rect x="128" y="212" width="252" height="12" fill="#7a7f86" />
          <rect x="154" y="28" width="78" height="106" fill="#f7f3ea" />
          <rect x="161" y="35" width="64" height="92" fill="#ffd982" />
          <path
            d="M193 35 V127 M161 81 H225"
            stroke="#f7f3ea"
            strokeWidth="5"
            fill="none"
          />
          <rect x="149" y="130" width="88" height="6" fill="#e6dfd0" />
          <path
            d="M200 127 C199 112 206 108 209 106 L208 99 L212 102 L217 102 L221 99 L220 107 C223 113 222 121 221 127 Z"
            fill="#33302f"
          />
          <rect x="282" y="18" width="84" height="206" fill="#f7f3ea" />
          <rect x="290" y="26" width="68" height="198" fill="#23493f" />
          <rect x="299" y="38" width="50" height="58" fill="#ffd982" />
          <path d="M324 38 V96" stroke="#23493f" strokeWidth="4" fill="none" />
          <rect x="299" y="134" width="50" height="76" fill="#1d3d35" />
          <circle cx="298" cy="119" r="4" fill="#e9c46a" />
          <path
            d="M254 224 V200 H262 V215 H271 V224 Z M266 224 V200 H274 V215 H283 V224 Z"
            fill="#3b2f2a"
          />
        </svg>
      </div>
      <div style={GLASS} />
      <div style={columnStyle(s.warmth * 6 - 11, s.warmth >= 0)} />
      <div style={columnStyle(s.temperature, s.open)} />
      <div style={groundStyle(s.week)} />
      <div style={snowStyle(snowDepth(s.snow), s.snow >= 0)} />
      <div style={snowStyle(s.open ? s.depth : snowDepth(s.snow), s.open)} />
    </div>
  ),
}));
