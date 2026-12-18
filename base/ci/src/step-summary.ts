/**
 * What a job writes into its step summary.
 *
 * GitHub takes the file `GITHUB_STEP_SUMMARY` names whole or not at all.
 * A file past `SUMMARY_LIMIT` is refused and what it held is lost, so a
 * step that prints a list the size of its input costs the summary every
 * line written before the list as well. Everything written here stays
 * inside the bound: what does not fit is left out and a line says so.
 */

import { unicodeWidth } from "@std/cli/unicode-width";

import { maxOf } from "@commonfabric/collections/math";

/** The most characters a line of a job's log holds before it is cut. */
export const LINE_LIMIT = 1000;

/**
 * `line` as a log shows it: whole where it fits `limit`, and otherwise its
 * start and how long it was. A runner takes tens of minutes over a line of
 * a megabyte, and the job waits on its writes meanwhile, so nothing taken
 * from records or from the tree, such as a test's name, reaches a log uncut.
 */
export function clipped(line: string, limit: number = LINE_LIMIT): string {
  if (line.length <= limit) return line;
  // Not between the halves of a character outside the basic plane.
  const end = /[\uD800-\uDBFF]/.test(line[limit - 1]!) ? limit - 1 : limit;
  return `${line.slice(0, end)}… (${line.length} characters)`;
}

/** The largest summary GitHub accepts. */
export const SUMMARY_LIMIT = 1024 * 1024;

/** What stands in the summary for the lines that did not fit. */
const ELIDED = "_Cut here: the rest of this is in the job log._";

const ENCODER = new TextEncoder();

/** Somewhere `main` writes to, as a standard stream is. */
type Writer = Pick<typeof Deno.stdout, "write">;

/** How many bytes `text` occupies in the summary file. */
function bytes(text: string): number {
  return ENCODER.encode(text).length;
}

/**
 * As much of `text` as `room` bytes hold, cut between lines so that no
 * line and no character is split in half, and with `ELIDED` in place of
 * what was cut. Nothing at all where the room holds no whole line, so a
 * summary already at the bound gains nothing rather than a run of
 * markers saying so.
 */
export function fit(text: string, room: number): string {
  if (bytes(text) <= room) return text;
  const marker = `${ELIDED}\n`;
  let used = bytes(marker);
  const kept: string[] = [];
  for (const line of text.split("\n")) {
    const size = bytes(line) + 1;
    if (used + size > room) break;
    used += size;
    kept.push(line);
  }
  if (kept.length === 0) return "";
  return kept.map((line) => `${line}\n`).join("") + marker;
}

/**
 * Appends to the job summary, within what GitHub accepts. A run with no
 * summary file named is every run outside a GitHub job, and writes
 * nothing. Throws where the file is named and cannot be measured, since
 * a summary written past the bound is a summary lost.
 */
export function appendSummary(text: string): void {
  const at = Deno.env.get("GITHUB_STEP_SUMMARY");
  if (at === undefined || at.length === 0) return;
  // The bound is on the file rather than on one write, so what is
  // already there comes off the room this call has. A file the first
  // write is about to create holds nothing.
  let spent = 0;
  try {
    spent = Deno.statSync(at).size;
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  const body = fit(text, SUMMARY_LIMIT - spent);
  if (body.length === 0) return;
  Deno.writeTextFileSync(at, body, { append: true });
}

/**
 * Sets the step output `name` to `value`, for a later step's condition to
 * read. A run with no output file named is every run outside a GitHub job,
 * and sets nothing.
 */
export function setStepOutput(name: string, value: string): void {
  const at = Deno.env.get("GITHUB_OUTPUT");
  if (at === undefined || at.length === 0) return;
  Deno.writeTextFileSync(at, `${name}=${value}\n`, { append: true });
}

/**
 * Says something both on the job's output and in its summary. The summary
 * renders Markdown and the log does not, so the log gets each table drawn.
 * `log` is where the output goes, for a command whose standard output is
 * an answer something else reads.
 */
export function say(
  lines: readonly string[],
  log: (text: string) => void = console.log,
): void {
  const text = `${
    lines.join("\n").split("\n").map((line) => clipped(line)).join("\n")
  }\n`;
  log(drawTables(text));
  appendSummary(text);
}

/**
 * `text` with each Markdown table in it drawn in box-drawing characters,
 * and everything else as it was. A table is a row of cells between pipes,
 * a row of dashes under it, and the rows of cells after that. What a code
 * fence holds is quoted rather than rendered, so it stays as it was.
 */
export function drawTables(text: string): string {
  const lines = text.split("\n");
  const drawn: string[] = [];
  let fenced = false;
  for (let at = 0; at < lines.length;) {
    if (/^\s*(```|~~~)/.test(lines[at]!)) fenced = !fenced;
    if (!fenced && isRow(lines[at]!) && isDelimiter(lines[at + 1])) {
      const rows = [cellsOf(lines[at]!)];
      at += 2;
      while (at < lines.length && isRow(lines[at]!)) {
        rows.push(cellsOf(lines[at++]!));
      }
      for (const line of box(rows)) drawn.push(line);
    } else {
      drawn.push(lines[at++]!);
    }
  }
  return drawn.join("\n");
}

/** Whether `line` is a row of a Markdown table. */
function isRow(line: string): boolean {
  return line.trimStart().startsWith("|");
}

/** Whether `line` is the row of dashes under a Markdown table's header. */
function isDelimiter(line: string | undefined): boolean {
  return line !== undefined && isRow(line) &&
    cellsOf(line).every((cell) => /^:?-+:?$/.test(cell));
}

/** The cells of one row of a Markdown table, with their pipes unescaped. */
function cellsOf(row: string): string[] {
  return row.trim().replace(/^\|/, "").replace(/(?<!\\)\|$/, "")
    .split(/(?<!\\)\|/)
    .map((cell) => cell.trim().replaceAll("\\|", "|"));
}

/**
 * `rows`, the first of them the header, drawn as a box. A row short of
 * cells is drawn with the rest empty.
 */
function box(rows: readonly string[][]): string[] {
  // In the columns a monospaced log gives each character: two for a wide
  // one, and none for a mark combining with the one before it.
  const width = unicodeWidth;
  const widths = Array.from(
    { length: maxOf(rows.map((row) => row.length)) },
    (_, column) => maxOf(rows.map((row) => width(row[column] ?? ""))),
  );
  const rule = (left: string, middle: string, right: string) =>
    left + widths.map((cells) => "─".repeat(cells + 2)).join(middle) + right;
  const line = (row: readonly string[]) =>
    "│" +
    widths.map((cells, column) => {
      const cell = row[column] ?? "";
      return ` ${cell}${" ".repeat(cells - width(cell))} `;
    }).join("│") +
    "│";
  const [header, ...body] = rows;
  return [
    rule("┌", "┬", "┐"),
    line(header!),
    rule("├", "┼", "┤"),
    ...body.map(line),
    rule("└", "┴", "┘"),
  ];
}

/**
 * Writes the whole of `bytes`. One `write` takes only as much as the
 * reader on the other end has room for, so a summary the size of a job
 * log takes several, and stopping after the first would cut it where
 * nothing decided to.
 *
 * Throws where a write takes nothing, which would otherwise be a loop
 * that never ends and never writes.
 */
export async function writeWhole(
  to: Writer,
  bytes: Uint8Array,
): Promise<void> {
  for (let at = 0; at < bytes.length;) {
    const written = await to.write(bytes.subarray(at));
    if (written <= 0) {
      throw new Error(
        `wrote ${written} of the ${bytes.length - at} bytes left`,
      );
    }
    at += written;
  }
}

/** What the command line is handed, which is nothing of a repository's. */
export interface StepSummaryDeps {
  /** What the text is read from; standard input where not given. */
  stdin?: ReadableStream<Uint8Array>;

  /** Where what fits is written; standard output where not given. */
  stdout?: Writer;

  /** Where the usage is written; standard error where not given. */
  stderr?: Writer;
}

/**
 * The command line: writes as much of the text it is handed as the room
 * its arguments name holds, and returns the status it exits with, 2 for
 * arguments that name no room. A workflow step whose text is some
 * command's output rather than a task in its repository pipes it through
 * here, so that the one rule about what fits is the one every caller
 * applies. The step keeps whatever it wraps the text in, a heading or a
 * code fence, outside the room it asks for.
 */
export async function main(
  args: readonly string[],
  deps: StepSummaryDeps = {},
): Promise<number> {
  const text = await new Response(deps.stdin ?? Deno.stdin.readable).text();
  const room = args.length === 2 && args[0] === "--room"
    ? Number(args[1])
    : Number.NaN;
  if (!Number.isSafeInteger(room) || room < 0) {
    await writeWhole(
      deps.stderr ?? Deno.stderr,
      ENCODER.encode("usage: step-summary.ts --room <whole number of bytes>\n"),
    );
    return 2;
  }
  await writeWhole(deps.stdout ?? Deno.stdout, ENCODER.encode(fit(text, room)));
  return 0;
}

if (import.meta.main) Deno.exit(await main(Deno.args));
