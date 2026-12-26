/**
 * The agreement between nine people who are not allowed to see each other's
 * work. A machine knows this file and nothing else about a panel.
 */

import type {
  InstanceRef,
  Principal,
  RepresentsCurrentUser,
  Verb,
} from "@commonfabric/pattern-language";

/** Which of the three openings the marble uses, on the way in and out. */
export type Height = "high" | "middle" | "low";

/** How the marble is moving when it reaches the next panel. */
export type Pace = "slow" | "steady" | "fast";

/** The color of the glass. Closed lists, because these end up in styles. */
export type Coat =
  | "clear"
  | "orange"
  | "teal"
  | "yellow"
  | "pink"
  | "green"
  | "purple";

/** A hairdo that `marble.ts` can draw, or an empty string. */
export type Hair =
  | ""
  | "quiff"
  | "beehive"
  | "mohawk"
  | "perm"
  | "bob"
  | "wet";

/** The marble carries everything one panel may tell the next. */
export type Marble = {
  /** 1 for the first marble that ever went through the machine. */
  run: number;

  /** How many panels it has been handed to in this run. */
  stop: number;

  height: Height;
  pace: Pace;

  coat: Coat;
  hair: Hair;

  /** Something it picked up, such as "a bun", or an empty string. */
  pocket: string;
};

/**
 * What a panel exports. It draws its own view, 320 by 220 pixels, and keeps
 * whatever it wants to remember about earlier marbles to itself.
 */
export interface Panel {
  title: string;
  builder: string;

  /** What the builder wrote on the cover for the other eight to read. */
  note: string;

  /** One line about what just happened. */
  says: string;

  /** The noise that went with it, such as "ding", for the caption. */
  sound: string;

  /** The latest marble, as it is now. `run` is 0 before the first one. */
  marble: Marble;

  /** The marble has left through the right side and can be handed on. */
  done: boolean;

  /** Every turn of the crank this panel has ever felt. */
  turns: number;

  /**
   * Who turned the crank the last time this panel felt it. The machine cannot
   * keep this itself, because a handler that sends a message may not change
   * anything here that others can see. The panel that receives the turn does it,
   * and the machine checks that the panel did not make it up.
   */
  hand?: { principal: Principal };

  /** A marble arrives on the left. This is the panel's first step. */
  take: Verb<{ marble: Marble }>;

  /** One turn of the crank, sent only while the panel is not `done`. */
  turn: Verb<void>;
}

/** Any program that keeps the agreement, whoever wrote it. */
export type AnyPanel = InstanceRef<Panel>;

/**
 * A row for the person who sent the latest event. The type makes the runtime
 * keep the proof that they did, which it does for a row and not for a field.
 */
export interface Hand {
  principal: RepresentsCurrentUser<Principal>;
}

/** The form in which a panel exports its row, which another pattern can read. */
export function handOf(
  row: Hand | undefined,
): { principal: Principal } | undefined {
  return row === undefined ? undefined : { principal: row.principal };
}

/** What a panel exports before it has seen a marble. */
export function noMarble(): Marble {
  return {
    run: 0,
    stop: 0,
    height: "middle",
    pace: "steady",
    coat: "clear",
    hair: "",
    pocket: "",
  };
}

/** The top of a marble that rolls through an opening at this height. */
export function ledge(height: Height): number {
  return height === "high" ? 48 : height === "middle" ? 108 : 168;
}
