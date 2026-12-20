/** Search tokens with offsets into the original UTF-16 text. */

import data from "./unicode-data.json" with { type: "json" };

const {
  lettersWithRemovableMarks,
  numbersInSingleCharacterScripts,
  combiningClasses,
} = data;
const decompositions: Readonly<Record<number, string | undefined>> =
  data.decompositions;
const caseFold: Readonly<Record<number, string | undefined>> = data.caseFold;

/** A normalized term and its source range, with an exclusive end. */
export interface SearchToken {
  term: string;
  start: number;
  end: number;
}

/** Check sorted inclusive Unicode ranges stored as pairs of bounds. */
function contains(ranges: readonly number[], point: number): boolean {
  let low = 0;
  let high = ranges.length / 2;
  while (low < high) {
    const middle = Math.floor((low + high) / 2);
    if (point < ranges[2 * middle]) high = middle;
    else if (point > ranges[2 * middle + 1]) low = middle + 1;
    else return true;
  }
  return false;
}

/** Expand the canonical decomposition, including algorithmic Hangul. */
function* decomposed(character: string): Iterable<string> {
  const point = character.codePointAt(0)!;
  const syllable = point - 0xac00;
  if (syllable >= 0 && syllable < 11172) {
    yield String.fromCodePoint(0x1100 + Math.floor(syllable / 588));
    yield String.fromCodePoint(0x1161 + Math.floor((syllable % 588) / 28));
    const trailing = syllable % 28;
    if (trailing !== 0) yield String.fromCodePoint(0x11a7 + trailing);
    return;
  }
  const mapping = decompositions[point];
  if (mapping === undefined) {
    yield character;
    return;
  }
  for (const part of mapping) yield* decomposed(part);
}

/** A decomposed character and the range of its source character. */
interface Character {
  readonly value: string;
  readonly start: number;
  readonly end: number;
}

function combiningClass(point: number): number {
  let low = 0;
  let high = combiningClasses.length;
  while (low < high) {
    const middle = Math.floor((low + high) / 2);
    const [start, end, order] = combiningClasses[middle];
    if (point < start) high = middle;
    else if (point > end) low = middle + 1;
    else return order;
  }
  return 0;
}

/** Applies canonical ordering while retaining each character's original offset. */
function* normalizedCharacters(text: string): Iterable<Character> {
  const marks: (Character & { readonly order: number })[] = [];
  let offset = 0;
  for (const character of text) {
    const start = offset;
    offset += character.length;
    for (const value of decomposed(character)) {
      const order = combiningClass(value.codePointAt(0)!);
      if (order !== 0) {
        marks.push({ value, start, end: offset, order });
      } else {
        if (marks.length > 0) {
          yield* marks.sort((a, b) => a.order - b.order);
          marks.length = 0;
        }
        yield { value, start, end: offset };
      }
    }
  }
  yield* marks.sort((a, b) => a.order - b.order);
}

/** Tokenizes NFD and full case-folded text, with spans in the original string. */
export function tokenize(text: string): SearchToken[] {
  const tokens: SearchToken[] = [];
  let current: SearchToken | undefined;
  let previousIsSingle = false;
  let stripMarks = false;

  for (const { value, start, end } of normalizedCharacters(text)) {
    const point = value.codePointAt(0)!;
    for (const folded of caseFold[point] ?? value) {
      const foldedPoint = folded.codePointAt(0)!;
      if (contains(data.marks, foldedPoint)) {
        if (current) {
          if (!stripMarks) current.term += folded;
          current.end = Math.max(current.end, end);
        }
      } else if (contains(data.lettersAndNumbers, foldedPoint)) {
        const single = contains(data.singleCharacterScripts, foldedPoint) &&
          !contains(numbersInSingleCharacterScripts, foldedPoint);
        if (single || previousIsSingle || current === undefined) {
          current = { term: folded, start, end };
          tokens.push(current);
        } else {
          current.term += folded;
          current.end = Math.max(current.end, end);
        }
        previousIsSingle = single;
        stripMarks = contains(lettersWithRemovableMarks, foldedPoint);
      } else {
        current = undefined;
      }
    }
  }
  return tokens;
}
