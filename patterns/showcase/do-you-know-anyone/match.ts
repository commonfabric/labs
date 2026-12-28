/** Compares the words of a question with a few lines about a person. */

/** Words that say nothing about who could help. */
const COMMON =
  " able about after again also always another anybody anyone around away back because been before being best better between both bring could days does doing done down each else even ever every find first friday from gets give goes going good great have having help here hour hours into just keep kind knew know knows last like little long look looking made make many maybe mine monday month more most much must myself name near need needs never next nice only other over people person phone please pretty really same saturday small some somebody someone something soon still such sunday sure take than thank thanks that their them then there these they thing things this those three through thursday time today together tomorrow tonight tuesday under until used very want wednesday week weeks well were what when where which while will with within without work works would year years your ";

/** Lower case without punctuation, with one space around every word. */
export function plain(text: string): string {
  return ` ${
    text.toLowerCase().replace(/[\s!-\/:-@\[-`{-¿‐-⁞]+/g, " ").trim()
  } `;
}

/**
 * A word without its ending, so that "repairs" and "repaired" are alike. Three
 * letters match only whole words, so the longer form is a clue as well: for
 * "bake", "bak" finds "baking", and "bake" finds "bake" and "baker".
 */
function stems(word: string): string[] {
  const one = word.replace(/([^s])s$/, "$1");
  const short = one.replace(/(?:ing|er|ed|e)$/, "");
  if (short.length < 3 || short === one) return [one];
  return short.length === 3 ? [one, short] : [short];
}

/** The words of a question that a note can match, without their endings. */
export function clues(question: string): string[] {
  return plain(question).trim().split(" ").filter((word) =>
    word.length > 2 && !COMMON.includes(` ${word} `) &&
    (word.length > 3 ||
      !" and are but can for had has her him his how its may not now off old one our out own she the too two was who why you "
        .includes(` ${word} `))
  ).flatMap(stems);
}

/** Whether a word in the note starts with the clue. A short clue is a word. */
export function has(note: string, clue: string): boolean {
  return clue.length > 3
    ? note.includes(` ${clue}`)
    : note.includes(` ${clue} `) || note.includes(` ${clue}s `) ||
      note.includes(` ${clue}ing `);
}

/** How many of the clues the note has. The clues have spaces between them. */
export function score(note: string, clues: string): number {
  return clues.split(" ").reduce(
    (sum: number, clue) => clue !== "" && has(note, clue) ? sum + 1 : sum,
    0,
  );
}
