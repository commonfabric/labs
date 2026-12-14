/** Reads and writes the trailing Markdown reference block of a note. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

/** One reference in document order. */
export interface ReferenceDefinition {
  /** Lowercase alphanumeric mention identifier. */
  key: string;

  /** Destination as written in the projection. */
  address: string;
}

/** The result of inspecting the last nonblank paragraph. */
export interface SplitBody {
  /** Original body when the paragraph contains prose. */
  content: string;

  /** Definitions in source order, including duplicate keys. */
  definitions: readonly ReferenceDefinition[];

  /** Lines that prevent the paragraph from becoming a definition block. */
  malformed: readonly string[];
}

/** Appends a block with one blank separator when both parts are present. */
export function attachDefinitions(
  content: string,
  definitions: readonly ReferenceDefinition[],
): string {
  const block = definitions.map((item) => `[${item.key}]: ${item.address}`)
    .join("\n");
  return definitions.length === 0
    ? content
    : content === ""
    ? block
    : content + "\n\n" + block;
}

/** Tests the complete line before splitting off the address. */
function isDefinition(line: string): boolean {
  return line !== "" &&
    line.replace(/^\[[0-9a-z]{6,10}\]:\s+\S+\s*$/, "") === "";
}

/** Removes the separator and final paragraph only if every line is a definition. */
export function splitDefinitions(body: string): SplitBody {
  const lines = body.split("\n");
  const end = lines.findLastIndex((line) => line.trim() !== "") + 1;
  const paragraph = lines.slice(0, end);
  const start = paragraph.findLastIndex((line) => line.trim() === "") + 1;
  const run = paragraph.slice(start);
  const malformed = run.filter((line) => !isDefinition(line));
  const valid = run.length > 0 && malformed.length === 0;
  const definitions = run.filter((_line) => valid).map((
    line,
  ): ReferenceDefinition => ({
    key: line.slice(1, line.indexOf("]")),
    address: line.slice(line.indexOf(":") + 1).trim(),
  }));
  return {
    content: valid
      ? paragraph.slice(0, Math.max(0, start - 1)).join("\n")
      : body,
    definitions,
    malformed,
  };
}

/** Exposes both the parsed projection and its canonical rendering. */
export default pattern((s: PatternState<{ body: string }>) => {
  const result = splitDefinitions(s.body);
  return {
    content: result.content,
    definitions: result.definitions,
    malformed: result.malformed,
    rendered: attachDefinitions(result.content, result.definitions),
  };
});
