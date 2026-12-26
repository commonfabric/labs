/** The words, colors and measures that both sides of the shop share. */

import { ASLEEP, AWAY, BITES, EMPTY, LOUD, MELTS } from "./icons.ts";

/** The picture of one of the six complaints. */
export function problemInk(problem: number): string {
  if (problem === 1) return EMPTY;
  if (problem === 2) return ASLEEP;
  if (problem === 3) return AWAY;
  if (problem === 4) return BITES;
  return problem === 5 ? MELTS : LOUD;
}

export function problemText(problem: number): string {
  if (problem === 1) return "There is nothing in it";
  if (problem === 2) return "It is asleep";
  if (problem === 3) return "It ran away";
  if (problem === 4) return "It bites";
  return problem === 5 ? "It is melting" : "It is too loud";
}

export function coinText(count: number): string {
  return count === 1 ? "1 coin" : `${count} coins`;
}

/** What a screen reader says for a thing on Mika's side. */
export function thingText(called: string, price: number): string {
  return `${called === "" ? "A drawing" : called}, ${coinText(price)}`;
}

export const PAGE =
  "box-sizing:border-box;flex:1 1 0;min-height:0;overflow-y:auto;padding:18px 16px 40px;background:#cfe4dd;color:#3d2a1c;font-family:ui-rounded, SF Pro Rounded, Nunito, Avenir Next, system-ui, sans-serif;font-size:17px;line-height:1.4";
export const COLUMNS =
  "display:flex;flex-wrap:wrap;gap:22px;max-width:1240px;margin:0 auto;align-items:flex-start;justify-content:center";
/** On a phone the second column stands above the first. */
export const TOOLS_FIRST =
  "display:flex;flex-wrap:wrap-reverse;gap:22px;max-width:1240px;margin:0 auto;align-items:flex-end;justify-content:center";
export const LEFT = "flex:1 1 640px;min-width:0;max-width:780px";
export const RIGHT =
  "flex:1 1 330px;min-width:0;max-width:780px;display:grid;gap:18px";
export const AWNING =
  "display:flex;position:relative;z-index:1;margin:0 -8px -12px;border-top:10px solid #8a5a33;border-radius:8px 8px 0 0";
export const BOX =
  "background:#c99961;border:6px solid #b07f49;border-radius:0 0 10px 10px;padding:30px 14px 14px;box-shadow:0 10px 0 #b9966c, 0 18px 26px rgba(61,42,28,0.25)";
export const SHELVES =
  "display:grid;grid-template-columns:repeat(auto-fill, minmax(150px, 1fr));gap:12px";
export const HOLE =
  "box-sizing:border-box;height:100%;min-height:204px;padding:9px 6px 0;background:#9c6d3e;border-bottom:9px solid #dcae76;border-radius:4px;box-shadow:inset 0 14px 16px rgba(61,42,28,0.4);display:grid;justify-items:center;align-items:end";
export const SHEET =
  "background:#fffdf6;box-shadow:0 2px 5px rgba(61,42,28,0.45);border-radius:2px";
export const TAPE =
  "margin:-9px 0 6px;padding:4px 10px;background:#ffe9a3;border-radius:2px;box-shadow:0 1px 2px rgba(61,42,28,0.35);position:relative;z-index:1";
export const BIG =
  "display:block;padding:8px;border:0 solid #fffdf6;border-radius:22px;background:#fffdf6;cursor:pointer;box-shadow:0 5px 0 #a98a63, 0 8px 12px rgba(61,42,28,0.2)";
export const CARD =
  "background:#fffdf6;border-radius:18px;padding:16px;box-shadow:0 4px 0 #b9cfc8";
export const PRESS =
  "min-height:48px;padding:10px 20px;border:0 solid #2f7d4a;border-radius:24px;background:#2f7d4a;color:#ffffff;font-size:18px;font-weight:700;font-family:inherit;cursor:pointer";
export const QUIET =
  "min-height:44px;padding:8px 14px;border:2px solid #c9b79c;border-radius:22px;background:#fffdf6;color:#3d2a1c;font-size:16px;font-family:inherit;cursor:pointer";
export const H2 = "margin:0;font-size:22px;line-height:1.2;font-weight:800";
export const NOTE = "margin:0;color:#6a5442;font-size:16px";

/** One scallop of the awning. */
export function stripeStyle(color: string): string {
  return `flex:1 1 0;height:42px;border-radius:0 0 40px 40px;box-shadow:0 5px 5px rgba(61,42,28,0.3);background:${color}`;
}
