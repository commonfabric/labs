/** What is stored for a plant, and how its leaves are drawn. */

export type Kind = "fern" | "basil" | "snake plant" | "aloe" | "peace lily";

export interface Plant {
  name: string;
  kind: Kind;

  /** Days that the plant can wait between two waterings. */
  everyDays: number;

  /** Absent until somebody has watered the plant. */
  watered?: Temporal.PlainDate;
}

/** The plants that a new page starts with. Nobody has watered them yet. */
export type StartingPlants = [
  { name: "Boston fern"; kind: "fern"; everyDays: 3 },
  { name: "Basil"; kind: "basil"; everyDays: 2 },
  { name: "Snake plant"; kind: "snake plant"; everyDays: 14 },
  { name: "Peace lily"; kind: "peace lily"; everyDays: 7 },
  { name: "Aloe"; kind: "aloe"; everyDays: 18 },
  { name: "Mint"; kind: "basil"; everyDays: 2 },
];

/** Length and width of a leaf, and how far the outer leaves lean out. */
function shapeOf(kind: Kind): { length: number; width: number; lean: number } {
  switch (kind) {
    case "fern":
      return { length: 62, width: 6, lean: 68 };
    case "basil":
      return { length: 46, width: 16, lean: 58 };
    case "snake plant":
      return { length: 84, width: 7, lean: 15 };
    case "aloe":
      return { length: 54, width: 8, lean: 46 };
    case "peace lily":
      return { length: 68, width: 13, lean: 50 };
  }
}

/** A leaf that grows upwards from the point 0, 0. */
export function leafPath(kind: Kind): string {
  const { length, width } = shapeOf(kind);
  const low = -0.3 * length;
  const high = -0.75 * length;
  return `M0 0 C${width} ${low} ${width} ${high} 0 ${-length} C${-width} ${high} ${-width} ${low} 0 0Z`;
}

/** Turns the leaf at `place`, from -1 to 1. The leaves of a dry plant hang. */
export function leafTurn(kind: Kind, place: number, dry: boolean): string {
  const angle = place * shapeOf(kind).lean * (dry ? 1.9 : 1);
  return `translate(60 100) rotate(${angle}) scale(${dry ? 0.85 : 1})`;
}
