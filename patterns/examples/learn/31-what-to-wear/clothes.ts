/** What hangs in the wardrobe, and how to choose from it for the weather. */

import type { Default } from "@commonfabric/pattern-language";

export type Kind =
  | "T-shirt"
  | "shirt"
  | "coat"
  | "trousers"
  | "shorts"
  | "shoes"
  | "boots"
  | "sandals"
  | "hat"
  | "sun hat"
  | "scarf"
  | "umbrella";

/** How the air feels, for people who say so themselves. */
export type Feel = "freezing" | "cold" | "mild" | "warm" | "hot";

export interface Garment {
  name: string;
  kind: Kind;
  color: string;

  /** The lowest temperature it is good for, in °C. Left out, it has no limit. */
  from?: number;

  /** The highest temperature it is good for, in °C. Left out, it has no limit. */
  to?: number;

  /** Worn only when it rains. */
  forRain?: boolean;
  washing?: boolean;

  /** Given away. It stays in the list and can be taken back. */
  gone?: boolean;
}

/** The clothes that a new page starts with. */
export type StartingClothes = Default<Garment[], [
  { name: "Thermal shirt"; kind: "shirt"; color: "#7d8ca3"; to: 4 },
  { name: "Flannel shirt"; kind: "shirt"; color: "#b5473c"; from: 5; to: 17 },
  { name: "Wool sweater"; kind: "shirt"; color: "#c98f3d"; to: 15 },
  { name: "White T-shirt"; kind: "T-shirt"; color: "#f3efe6"; from: 16 },
  { name: "Green T-shirt"; kind: "T-shirt"; color: "#5e9c76"; from: 16 },
  { name: "Down coat"; kind: "coat"; color: "#2f4a6d"; to: 5 },
  { name: "Denim jacket"; kind: "coat"; color: "#5f86b3"; from: 6; to: 18 },
  { name: "Raincoat"; kind: "coat"; color: "#e9bd3a"; from: 4; forRain: true },
  { name: "Lined trousers"; kind: "trousers"; color: "#4d4a57"; to: 4 },
  { name: "Jeans"; kind: "trousers"; color: "#3f5f8f"; from: 2; to: 20 },
  { name: "Linen shorts"; kind: "shorts"; color: "#c9b48a"; from: 21 },
  { name: "Winter boots"; kind: "boots"; color: "#7a5236"; to: 4 },
  { name: "Sneakers"; kind: "shoes"; color: "#dcdfe4"; from: 3; to: 24 },
  { name: "Rubber boots"; kind: "boots"; color: "#3d7f5f"; forRain: true },
  { name: "Sandals"; kind: "sandals"; color: "#9a6a43"; from: 23 },
  { name: "Wool hat"; kind: "hat"; color: "#a8434f"; to: 3 },
  { name: "Scarf"; kind: "scarf"; color: "#8a5aa0"; to: 10 },
  { name: "Umbrella"; kind: "umbrella"; color: "#c2504e"; forRain: true },
  { name: "Straw hat"; kind: "sun hat"; color: "#dfc27a"; from: 24 },
]>;

/** The temperatures that a feeling stands for, from the lowest to the highest. */
export function rangeOf(feel: Feel): { from?: number; to?: number } {
  switch (feel) {
    case "freezing":
      return { to: 3 };
    case "cold":
      return { from: 4, to: 11 };
    case "mild":
      return { from: 12, to: 18 };
    case "warm":
      return { from: 19, to: 25 };
    case "hot":
      return { from: 26 };
  }
}

/** A typical temperature for a feeling, in °C. */
export function degreesOf(feel: Feel): number {
  switch (feel) {
    case "freezing":
      return -5;
    case "cold":
      return 7;
    case "mild":
      return 15;
    case "warm":
      return 22;
    case "hot":
      return 30;
  }
}

/** The place on the body, from 1 at the top. An outfit has one garment for each. */
export function placeOf(kind: Kind): number {
  switch (kind) {
    case "hat":
    case "sun hat":
    case "scarf":
    case "umbrella":
      return 1;
    case "T-shirt":
    case "shirt":
      return 2;
    case "coat":
      return 3;
    case "trousers":
    case "shorts":
      return 4;
    case "shoes":
    case "boots":
    case "sandals":
      return 5;
  }
}

function fits(garment: Garment, degrees: number): boolean {
  return (garment.from === undefined || garment.from <= degrees) &&
    (garment.to === undefined || degrees <= garment.to);
}

/** Chooses one clean garment for each place, and rain clothes first if it rains. */
export function outfit(
  clothes: Garment[],
  degrees: number,
  rain: boolean,
): Garment[] {
  const fitting = clothes.filter((garment) =>
    !garment.washing && !garment.gone && fits(garment, degrees) &&
    (rain || !garment.forRain)
  );
  const chosen: Garment[] = [];
  for (const place of [1, 2, 3, 4, 5]) {
    const choices = fitting.filter((garment) =>
      placeOf(garment.kind) === place
    );
    const garment = choices.find((choice) => choice.forRain === true) ??
      choices.at(0);
    if (garment !== undefined) chosen.push(garment);
  }
  return chosen;
}

/** The outline of a garment in a square of 64 by 64. */
export function outline(kind: Kind): string {
  switch (kind) {
    case "T-shirt":
      return "M22 6L8 14l5 12 6-3v33h26V23l6 3 5-12-14-8q-10 8-20 0z";
    case "shirt":
      return "M23 6l-11 6-6 30 8 2 6-18v30h24V26l6 18 8-2-6-30-11-6q-9 7-18 0z";
    case "coat":
      return "M24 4L12 10 5 42l8 2 5-16v32h13V14zM40 4l12 6 7 32-8 2-5-16v32H33V14z";
    case "trousers":
      return "M18 4h28l4 56H37l-5-36-5 36H14z";
    case "shorts":
      return "M17 8h30l6 32H35l-3-14-3 14H11z";
    case "shoes":
      return "M6 8q12 7 19-2l15 12q18 2 18 12H6z";
    case "boots":
      return "M18 6h20v30q18 3 18 20H18z";
    case "sandals":
      return "M5 24h54v6H5zM14 24q17-34 33 0h-7q-9-18-19 0z";
    case "hat":
      return "M12 40q0-28 20-28t20 28zM8 42h48v10H8zM32 3a5 5 0 1 0 .1 0z";
    case "sun hat":
      return "M2 32q30-9 60 0-30 15-60 0zM17 28q0-24 15-24t15 24q-15-4-30 0z";
    case "scarf":
      return "M18 4h13v46H18zM34 4h12v34H34zM20 52v6M24 52v6M28 52v6M37 40v6M42 40v6";
    case "umbrella":
      return "M32 4q26 2 28 27H4Q6 6 32 4zM30 31h4v21q0 8-8 8t-7-8h4q0 4 3 4t4-4z";
  }
}
