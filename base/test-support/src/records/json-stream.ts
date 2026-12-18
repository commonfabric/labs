/**
 * Reads and writes one JSON document a line at a time, so that the longest
 * string V8 can hold, about 537 million characters, bounds no document.
 *
 * The document is ordinary JSON, laid out so that each of its lines can be
 * parsed alone. A document on one line is one of those too.
 */

/** A JSON array or object. */
type Container = unknown[] | Record<string, unknown>;

/** How many characters of lines are gathered before they are handed on. */
const CHUNK_LENGTH = 1 << 16;

/**
 * How many containers are around a value that is written on one line. The
 * largest such value in a selection aggregate is one commit's outcomes.
 */
const DEPTH_AT_ONCE = 3;

function isContainer(value: unknown): value is Container {
  return typeof value === "object" && value !== null;
}

/**
 * `value` as a JSON document, in chunks of whole lines. `value` holds only
 * what JSON does, and members that are undefined, which are left out.
 */
export function* jsonChunks(value: unknown): Generator<string> {
  let chunk = "";
  for (const line of linesOf(value)) {
    chunk += line;
    if (chunk.length < CHUNK_LENGTH) continue;
    yield chunk;
    chunk = "";
  }
  yield chunk;
}

/**
 * Helper for `jsonChunks()`, which yields one line for each value and for
 * each mark that opens or closes a container, between `before` and `after`.
 */
function* linesOf(
  value: unknown,
  before = "",
  after = "",
  depth = 0,
): Generator<string> {
  const members = isContainer(value) && depth < DEPTH_AT_ONCE
    ? Object.entries(value).filter(([, member]) => member !== undefined)
    : [];
  if (members.length === 0) {
    yield `${before}${JSON.stringify(value)}${after}\n`;
    return;
  }
  const isArray = Array.isArray(value);
  yield `${before}${isArray ? "[" : "{"}\n`;
  let left = members.length;
  for (const [key, member] of members) {
    yield* linesOf(
      member,
      isArray ? "" : `${JSON.stringify(key)}:`,
      --left > 0 ? "," : "",
      depth + 1,
    );
  }
  yield `${isArray ? "]" : "}"}${after}\n`;
}

/**
 * The value of the JSON document `stream` holds in UTF-8, or undefined where
 * it holds none, or one that is not laid out as `jsonChunks()` lays it out or
 * on one line. No stream holds none. Rejects where the stream fails.
 */
export async function parseJsonStream(
  stream: AsyncIterable<Uint8Array> | null,
): Promise<unknown> {
  // The document is read as the one member of an array around it.
  const document: unknown[] = [];
  const open: Container[] = [document];
  // Whether a member comes next, rather than the end of the innermost of the
  // open containers.
  let expecting = true;
  try {
    for await (const line of readLines(stream ?? [])) {
      const container = open.at(-1)!;
      const [start, end] = Array.isArray(container) ? "[]" : "{}";
      const more = line.endsWith(",");
      const text = more ? line.slice(0, -1) : line;
      if (text === end && !expecting && open.length > 1) {
        open.pop();
        expecting = more;
        continue;
      }
      const opens = text.endsWith("[") ? "]" : text.endsWith("{") ? "}" : "";
      const members: Container = JSON.parse(`${start}${text}${opens}${end}`);
      const [added, ...others] = Object.entries(members);
      if (
        !expecting || added === undefined || others.length > 0 ||
        (opens !== "" && more)
      ) {
        return undefined;
      }
      const [key, member] = added;
      if (Array.isArray(container)) container.push(member);
      else container[key] = member;
      if (opens !== "" && isContainer(member)) open.push(member);
      expecting = more || opens !== "";
    }
  } catch (error) {
    if (error instanceof SyntaxError) return undefined;
    throw error;
  }
  return expecting || open.length > 1 || document.length > 1
    ? undefined
    : document[0];
}

/**
 * How many bytes are decoded at once. A chunk can be any length, and the text
 * of a long one can be longer than the longest string.
 */
export const DECODED_AT_ONCE = 1 << 20;

/** The lines of the UTF-8 text `stream` holds, without their ends. */
async function* readLines(
  stream: AsyncIterable<Uint8Array> | Iterable<Uint8Array>,
): AsyncGenerator<string> {
  // Deno's decoder otherwise can drop a byte order mark that starts a chunk
  // in the middle of the text, where it is part of a name.
  const decoder = new TextDecoder("utf-8", { ignoreBOM: true });
  let line = "";
  for await (const chunk of stream) {
    for (let at = 0; at < chunk.length; at += DECODED_AT_ONCE) {
      const bytes = chunk.subarray(at, at + DECODED_AT_ONCE);
      const [first, ...rest] = decoder.decode(bytes, { stream: true })
        .split("\n");
      line += first;
      for (const next of rest) {
        yield line;
        line = next;
      }
    }
  }
  line += decoder.decode();
  if (line !== "") yield line;
}
