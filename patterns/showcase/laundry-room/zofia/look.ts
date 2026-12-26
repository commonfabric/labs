/**
 * Styles for somebody with poor sight: yellow and white on near-black, one
 * thing at a time, and type that grows with the width of the screen. The
 * largest size fits "wieczorem" across a phone.
 *
 * The colors: night #0c0c14, yellow #ffd92e, white #ffffff, taken #8d8da0.
 */

import type { Part } from "./words.ts";

export const page: string =
  "box-sizing:border-box;min-height:100vh;padding:20px 18px 40px;background-color:#0c0c14;color:#ffffff;font-family:Arial,Helvetica,sans-serif;font-size:calc(21px + 0.9vw);line-height:1.25;font-weight:700";

export const today: string = "margin:0 0 22px;font-size:calc(19px + 0.7vw)";

export const label: string = "margin:0 0 4px;font-size:calc(26px + 1.4vw)";

export const huge: string =
  "display:block;font-size:calc(36px + 6.2vw);line-height:1.02;letter-spacing:-0.5px;color:#ffd92e";

export const when: string =
  "margin:0;display:flex;gap:10px 28px;flex-wrap:wrap;align-items:center";

export const whenText: string = "flex:none;max-width:100%";

export const place: string =
  "margin:18px 0 0;display:flex;flex-wrap:wrap;gap:4px 26px;align-items:center;font-size:calc(30px + 3vw);line-height:1.1";

export const number: string =
  "display:inline-block;box-sizing:border-box;width:calc(48px + 4vw);height:calc(48px + 4vw);line-height:calc(34px + 4vw);border:7px solid #ffffff;border-radius:50%;text-align:center;margin-left:12px";

export const hours: string = "font-size:calc(24px + 1.6vw)";

export const freed: string =
  "margin:14px 0 0;font-size:calc(29px + 1.8vw);line-height:1.15";

export const note: string = "margin:16px 0 0;font-size:calc(23px + 1.2vw)";

export const buttons: string =
  "margin-top:30px;display:grid;gap:16px;grid-template-columns:repeat(auto-fit, minmax(300px, 1fr))";

export const main: string =
  "box-sizing:border-box;width:100%;min-height:calc(82px + 2vw);padding:12px 18px;border:5px solid #ffd92e;border-radius:20px;background-color:#ffd92e;color:#0c0c14;font-family:inherit;font-size:calc(31px + 1.6vw);line-height:1.1;font-weight:700;cursor:pointer";

export const other: string =
  "box-sizing:border-box;width:100%;min-height:calc(82px + 2vw);padding:12px 18px;border:5px solid #ffffff;border-radius:20px;background-color:#0c0c14;color:#ffffff;font-family:inherit;font-size:calc(31px + 1.6vw);line-height:1.1;font-weight:700;cursor:pointer";

export const question: string =
  "margin:0 0 18px;font-size:calc(32px + 2.2vw);line-height:1.1;color:#ffd92e";

export const choices: string =
  "display:grid;gap:14px;grid-template-columns:repeat(auto-fit, minmax(300px, 1fr))";

export const choice: string =
  "box-sizing:border-box;width:100%;min-height:96px;padding:12px 20px;display:flex;flex-direction:column;gap:3px;align-items:flex-start;justify-content:center;text-align:left;border:4px solid #ffffff;border-radius:18px;background-color:#0c0c14;color:#ffffff;font-family:inherit;font-size:calc(33px + 0.7vw);line-height:1.1;font-weight:700;cursor:pointer";

export const taken: string =
  "box-sizing:border-box;width:100%;min-height:96px;padding:12px 20px;display:flex;flex-direction:column;gap:3px;align-items:flex-start;justify-content:center;text-align:left;border:4px dashed #8d8da0;border-radius:18px;background-color:#0c0c14;color:#b9b9c8;font-family:inherit;font-size:calc(33px + 0.7vw);line-height:1.1;font-weight:700;margin:0";

export const small: string = "font-size:calc(22px + 0.4vw);font-weight:400";

export const doorField: string =
  "box-sizing:border-box;width:100%;margin-top:18px;padding:10px 20px;border:5px solid #ffffff;border-radius:20px;background-color:#ffffff;color:#0c0c14;font-family:inherit;font-size:calc(48px + 3vw);font-weight:700";

/** The arc of the sun, with the horizon below it. */
export const sky: string =
  "position:relative;display:block;flex:none;width:calc(120px + 9vw);aspect-ratio:4 / 3;line-height:0";

/** The place of the sun on its arc, or in the evening the moon. */
export function sun(part: Part): string {
  return `${
    part === "morning"
      ? "left:2%;top:42%"
      : part === "midday"
      ? "left:35%;top:5%"
      : part === "afternoon"
      ? "left:65%;top:28%"
      : "left:35%;top:12%"
  };position:absolute;display:block;width:30%;height:40%;overflow:hidden;border-radius:50%;background-color:#ffd92e;transition:left 700ms ease-in-out, top 700ms ease-in-out`;
}

/** Covers part of the disk, which leaves a crescent in the evening. */
export function moonShadow(part: Part): string {
  return `${
    part === "evening" ? "left:34%" : "left:110%"
  };position:absolute;display:block;top:-14%;width:92%;height:92%;border-radius:50%;background-color:#0c0c14`;
}

/** Holds the words that show at once after a press, until the board answers. */
export const waiting: string =
  "position:sticky;bottom:0;z-index:2;height:0;display:flex;align-items:flex-end";

/** An empty line has no height, so nothing shows until there are words. */
export const waitingText: string =
  "width:100%;font-size:calc(30px + 3vw);line-height:1.7;text-align:center;color:#0c0c14;background-color:#ffd92e";

/** Whose screen this is. */
export const person: string =
  "margin:0 0 18px;display:flex;align-items:center;gap:14px;font-size:24px;line-height:1.3";

/** Her initial, and the picture from her profile on top of it. */
export const portrait: string =
  "position:relative;display:inline-block;flex:none;width:56px;height:56px;line-height:56px;border-radius:50%;overflow:hidden;text-align:center;font-weight:700;background-color:white;color:#1c1c28";

export const photo: string =
  "position:absolute;left:0;top:0;width:56px;height:56px;object-fit:cover";
