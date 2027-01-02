/** Compares a guess with the word of the day. */

/** What a letter of a guess says about the word. */
export type Mark = "in place" | "elsewhere" | "absent";

/**
 * One mark for each letter of the guess. A letter of the word gives only one
 * mark. So if a guess has two E and the word has one, one of them is absent.
 */
export function marksOf(guess: string, word: string): Mark[] {
  // The letters of the word that the guess does not have in place.
  const left = word.split("").filter((letter, i) => guess[i] !== letter);
  const marks: Mark[] = [];
  for (const [i, letter] of guess.split("").entries()) {
    const at = left.indexOf(letter);
    if (word[i] === letter) {
      marks.push("in place");
    } else if (at < 0) {
      marks.push("absent");
    } else {
      left.splice(at, 1);
      marks.push("elsewhere");
    }
  }
  return marks;
}

/** What a screen reader says about a guess. */
export function spoken(guess: string, word: string): string {
  const marks = marksOf(guess, word);
  return guess.split("").map((letter, i) => `${letter} ${marks[i] ?? ""}`)
    .join(", ");
}

/** How often the letter stands in the text. */
function count(text: string, letter: string): number {
  return text.split(letter).length - 1;
}

/** The places that are known from all guesses, such as "K·Y··". */
export function placesOf(guesses: readonly string[], word: string): string {
  return word.split("")
    .map((letter, i) => guesses.some((one) => one[i] === letter) ? letter : "·")
    .join("");
}

/** The letters of these guesses, each one once, from A to Z. */
function lettersOf(guesses: readonly string[]): string[] {
  return [...new Set(guesses.join("").split(""))].toSorted();
}

/** Letters that the word has in a place that is not known yet. */
export function strayOf(guesses: readonly string[], word: string): string {
  const places = placesOf(guesses, word);
  return lettersOf(guesses).filter((letter) => {
    // Two A in one guess can show that the word has two of them.
    const known = guesses.reduce(
      (most, one) =>
        Math.max(most, Math.min(count(one, letter), count(word, letter))),
      0,
    );
    return known > count(places, letter);
  }).join(" ");
}

export function absentOf(guesses: readonly string[], word: string): string {
  return lettersOf(guesses).filter((letter) => !word.includes(letter)).join(
    " ",
  );
}
