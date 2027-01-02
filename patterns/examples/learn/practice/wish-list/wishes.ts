/** Wishes and promises, and how the page says them in words. */

import type { Principal } from "@commonfabric/pattern-language";

import { nameOf, type Person } from "../../people.ts";

/** A wish. Everybody can read all of this, so no promise goes in here. */
export interface Wish {
  title: string;
  note: string;
  sticker: string;

  /** From 1 to 3. */
  hearts: number;

  /** Who wrote it down. That can be a friend who was told about the wish. */
  by: Principal;

  /** A wish is never removed. Whoever has promised it has to find out. */
  crossed: boolean;
}

export type How = "alone" | "shared" | "no";

/** What a guest has said about a wish. The last row of each guest counts. */
export interface Promised {
  wish: Wish;
  by: Principal;
  how: How;
}

/** So many wishes fit on a page, with those that are crossed out. */
export const FULL = 120;
export const TITLE_LENGTH = 80;
export const NOTE_LENGTH = 300;

export function stickerName(sticker: string): string {
  switch (sticker) {
    case "🧸":
      return "Toy";
    case "📚":
      return "Book";
    case "🎨":
      return "To make things";
    case "⚽":
      return "Sports";
    case "🚲":
      return "To ride";
    case "🎮":
      return "Game";
    case "👕":
      return "To wear";
    case "🎟️":
      return "To do together";
    default:
      return "Surprise";
  }
}

export function heartWords(hearts: number): string {
  if (hearts >= 3) return "More than anything";
  return hearts === 2 ? "I would love it" : "It would be nice";
}

/** "Ada", "Ada and Ben" or "Ada, Ben and Cleo". */
export function listed(names: readonly string[]): string {
  if (names.length < 2) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names.slice(-1).join("")}`;
}

/** The names of these people, in the order in which they joined the page. */
export function namesOf(
  people: readonly Person[],
  who: readonly Principal[],
): string {
  return listed(
    people.filter((p) => who.includes(p.principal)).map((p) => nameOf(p)),
  );
}

/** Who has promised a wish, in the words of the page. */
export type Gift = {
  /** What the viewer has said. */
  mine: How;

  /** The names of the others who give it. */
  others: string;

  /** Whether one of the others gives it alone. */
  taken: boolean;
  words: string;
};

export function giftOf(
  promises: readonly Promised[],
  people: readonly Person[],
  wish: Wish,
  viewer: Principal,
): Gift {
  const last = new Map<Principal, How>();
  for (const row of promises) {
    if (row.wish === wish) last.set(row.by, row.how);
  }
  const mine = last.get(viewer) ?? "no";
  const who = people.map((p) => p.principal).filter((p) =>
    p !== viewer && (last.get(p) ?? "no") !== "no"
  );
  const taken = who.some((p) => last.get(p) === "alone");
  const others = namesOf(people, who);
  return { mine, others, taken, words: words(mine, others, who.length, taken) };
}

function words(
  mine: How,
  others: string,
  count: number,
  taken: boolean,
): string {
  if (count === 0) {
    if (mine === "no") return "Nobody gives this yet.";
    return mine === "alone"
      ? "You give this."
      : "You give this and want to share it. Nobody has joined you yet.";
  }
  if (mine === "no") {
    if (count > 1) return `${others} give this together.`;
    return taken
      ? `${others} gives this.`
      : `${others} gives this and wants to share it.`;
  }
  // Two people can press at the same moment, and both presses count.
  return taken || mine === "alone"
    ? `You and ${others} both give this. Talk about it, and share it or leave it to one of you.`
    : `You share this with ${others}.`;
}
