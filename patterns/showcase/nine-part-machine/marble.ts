/**
 * Styles for drawing the marble. Every panel uses these, so the marble that
 * leaves one panel is recognizably the one that enters the next.
 *
 * Views have no clock and no animation. All movement is a CSS transition from
 * the last position to the new one, so one element can make one movement in
 * each direction per turn. A panel nests four elements, and each adds its own
 * movement, which is how a marble can roll, then fall, then hop.
 *
 * These are strings and not one sub-pattern, which would read better, because
 * a page can install at most 32 plans. Every sub-pattern of every embedded
 * panel is a plan, and two programs that use the same one do not share it.
 */

import type { Coat, Hair } from "./panel.ts";

export function paint(coat: Coat): string {
  if (coat === "orange") return "#f2762e";
  if (coat === "teal") return "#38b6c9";
  if (coat === "yellow") return "#f4c430";
  if (coat === "pink") return "#e8527f";
  if (coat === "green") return "#62b356";
  return coat === "purple" ? "#9a6ad6" : "#9ec5d8";
}

/**
 * A hairdo is one element, placed from the top left of the marble, and its
 * shadows. SVG in a view is fixed when it is compiled and cannot change hair.
 */
export function hairdo(hair: Hair): string {
  if (hair === "quiff") {
    return "position:absolute;left:-2px;top:-8px;width:24px;height:14px;border-radius:12px 6px 10px 7px;background-color:#3b2417;box-shadow:inset 3px 3px 0px -1px #7a5034,9px -5px 0px 0px #3b2417";
  }
  if (hair === "beehive") {
    return "position:absolute;left:6px;top:-20px;width:16px;height:8px;border-radius:50%;background-color:#e0905a;box-shadow:0px 6px 0px 3px #b4562a,0px 11px 0px 6px #d0713a,0px 15px 0px 7px #a34f20";
  }
  if (hair === "mohawk") {
    return "position:absolute;left:11px;top:-14px;width:6px;height:16px;border-radius:3px 3px 0px 0px;background-color:#35d97c;box-shadow:-5px 3px 0px #29c46b,5px 3px 0px #29c46b,-10px 9px 0px -1px #1fa858,10px 9px 0px -1px #1fa858";
  }
  if (hair === "bob") {
    return "position:absolute;box-sizing:border-box;left:-3px;top:-9px;width:35px;height:33px;border-top:15px solid #241f38;border-left:6px solid #241f38;border-right:4px solid #241f38;border-radius:17px 17px 5px 5px;box-shadow:inset 0px 1px 0px #5b547d";
  }
  if (hair === "perm") {
    return "position:absolute;left:6px;top:-18px;width:16px;height:16px;border-radius:50%;background-color:#ab7bd1;box-shadow:-8px 6px 0px #9d6bc4,9px 6px 0px #9d6bc4,-13px 14px 0px #8e5bb5,14px 14px 0px #8e5bb5";
  }
  if (hair === "wet") {
    return "position:absolute;box-sizing:border-box;left:-1px;top:-2px;width:30px;height:18px;border-top:2px solid #3a5a63;border-left:2px solid #3a5a63;border-right:2px solid #3a5a63;border-radius:15px 15px 0px 0px;box-shadow:inset 5px 2px 0px -3px #3a5a63";
  }
  return "display:none";
}

/** The glass, 28 pixels across. */
export function glass(coat: Coat): string {
  return `position:absolute;left:0px;top:0px;width:28px;height:28px;border-radius:50%;background-color:${
    paint(coat)
  };box-shadow:inset -4px -5px 0px rgba(0,0,0,0.22),0px 2px 0px rgba(0,0,0,0.18)`;
}

/** Two eyes and the light on the glass, which are the shadows of one eye. */
export const face =
  "position:absolute;left:15px;top:11px;width:3px;height:5px;border-radius:2px;background-color:#1d1d22;box-shadow:6px 0px 0px #1d1d22,-8px -5px 0px 1px rgba(255,255,255,0.75)";

/** The piece of shelf the marble lands on, which waits at the right height. */
export function landing(door: number, color: string, width: number): string {
  return `position:absolute;left:0px;top:${
    door + 28
  }px;width:${width}px;height:6px;background-color:${color};transition:top 250ms ease-out`;
}

/** Around both marbles. */
export const track =
  "position:absolute;left:0px;top:0px;width:0px;height:0px;z-index:5";

/**
 * Two marbles take turns: `side` is 1 for odd visits and 0 for even ones.
 * While one is in play the other waits outside the left edge, so the next
 * marble never rolls in from where the last one left.
 */
function inPlay(visit: number, side: number): boolean {
  return visit > 0 && visit % 2 === side;
}

/**
 * Rolls to `x`. `timing` is a transition such as "900ms linear" or "300ms
 * ease-in 600ms". `door` is the height the marble came in at, from `ledge`.
 */
export function roll(
  visit: number,
  side: number,
  door: number,
  x: number,
  timing: string,
): string {
  return inPlay(visit, side)
    ? `position:absolute;left:${x}px;top:${door}px;transition:left ${timing},top 1ms linear`
    : `position:absolute;left:-44px;top:${door}px;transition:left 1ms linear`;
}

/** Falls or climbs from the door to `y`. */
export function fall(
  visit: number,
  side: number,
  door: number,
  y: number,
  timing: string,
): string {
  return inPlay(visit, side)
    ? `position:relative;top:${y - door}px;transition:top ${timing}`
    : "position:relative;top:0px;transition:top 1ms linear";
}

/** The two halves of a hop. Each time `hops` goes up by one, it hops once. */
export function up(hops: number): string {
  return hops % 2 === 1
    ? "position:relative;top:-14px;transition:top 150ms ease-out"
    : "position:relative;top:0px;transition:top 170ms ease-in 150ms";
}
export function down(hops: number): string {
  return hops % 2 === 1
    ? "position:relative;top:14px;width:28px;height:28px;transition:top 170ms ease-in 150ms"
    : "position:relative;top:0px;width:28px;height:28px;transition:top 150ms ease-out";
}
