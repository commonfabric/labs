/**
 * Reads a recipe that is written as Markdown.
 *
 * A module like this one holds functions that only compute. The page and the
 * handlers import them, and neither has to know how a recipe is written.
 */

/**
 * What is written before the first `##`. The box shows the title and the time
 * of every recipe, and a search costs as much as the text is long. So those
 * functions search only these lines, and not the whole recipe.
 */
function headOf(text: string): string {
  const end = text.indexOf("\n## ");
  return end < 0 ? text : text.slice(0, end);
}

/** The text after the first `#`, or an empty text. */
export function titleOf(text: string): string {
  const found = headOf(text).match(/^# +(.+)/m);
  return found ? found[1].trim() : "";
}

/** The number of people in "Serves 4", or 0. */
export function servesOf(text: string): number {
  const found = headOf(text).match(/serves (\d+)/i);
  return found ? Number(found[1]) : 0;
}

/** The time as it is written, such as "1 hour 20 minutes", or an empty text. */
export function timeOf(text: string): string {
  const time = /\d+ hours?(?: \d+ minutes)?|\d+ minutes/i;
  return headOf(text).match(time)?.[0] ?? "";
}

/** What is written below the heading `## name`. */
export function sectionOf(text: string, name: string): string {
  const sections = text.split("\n## ");
  const section = sections.find((part) =>
    part.slice(0, name.length).toLowerCase() === name.toLowerCase()
  );
  if (section === undefined) return "";
  const end = section.indexOf("\n");
  return end < 0 ? "" : section.slice(end).trim();
}

/** The lines of the list of ingredients, such as "- 200 g spaghetti". */
export function ingredientsOf(text: string): string[] {
  return sectionOf(text, "Ingredients")
    .split("\n")
    .filter((line) => line.startsWith("- "));
}

/** Reads "2", "1.5", "1,5", "1/2", "1 1/2" and "1½". Another text gives `NaN`. */
function numberFrom(text: string): number {
  const plain = text
    .replace("⅛", " 1/8").replace("¼", " 1/4").replace("⅓", " 1/3")
    .replace("½", " 1/2").replace("⅔", " 2/3").replace("¾", " 3/4");
  const found = ` ${plain.trim()}`.match(
    /^(?: (\d+(?:[.,]\d\d?)?))?(?: +(\d+)\/([1-9]\d*))?$/,
  );
  if (!found) return NaN;
  // `found[1]` is undefined in "1/2", and the other two are in "2".
  return Number((found[1] ?? "0").replace(",", ".")) +
    Number(found[2] ?? "0") / Number(found[3] ?? "1");
}

/**
 * Writes an amount as a cook reads it: 1½ cups, but 1.75 kg. An amount that
 * would be rounded to nothing is "under" the smallest one.
 */
function amountText(amount: number, unit: string): string {
  if (unit === "kg" || unit === "l") {
    if (amount < 0.005) return "under 0.01";
    return String(Math.round(amount * 100) / 100);
  }
  if (amount < 0.0625) return "under ⅛";
  if (amount >= 20) return String(Math.round(amount));
  const whole = Math.floor(amount);
  const rest = amount - whole;
  // Each limit lies halfway between two fractions.
  if (rest > 0.875) return String(whole + 1);
  if (rest < 0.0625) return String(whole);
  const part = rest < 0.1875
    ? "⅛"
    : rest < 0.29
    ? "¼"
    : rest < 0.42
    ? "⅓"
    : rest < 0.58
    ? "½"
    : rest < 0.71
    ? "⅔"
    : "¾";
  return whole === 0 ? part : `${whole}${part}`;
}

/**
 * Writes one ingredient again with `times` the amount. A line whose amount it
 * cannot read, such as "- a pinch of salt", stays as it is written.
 */
function scaled(line: string, times: number): string {
  // Three groups: the amount, a unit that can be missing, and the rest.
  const found = line.match(
    /^- +([\d⅛¼⅓½⅔¾][\d⅛¼⅓½⅔¾ .,\/–-]*)((?:g|kg|ml|l|tsp|tbsp)\b)?([^\d⅛¼⅓½⅔¾].*)/,
  );
  if (!found || found[3].startsWith("to ")) return line;
  // "2-3" has two ends. "2" begins and ends with the same number.
  const ends = found[1].split(/[–-]/).map((end) => numberFrom(end) * times);
  if (ends.length > 2 || !ends.every((end) => end > 0)) return line;
  const unit = found[2] ?? "";
  const amount = ends.map((end) => amountText(end, unit)).join("–");
  return `- **${`${amount} ${unit}`.trim()}** ${found[3].trim()}`;
}

/** The ingredients for that many people, as Markdown. */
export function ingredientsFor(people: number, text: string): string {
  const times = people / Math.max(1, servesOf(text));
  return sectionOf(text, "Ingredients")
    .split("\n")
    .map((line) => scaled(line, times))
    .join("\n");
}

/** What is missing before the text can be kept as a recipe, or "". */
export function problemWith(text: string): string {
  // The box reads every recipe, so one endless text could keep it from opening.
  if (text.length > 10_000) return "Keep it below 10,000 characters.";
  if (titleOf(text) === "") return "Start with a title, such as # Pancakes.";
  if (servesOf(text) === 0) return "Say how many it feeds, such as Serves 4.";
  if (ingredientsOf(text).length === 0) {
    return "List the ingredients below ## Ingredients, each after a dash.";
  }
  if (sectionOf(text, "Method") === "") {
    return "Describe the steps below ## Method.";
  }
  return "";
}
