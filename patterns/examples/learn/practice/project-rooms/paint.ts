/** What a job and a paint are, how prices read, and the styles. */

export type Paint = "sage" | "lagoon" | "clay" | "ochre" | "plum" | "chalk";

export function colorOf(paint: Paint): string {
  switch (paint) {
    case "sage":
      return "#8fa98a";
    case "lagoon":
      return "#3f8f9b";
    case "clay":
      return "#c0694a";
    case "ochre":
      return "#d9a441";
    case "plum":
      return "#7d4a6b";
    case "chalk":
      return "#a9b4bf";
  }
}

/** Such as "€12,400". All prices are whole euros. */
export function euros(amount: number): string {
  let text = `${amount}`;
  for (let at = text.length - 3; at > 0; at -= 3) {
    text = `${text.slice(0, at)},${text.slice(at)}`;
  }
  return `€${text}`;
}

/** Reads "300", "1,200" or "€300". Other texts give `undefined`. */
export function readEuros(text: string): number | undefined {
  const found = text.trim().match(/^€?\s*(\d{1,3}(?:,\d{3})+|\d+)$/);
  if (found === null) return undefined;
  const amount = Number(found[1].replaceAll(",", ""));
  return amount <= 1000000 ? amount : undefined;
}

/** Takes the price off the end of a line such as "Sand the floor, 1,200". */
export function readJob(line: string): { what: string; price: number } {
  const text = line.trim();
  const found = text.match(/^(.+?),\s*(€?\s*[\d,]+)$/);
  if (found === null) return { what: text, price: 0 };
  const price = readEuros(found[2]);
  return price === undefined
    ? { what: text, price: 0 }
    : { what: found[1].trim(), price };
}

export interface Job {
  what: string;
  price: number;

  /** A job that is done is also paid. */
  done: boolean;

  /** Left out for now. It stays in the list and does not count. */
  out?: boolean;
}

/** What some jobs cost and how far they are. */
export type Sums = {
  cost: number;
  paid: number;
  jobs: number;
  done: number;
};

export function sumsOf(jobs: readonly Job[]): Sums {
  let cost = 0;
  let paid = 0;
  let count = 0;
  let done = 0;
  for (const job of jobs) {
    if (job.out) continue;
    count++;
    cost += job.price;
    if (!job.done) continue;
    paid += job.price;
    done++;
  }
  return { cost, paid, jobs: count, done };
}

/** The part that is done, from 0 to 100. */
export function percent(part: number, all: number): number {
  return all === 0 ? 0 : Math.min(100, Math.round(100 * part / all));
}

/** The paint on a strip, which stands as high as the part that is done. */
export function paintStyle(paint: Paint, done: number): string {
  return `position:absolute;left:0;right:0;bottom:0;height:${done}%;background-color:${
    colorOf(paint)
  }`;
}

/** A heading that can be changed in place. */
export const headingStyle =
  "box-sizing:border-box;width:100%;padding:0;border:none;background-color:transparent;color:inherit;font-family:inherit;font-size:inherit;font-weight:inherit";
export const quiet = "margin:0;color:var(--cf-theme-color-text-muted)";
export const wrap = "flex:1;min-width:0;overflow-wrap:anywhere";
export const line =
  "display:flex;align-items:center;gap:0.75rem;min-height:3rem;border-bottom:1px solid var(--cf-theme-color-border)";
export const section =
  "display:grid;grid-template-columns:minmax(0, 1fr);gap:0.75rem";
export const fieldStyle =
  "box-sizing:border-box;min-width:0;padding:0.375rem 0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:0.25rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-family:inherit;font-size:1rem";
