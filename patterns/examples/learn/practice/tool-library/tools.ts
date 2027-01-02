/** What is stored for a tool, how long a loan has left, and the drawings. */

import type { Default, Principal } from "@commonfabric/pattern-language";

export type Kind =
  | "drill"
  | "ladder"
  | "saw"
  | "spade"
  | "hammer"
  | "barrow"
  | "wrench"
  | "box";

export interface Tool {
  name: string;
  kind: Kind;

  /** The days that one loan may last. */
  days: number;

  /** Whether the owner keeps it at home. Somebody may still have to return it. */
  home: boolean;
}

/**
 * Whose a tool is. A tool without such a row belongs to the shed. This is a
 * list of its own because a starting row cannot name a person.
 */
export interface Ownership {
  tool: Tool;
  by: Principal;
}

/** One place in the line for a tool. The line has the order of the list. */
export interface Loan {
  tool: Tool;
  by: Principal;

  /** The day it was taken, counted as `utcDay` counts. Absent while waiting. */
  since?: number;
}

/** The tools in the shed of a new page. */
export type ShedTools = Default<Tool[], [
  { name: "Cordless drill"; kind: "drill"; days: 3; home: false },
  { name: "Tall ladder"; kind: "ladder"; days: 2; home: false },
  { name: "Hand saw"; kind: "saw"; days: 7; home: false },
  { name: "Spade"; kind: "spade"; days: 7; home: false },
  { name: "Claw hammer"; kind: "hammer"; days: 7; home: false },
  { name: "Wheelbarrow"; kind: "barrow"; days: 2; home: false },
  { name: "Pipe wrench"; kind: "wrench"; days: 3; home: false },
  { name: "Tile cutter in its box"; kind: "box"; days: 5; home: false },
]>;

/** Days until a loan ends. Below zero, the tool is late. */
export function daysLeft(since: number, days: number, today: number): number {
  return since + days - today;
}

export function dueText(left: number): string {
  if (left < -1) return `${-left} days late`;
  if (left === -1) return "1 day late";
  if (left === 0) return "back today";
  if (left === 1) return "back tomorrow";
  return `back in ${left} days`;
}

/**
 * When somebody gets a tool, if `ahead` people wait before them and each keeps
 * it for the whole time. Nobody knows when a late tool comes back, so the count
 * then begins today.
 */
export function turnText(left: number, ahead: number, days: number): string {
  const wait = Math.max(0, left) + ahead * days;
  if (wait === 0) return "You are next, when it is back";
  return wait === 1 ? "Your turn tomorrow" : `Your turn in about ${wait} days`;
}

/** Chooses a drawing for a tool that somebody adds. */
export function kindOf(name: string): Kind {
  const text = name.toLowerCase();
  if (text.includes("drill")) return "drill";
  if (text.includes("ladder")) return "ladder";
  if (text.includes("saw")) return "saw";
  if (text.includes("spade") || text.includes("shovel")) return "spade";
  if (text.includes("hammer")) return "hammer";
  if (text.includes("barrow")) return "barrow";
  if (text.includes("wrench")) return "wrench";
  return "box";
}

/** The outline of a tool in a drawing of 120 by 100. */
export function outline(kind: Kind): string {
  switch (kind) {
    case "drill":
      return "M22 26Q22 20 28 20H74L84 25H90V28H108V32H90V36H84L74 42H50L56 70H66V84H32V70H38L34 42H28Q22 42 22 36Z";
    case "ladder":
      return "M42 6H78V94H70V84H50V94H42ZM50 12V24H70V12ZM50 30V42H70V30ZM50 48V60H70V48ZM50 66V78H70V66Z";
    case "saw":
      return "M12 38Q12 28 22 28H38L110 44V54l-4 5-4-3.7-4 5-4-3.7-4 5-4-3.7-4 5-4-3.7-4 5-4-3.7-4 5-4-3.7-4 5-4-3.7-4 5-4-3.7L38 68H22Q12 68 12 58ZM21 40V56H30V40Z";
    case "spade":
      return "M46 8H74V15H63.5V50H76V72Q76 86 60 94Q44 86 44 72V50H56.5V15H46Z";
    case "hammer":
      return "M36 16H72Q84 16 90 28L82 32Q77 30 70 32H64V88Q64 92 60 92Q56 92 56 88V32H36Z";
    case "barrow":
      return "M28 34H92L80 62H44ZM6 50L10 46L48 62L86 74L84 79L46 68ZM40 66H47L44 84H37ZM72 76a12 12 0 1 1 24 0a12 12 0 1 1-24 0Z";
    case "wrench":
      return "M48 8V24L60 32L72 24V8Q84 16 82 30Q80 40 68 45V88Q68 94 60 94Q52 94 52 88V45Q40 40 38 30Q36 16 48 8Z";
    case "box":
      return "M46 34V26Q46 20 52 20H68Q74 20 74 26V34H98V80H22V34ZM52 26V34H68V26Z";
  }
}

/** The holes of a pegboard. A line without a length is drawn as a round dot. */
export function holes(): string {
  const dots: string[] = [];
  for (let y = 8; y < 100; y += 12) {
    for (let x = 6; x < 120; x += 12) dots.push(`M${x} ${y}h0.01`);
  }
  return dots.join("");
}
