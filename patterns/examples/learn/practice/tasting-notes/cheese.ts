/** The cheeses that a new page starts with, and how their tastes compare. */

/** Five tastes, each a whole number from 0 to 5. */
export type Shape = {
  salty: number;
  creamy: number;
  sharp: number;
  nutty: number;
  funky: number;
};

export type Taste = "Salty" | "Creamy" | "Sharp" | "Nutty" | "Funky";

export interface Cheese {
  name: string;
  salty: number;
  creamy: number;
  sharp: number;
  nutty: number;
  funky: number;

  /** A word or two about it. */
  words: string;
  shop: string;
  again: boolean;

  /** Whether it came with the page. */
  example?: boolean;
}

export type StartingCheeses = [
  {
    name: "Mozzarella";
    salty: 1;
    creamy: 4;
    sharp: 0;
    nutty: 0;
    funky: 0;
    words: "mild, like fresh milk";
    shop: "Supermarket";
    again: true;
    example: true;
  },
  {
    name: "Roquefort";
    salty: 5;
    creamy: 4;
    sharp: 5;
    nutty: 1;
    funky: 5;
    words: "a little is enough";
    shop: "Market hall";
    again: false;
    example: true;
  },
  {
    name: "Feta";
    salty: 5;
    creamy: 2;
    sharp: 3;
    nutty: 0;
    funky: 1;
    words: "lemon, good with melon";
    shop: "Supermarket";
    again: true;
    example: true;
  },
  {
    name: "Taleggio";
    salty: 3;
    creamy: 5;
    sharp: 2;
    nutty: 2;
    funky: 4;
    words: "smells stronger than it tastes";
    shop: "Market hall";
    again: true;
    example: true;
  },
  {
    name: "Brie";
    salty: 2;
    creamy: 5;
    sharp: 1;
    nutty: 2;
    funky: 3;
    words: "butter and mushrooms";
    shop: "Corner store";
    again: true;
    example: true;
  },
  {
    name: "Aged Gouda";
    salty: 3;
    creamy: 2;
    sharp: 3;
    nutty: 5;
    funky: 1;
    words: "caramel, crunchy crystals";
    shop: "Market hall";
    again: true;
    example: true;
  },
  {
    name: "Manchego";
    salty: 3;
    creamy: 2;
    sharp: 3;
    nutty: 4;
    funky: 1;
    words: "dry, a bit too plain";
    shop: "Supermarket";
    again: false;
    example: true;
  },
  {
    name: "Comté";
    salty: 2;
    creamy: 3;
    sharp: 2;
    nutty: 5;
    funky: 1;
    words: "hazelnut, long finish";
    shop: "Market hall";
    again: true;
    example: true;
  },
];

/** The tastes of a cheese, without its name and the rest. */
export function shapeOf(cheese: Cheese): Shape {
  const { salty, creamy, sharp, nutty, funky } = cheese;
  return { salty, creamy, sharp, nutty, funky };
}

/** The level of one taste. */
export function levelOf(shape: Shape, taste: Taste): number {
  switch (taste) {
    case "Salty":
      return shape.salty;
    case "Creamy":
      return shape.creamy;
    case "Sharp":
      return shape.sharp;
    case "Nutty":
      return shape.nutty;
    case "Funky":
      return shape.funky;
  }
}

/** The same shape with another level of one taste. */
export function withLevel(shape: Shape, taste: Taste, level: number): Shape {
  const { salty, creamy, sharp, nutty, funky } = shape;
  switch (taste) {
    case "Salty":
      return { salty: level, creamy, sharp, nutty, funky };
    case "Creamy":
      return { salty, creamy: level, sharp, nutty, funky };
    case "Sharp":
      return { salty, creamy, sharp: level, nutty, funky };
    case "Nutty":
      return { salty, creamy, sharp, nutty: level, funky };
    case "Funky":
      return { salty, creamy, sharp, nutty, funky: level };
  }
}

/** A ring of the chart, where every taste has the same level. */
export function even(level: number): Shape {
  return {
    salty: level,
    creamy: level,
    sharp: level,
    nutty: level,
    funky: level,
  };
}

/**
 * The corners of a shape, for the `points` of a polygon in a drawing of 260 by
 * 240. The middle is at 130, 130. A level of 0 is a little outside of it, so
 * that a cheese without any taste still has a shape.
 */
export function corners(shape: Shape): string {
  // How far right and how far down each of the five directions goes. The
  // language has no sine, so the numbers are written out.
  const right = [0, 0.951, 0.588, -0.588, -0.951];
  const down = [-1, -0.309, 0.809, 0.809, -0.309];
  const levels = [
    shape.salty,
    shape.creamy,
    shape.sharp,
    shape.nutty,
    shape.funky,
  ];
  const points: string[] = [];
  for (let i = 0; i < 5; i++) {
    const far = 14 + 21 * (levels[i] ?? 0);
    const x = Math.round(130 + far * (right[i] ?? 0));
    const y = Math.round(130 + far * (down[i] ?? 0));
    points.push(`${x},${y}`);
  }
  return points.join(" ");
}

/**
 * How far apart two shapes are: the straight distance, with five directions in
 * the place of two. It is 0 for equal shapes and about 11 at most.
 */
export function distance(a: Shape, b: Shape): number {
  return Math.hypot(
    a.salty - b.salty,
    a.creamy - b.creamy,
    a.sharp - b.sharp,
    a.nutty - b.nutty,
    a.funky - b.funky,
  );
}

export function nearness(distance: number): string {
  if (distance === 0) return "The same shape";
  if (distance < 2) return "Very near";
  if (distance < 4) return "Near";
  if (distance < 6) return "Not so near";
  return "Far away";
}

/**
 * The two largest differences of `b` from `a`, such as "much more nutty, less
 * salty". Empty for equal shapes.
 */
export function differences(a: Shape, b: Shape): string {
  const tastes: Taste[] = ["Salty", "Creamy", "Sharp", "Nutty", "Funky"];
  const parts: string[] = [];
  // From the largest possible difference down to the smallest.
  for (let size = 5; size > 0; size--) {
    for (const taste of tastes) {
      const more = levelOf(b, taste) - levelOf(a, taste);
      if (Math.abs(more) !== size) continue;
      const much = size >= 3 ? "much " : "";
      const word = more > 0 ? "more" : "less";
      parts.push(`${much}${word} ${taste.toLowerCase()}`);
    }
  }
  return parts.slice(0, 2).join(", ");
}

/** The shape in words, for people who do not see the drawing. */
export function inWords(name: string, shape: Shape): string {
  return `${name}: salty ${shape.salty}, creamy ${shape.creamy}, sharp ${shape.sharp}, nutty ${shape.nutty}, funky ${shape.funky}`;
}

/** Whether the name, the words or the shop contain what somebody looks for. */
export function matches(cheese: Cheese, find: string): boolean {
  const text = `${cheese.name} ${cheese.words} ${cheese.shop}`;
  return text.toLowerCase().includes(find.trim().toLowerCase());
}
