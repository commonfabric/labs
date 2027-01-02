/**
 * Reads a recipe that is written as Markdown.
 *
 * A module like this one holds functions that only compute. The page and the
 * handlers import them, and neither has to know how a recipe is written.
 */

/** The text after the first `#`, or an empty text. */
export function titleOf(text: string): string {
  // The parentheses make a group. `found[1]` is the text that it matched.
  const found = text.match(/^# +(.+)/m);
  return found ? found[1].trim() : "";
}

/** The number of people in "Serves 4", or 0. */
export function servesOf(text: string): number {
  const found = text.match(/serves (\d+)/i);
  return found ? Number(found[1]) : 0;
}

/** The time as it is written, such as "25 minutes", or an empty text. */
export function timeOf(text: string): string {
  return text.match(/\d+ (?:minutes|hours?)/i)?.[0] ?? "";
}

/** What is written below the heading `## name`. */
export function sectionOf(text: string, name: string): string {
  const sections = text.split("\n## ");
  const section = sections.find((part) =>
    part.toLowerCase().startsWith(name.toLowerCase())
  );
  if (section === undefined) return "";
  const end = section.indexOf("\n");
  return end < 0 ? "" : section.slice(end).trim();
}

/** Reads "2", "1.5" and "1/2". */
function numberFrom(text: string): number {
  const [top = "", bottom] = text.split("/");
  return bottom === undefined ? Number(top) : Number(top) / Number(bottom);
}

/** The lines of the list of ingredients, such as "- 200 g spaghetti". */
export function ingredientsOf(text: string): string[] {
  return sectionOf(text, "Ingredients")
    .split("\n")
    .filter((line) => line.startsWith("- "));
}

/** Writes an amount as a cook reads it: 1½ and not 1.5. */
function amountText(amount: number): string {
  if (amount >= 20) return String(Math.round(amount));
  const whole = Math.floor(amount);
  const rest = amount - whole;
  if (rest < 0.1) return whole === 0 ? "⅛" : String(whole);
  if (rest > 0.9) return String(whole + 1);
  const part = rest < 0.29
    ? "¼"
    : rest < 0.42
    ? "⅓"
    : rest < 0.58
    ? "½"
    : rest < 0.7
    ? "⅔"
    : "¾";
  return whole === 0 ? part : `${whole}${part}`;
}

/** Writes one ingredient again with `times` the amount. */
function scaled(line: string, times: number): string {
  // Three groups: the number, a unit that can be missing, and the rest. A line
  // without a number, such as "- salt", does not match, and `found` is `null`.
  const found = line.match(
    /^- +(\d+(?:[.\/]\d+)?)( (?:g|kg|ml|l|tsp|tbsp)\b)? +(.+)/,
  );
  if (!found) return line;
  const amount = amountText(numberFrom(found[1]) * times);
  return `- **${amount}${found[2] ?? ""}** ${found[3]}`;
}

/** The ingredients for that many people, as Markdown. */
export function ingredientsFor(people: number, text: string): string {
  const times = people / Math.max(1, servesOf(text));
  return ingredientsOf(text).map((line) => scaled(line, times)).join("\n");
}

/** What is missing before the text can be kept as a recipe, or "". */
export function problemWith(text: string): string {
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
