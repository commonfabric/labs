/**
 * Several patterns on one port, each at its own path, each started, hinted
 * and seeded as `server.ts` starts one; and every value a client is sent
 * carries, on each part of it stored in a document of its own (a profile a
 * vote links to), that document's link, so a client can tell whose it is.
 *
 * Run: deno run -A runtime/cli/lib/heddle/several.ts <several.json> [port]
 *
 *   several.json: [{ "name": "lunch-poll", "main": "<pattern.tsx>",
 *                    "hints"?: ["<hints.json>", ...], "seed"?: "<plan.json>" }]
 *
 * A pattern is reached at ws://127.0.0.1:<port>/<name>. Paths in the file
 * are relative to the working directory. A seed is a `seed-spaces.ts` plan.
 */

import { type Cell } from "@commonfabric/runner";
import { attach, overlay, type Running, startPattern } from "./server.ts";
import { seedInSpaces } from "./seed-spaces.ts";

interface Entry {
  name: string;
  main: string;
  hints?: string[];
  seed?: string;
}

const read = async (path: string) => JSON.parse(await Deno.readTextFile(path));

/**
 * `value`, read from `cell`, with the link of each object in it that is
 * stored in another document than the one holding it, under the link
 * sigil's key beside its own properties. The field's own value and the
 * elements of a list it is are never marked: only what they link to.
 */
function linked(
  // deno-lint-ignore no-explicit-any
  cell: Cell<any>,
  value: unknown,
  holder: string | undefined,
): unknown {
  if (Array.isArray(value)) {
    return value.map((inner, i) => linked(cell.key(i), inner, holder));
  }
  if (typeof value !== "object" || value === null) return value;
  let link: { id: string; space: string; path: readonly string[] } | undefined;
  try {
    link = cell.resolveAsCell().getAsNormalizedFullLink();
  } catch {
    link = undefined;
  }
  const own = link ? `${link.space}/${link.id}` : holder;
  const out: Record<string, unknown> = {};
  for (const [key, inner] of Object.entries(value)) {
    out[key] = linked(cell.key(key), inner, own);
  }
  if (link && holder !== undefined && own !== holder) {
    out["/"] = {
      "link@1": { id: link.id, space: link.space, path: [...link.path] },
    };
  }
  return out;
}

/** A `value` message's value with its links, as `linked` marks them. */
function withLinks(text: string, running: Running): string {
  const message = JSON.parse(text);
  if (message.type !== "value" || message.value === null) return text;
  message.value = linked(
    running.result.key(message.field),
    message.value,
    undefined,
  );
  return JSON.stringify(message);
}

/** `socket` as `attach` uses it, its sent values marked with their links. */
function linking(socket: WebSocket, running: Running): WebSocket {
  return new Proxy(socket, {
    get(target, key) {
      if (key === "send") {
        return (text: string) => target.send(withLinks(text, running));
      }
      const value = Reflect.get(target, key, target);
      return typeof value === "function" ? value.bind(target) : value;
    },
    set(target, key, value) {
      return Reflect.set(target, key, value, target);
    },
  });
}

if (import.meta.main) {
  const [file, port = "7532"] = Deno.args;
  const entries: Entry[] = await read(file);
  const running = new Map<string, Running>();
  for (const entry of entries) {
    let hints = {};
    for (const path of entry.hints ?? []) {
      hints = overlay(hints, await read(path)) as object;
    }
    const started = await startPattern(entry.main, hints);
    if (entry.seed) await seedInSpaces(started, await read(entry.seed));
    running.set(entry.name, started);
    console.error(`cf heddle: ${entry.name} started`);
  }
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: Number(port), onListen: () => {} },
    (request) => {
      const name = new URL(request.url).pathname.slice(1);
      const pattern = running.get(name);
      if (!pattern) return new Response("no such pattern", { status: 404 });
      const { socket, response } = Deno.upgradeWebSocket(request);
      attach(linking(socket, pattern), pattern);
      return response;
    },
  );
  for (const name of running.keys()) {
    console.error(`cf heddle: ws://127.0.0.1:${server.addr.port}/${name}`);
  }
}
