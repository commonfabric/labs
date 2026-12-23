/**
 * The patterns a need's schema may give a string (CFC §13.13.19.13). A model
 * writes the pattern, so code checks a string against it in one pass over the
 * string for each step of the pattern, with no backtracking: a pattern is a sequence of single
 * characters, each with a count, and holds no group, alternative, reference
 * or assertion. Each character is tested alone, and the positions a match may
 * have reached are carried forward as a set.
 */

/** A pattern code checks strings against. */
export interface NeedPattern {
  /** The pattern as the schema gave it. */
  source: string;

  /**
   * How many characters with a count the pattern is a sequence of. Checking a
   * string costs this many passes over it.
   */
  steps: number;

  /** Whether `text` holds a match, as JSON Schema's `pattern` means it. */
  test(text: string): boolean;
}

/** A parsed pattern, or why code cannot check strings against the input. */
export type NeedPatternParse =
  | { pattern: NeedPattern; error?: undefined }
  | { pattern?: undefined; error: string };

/** One character of a pattern, and how many times in a row it may stand. */
interface Step {
  admits: (character: string) => boolean;
  min: number;
  max: number;
}

const FORM =
  "a pattern is a sequence of characters, classes ([a-z], \\d, \\w, \\s, \\p{L}) and counts (?, *, +, {2}, {2,5}), with ^ only first and $ only last, and no group, alternative, reference or assertion";

/** Helper for {@link parseNeedPattern}, which tests one character by `source`. */
const admitsBy = (
  source: string,
): ((character: string) => boolean) | undefined => {
  try {
    const one = new RegExp(`^${source}$`, "u");
    return (character) => one.test(character);
  } catch {
    return undefined;
  }
};

/** The pattern `source` states, when it has the form code checks. */
export const parseNeedPattern = (source: string): NeedPatternParse => {
  const refuse = { error: FORM };
  const characters = [...source];
  let at = 0;
  const fromStart = characters[0] === "^";
  if (fromStart) at++;
  let toEnd = false;
  const steps: Step[] = [];
  while (at < characters.length) {
    const character = characters[at];
    let admits: ((character: string) => boolean) | undefined;
    if (character === "$" && at === characters.length - 1) {
      toEnd = true;
      break;
    }
    if ("()|^$*+?{}]".includes(character)) return refuse;
    if (character === "\\") {
      const escaped = characters[at + 1];
      if (escaped === undefined || /^[0-9bBkcxu]$/.test(escaped)) return refuse;
      let end = at + 2;
      if (escaped === "p" || escaped === "P") {
        end = characters.indexOf("}", at) + 1;
        if (characters[at + 2] !== "{" || end === 0) return refuse;
      }
      admits = admitsBy(characters.slice(at, end).join(""));
      at = end;
    } else if (character === "[") {
      let end = at + 1;
      while (end < characters.length && characters[end] !== "]") {
        end += characters[end] === "\\" ? 2 : 1;
      }
      if (end >= characters.length) return refuse;
      admits = admitsBy(characters.slice(at, end + 1).join(""));
      at = end + 1;
    } else if (character === ".") {
      admits = admitsBy(".");
      at++;
    } else {
      admits = (other) => other === character;
      at++;
    }
    if (admits === undefined) return refuse;
    let min = 1;
    let max = 1;
    const count = characters[at];
    if (count === "?" || count === "*" || count === "+") {
      min = count === "+" ? 1 : 0;
      max = count === "?" ? 1 : Infinity;
      at++;
    } else if (count === "{") {
      const end = characters.indexOf("}", at);
      const stated = /^(\d{1,6})(?:(,)(\d{1,6})?)?$/.exec(
        end < 0 ? "" : characters.slice(at + 1, end).join(""),
      );
      if (stated === null) return refuse;
      min = Number(stated[1]);
      max = stated[3] !== undefined
        ? Number(stated[3])
        : stated[2] !== undefined
        ? Infinity
        : min;
      if (max < min) return refuse;
      at = end + 1;
    }
    steps.push({ admits, min, max });
  }
  return {
    pattern: {
      source,
      steps: steps.length,
      test: (text) => {
        const read = [...text];
        const length = read.length;
        // reached[p]: a match of the steps so far may end before character p.
        let reached = Array.from(
          { length: length + 1 },
          (_, position) => !fromStart || position === 0,
        );
        for (const step of steps) {
          // run[p]: how many characters in a row, from p on, the step admits.
          const run = new Array<number>(length + 1).fill(0);
          for (let position = length - 1; position >= 0; position--) {
            run[position] = step.admits(read[position])
              ? run[position + 1] + 1
              : 0;
          }
          // Each reached position opens a span of ends; a difference array
          // marks every span in one pass.
          const opens = new Array<number>(length + 2).fill(0);
          for (let position = 0; position <= length; position++) {
            if (!reached[position] || run[position] < step.min) continue;
            opens[position + step.min]++;
            opens[position + Math.min(run[position], step.max) + 1]--;
          }
          let open = 0;
          reached = reached.map((_, position) => (open += opens[position]) > 0);
        }
        return toEnd ? reached[length] : reached.includes(true);
      },
    },
  };
};
