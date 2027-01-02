/** What is stored, and how numbers are read and written. */

export type Kind = "Electricity" | "Gas" | "Water";

/** One of the three meters, with what its bill says. */
export interface Meter {
  kind: Kind;
  unit: string;

  /** How many black digits it has, and how many red ones after them. */
  whole: number;
  parts: number;

  /** For one unit, and for one month. Both are in hundredths of a cent. */
  price: number;
  fee: number;

  /** The day on which a bill ended, and how many months a bill covers. */
  billed: string;
  months: number;
}

export type StartingMeters = [
  {
    kind: "Electricity";
    unit: "kWh";
    whole: 5;
    parts: 1;
    price: 3400;
    fee: 120000;
    billed: "2026-04-01";
    months: 12;
  },
  {
    kind: "Gas";
    unit: "m³";
    whole: 5;
    parts: 3;
    price: 11500;
    fee: 130000;
    billed: "2026-07-01";
    months: 12;
  },
  {
    kind: "Water";
    unit: "m³";
    whole: 5;
    parts: 3;
    price: 46000;
    fee: 60000;
    billed: "2026-10-01";
    months: 12;
  },
];

/** What a meter showed on a day. There is at most one for a meter and a day. */
export interface Reading {
  kind: Kind;

  /** Counted from January 1, 1970, as `utcDay` counts. */
  day: number;

  /** In thousandths. They are whole numbers, so nothing is lost in a sum. */
  value: number;

  /** This is the first reading of a new meter, which began at zero. */
  isNew?: boolean;

  /** What the old meter showed at its end, if somebody wrote it down. */
  oldEnd?: number;
}

/** A reading without its meter. The example has these too. */
export type Point = {
  day: number;
  value: number;
  isNew?: boolean;
  oldEnd?: number;
};

/** What the form holds. */
export type Entry = {
  day: number;
  text: string;
  isNew: boolean;
  oldText: string;
};

/** The digits of a meter. */
type Digits = { whole: number; parts: number };

/** Such as "4821.3", which `readNumber` can read again. */
export function plain(value: number, parts: number): string {
  const text = `${value % 1000}`.padStart(3, "0").slice(0, parts);
  return `${Math.floor(value / 1000)}${parts === 0 ? "" : `.${text}`}`;
}

/** Puts a comma before every three digits of a whole number. */
export function grouped(whole: number): string {
  let text = `${whole}`;
  for (let at = text.length - 3; at > 0; at -= 3) {
    text = `${text.slice(0, at)},${text.slice(at)}`;
  }
  return text;
}

/** Such as "4,821.3". */
export function amount(value: number, parts: number): string {
  const text = plain(value, parts);
  const whole = Math.floor(value / 1000);
  return `${grouped(whole)}${text.slice(`${whole}`.length)}`;
}

/**
 * The digits on the drums, such as "048213", and the digits that do not fit. A
 * number goes to the right, as on the meter, so a missing or an extra digit moves
 * all the others to the wrong drums.
 */
export function drumsOf(
  text: string,
  { whole, parts }: Digits,
): { digits: string; surplus: string } {
  const [black = "", red = ""] = text.replace(/[^\d.,]/g, "").split(/[.,]/);
  const filled = black.padStart(whole, "0");
  return {
    digits: filled.slice(-whole) + red.slice(0, parts).padEnd(parts, "0"),
    surplus: filled.slice(0, -whole).replace(/^0+/, ""),
  };
}

/** What the form shows: what this tab typed, or else what is saved. */
export function entryOf(
  day: number,
  saved: Point | undefined,
  parts: number,
  typed?: string,
  isNew?: boolean,
  oldTyped?: string,
): Entry {
  const end = saved?.oldEnd;
  return {
    day,
    text: typed ?? (saved === undefined ? "" : plain(saved.value, parts)),
    isNew: isNew ?? saved?.isNew ?? false,
    oldText: oldTyped ?? (end === undefined ? "" : plain(end, parts)),
  };
}

type Typed =
  | { kind: "nothing" }
  | { kind: "number"; value: number }
  | { kind: "problem"; text: string };

/** Reads "04821.3" and "4821,3". A single mark is always the decimal point. */
export function readNumber(text: string, { whole, parts }: Digits): Typed {
  const typed = text.replaceAll(" ", "");
  if (typed === "") return { kind: "nothing" };
  const match = typed.match(/^0*(\d+)(?:[.,](\d*))?$/);
  if (match === null) {
    return { kind: "problem", text: "Type only digits and one point." };
  }
  const red = match[2] ?? "";
  if (match[1].length > whole) {
    // Somebody typed all drums in one go.
    const hint = match[1].length <= whole + parts && red === ""
      ? " Put a point before the red ones."
      : " Is there one too many?";
    return {
      kind: "problem",
      text: `This meter has ${whole} black digits.${hint}`,
    };
  }
  if (red.length > parts) {
    return {
      kind: "problem",
      text: parts === 0
        ? "This meter has no red digits. Leave out the point."
        : `This meter has ${parts} red ${parts === 1 ? "digit" : "digits"}.`,
    };
  }
  const value = Number(match[1]) * 1000 + Number(red.padEnd(3, "0"));
  return { kind: "number", value };
}
