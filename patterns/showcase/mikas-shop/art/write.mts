/**
 * Writes `samples.ts` and `icons.ts`. After a change to a picture, run
 * `deno run --allow-write=. art/write.mts` in this pattern's directory.
 */

import { dropCovered, width, writeLayers } from "../crayon.mts";
import { icons } from "./icons.mts";
import { type Pen, pen } from "./pen.mts";
import { things } from "./samples.mts";

/** What the family has written down about each thing, and what it costs. */
const FACTS: Record<keyof typeof things, readonly [string, number]> = {
  puddle: ["A puddle with a dog in it. The dog has just left.", 2],
  wind: ["A box of wind.", 3],
  shadow: ["A dog's shadow. The dog is not included.", 2],
  hole: ["A hole. Somebody lives in it.", 1],
  rainbow: ["Half a rainbow. He is keeping the other half.", 4],
  moon: ["The moon from behind.", 5],
  monster: ["A monster that is afraid of the lamp.", 3],
  fish: ["A fish with an umbrella, in case it gets wet.", 3],
  sock: ["The other sock. It has a question.", 1],
};

function layersOf(draw: (p: Pen) => void, seed: number): string[] {
  const p = pen(seed);
  draw(p);
  return writeLayers(dropCovered(p.dots));
}

const rows = Object.entries(things).map(([name, draw], i) => {
  const picture = layersOf(draw, 41 + i * 7).join("|");
  const [called, price] = FACTS[name as keyof typeof things];
  return [
    "  {",
    `    picture: ${JSON.stringify(picture)};`,
    `    price: ${price};`,
    `    place: ${i + 1};`,
    `    called: ${JSON.stringify(called)};`,
    '    calledBy: "";',
    "    day: 0;",
    "  },",
  ].join("\n");
});

const pictures = Object.entries(icons).map(([name, draw], i) => {
  const layers = layersOf(draw, 11 + i * 5);
  if (layers.length !== 1) throw new Error(`${name} needs one layer.`);
  return `export const ${name.toUpperCase()} = ${JSON.stringify(layers[0])};`;
});

/**
 * Writes round coins in rows from the bottom up. Each takes the same number of
 * characters, so a view shows the first few with one `slice()`.
 */
function coins(
  columns: number,
  count: number,
  spread: number,
  left: number,
): string {
  const pad = (value: number) => `${Math.round(value)}`.padStart(3, "0");
  const step = width(spread) + 2;
  return Array.from({ length: count }, (_, i) => {
    const row = Math.floor(i / columns);
    // Coins do not lie in straight lines.
    const shake = Math.sin(i * 2.4) * 1.4;
    const x = left + step / 2 + (i % columns) * step + (row % 2) * 4 + shake;
    return `${pad(x)}em ${pad(196 - step / 2 - row * step)}em 0 ${spread}em,`;
  }).join("");
}

const JAR_ROOM = 56;
const JAR = coins(7, JAR_ROOM, 9, 7);
const PURSE = coins(6, 6, 13, 0);

const HEADER =
  "/** Written by `art/write.mts`. Change the pictures there. */\n\n// deno-fmt-ignore-file\n";

Deno.writeTextFileSync(
  "samples.ts",
  `${HEADER}
export type Samples = [
${rows.join("\n")}
];
`,
);

Deno.writeTextFileSync(
  "icons.ts",
  `${HEADER}
${pictures.join("\n")}

/** The coins in the jar, how many fit, and the characters that one takes. */
export const JAR = ${JSON.stringify(JAR)};
export const JAR_ROOM = ${JAR_ROOM};
export const JAR_COIN = ${JAR.length / JAR_ROOM};

/** The coins on a price tag. */
export const PURSE = ${JSON.stringify(PURSE)};
export const PURSE_COIN = ${PURSE.length / 6};
`,
);
