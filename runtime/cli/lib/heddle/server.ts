/**
 * `cf heddle`, a prototype server for Heddle (`protocol.md` beside this
 * file): one pattern, run in the CLI's runtime on emulated storage, offered
 * to each client as its data and its actions, with no view.
 *
 * Run: deno run -A runtime/cli/lib/heddle/server.ts <pattern.tsx> [port]
 *        [--hints hints.json] [--seed seed.json]
 */

import { parseArgs } from "@std/cli/parse-args";
import { type Cell, type JSONSchema, sendEvent } from "@commonfabric/runner";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
import { createRuntime } from "../dev.ts";
import { seed } from "./seed.ts";

type Schema = Exclude<JSONSchema, boolean> & {
  $defs?: Record<string, JSONSchema>;
};

/** A field or an action, and its schema. */
export interface Offered {
  name: string;
  schema: JSONSchema;
}

/**
 * What `describe` answers: the pattern's fields and actions, each in the
 * order its result schema declares them.
 */
export interface Description {
  name: string;
  fields: Offered[];
  actions: Offered[];
  $defs: Record<string, JSONSchema>;
}

/** A message a client sends (`protocol.md`, "Messages"). */
type ClientMessage =
  | { type: "describe" }
  | { type: "sub"; fields: string[] }
  | { type: "unsub"; fields: string[] }
  | { type: "send"; id: number; action: string; event: unknown };

/** A running pattern: its result cell and what it offers. */
export interface Running {
  result: Cell<Record<string, unknown>>;
  description: Description;
  runtime: Awaited<ReturnType<typeof createRuntime>>;
  idle: () => Promise<void>;
}

/**
 * Compiles the pattern at `main`, runs one instance of it, and describes
 * it from its result schema, with `hints` laid over that schema.
 */
export async function startPattern(
  main: string,
  hints: Schema = {},
): Promise<Running> {
  const runtime = await createRuntime();
  const space = runtime.storageManager.as.did();
  // Registered as a deployed pattern's modules are, so the runtime can start
  // its handlers when an event arrives, with no view pulling them.
  const program = await resolveLocalProgram(
    (resolver) => runtime.harness.resolve(resolver),
    { main },
  );
  const { main: exports } = await runtime.patternManager
    .compileAndRegisterModules(program, undefined, { space });
  // deno-lint-ignore no-explicit-any
  const pattern = exports?.default as any;
  const tx = runtime.edit();
  const result = runtime.getCell<Record<string, unknown>>(
    space,
    `heddle ${main}`,
    undefined,
    tx,
  );
  runtime.run(tx, pattern, {}, result);
  runtime.prepareTxForCommit?.(tx);
  await tx.commit().settled;
  await runtime.idle();
  const schema = overlay(pattern.resultSchema as Schema, hints) as Schema;
  // The runtime computes what is read: held open, every field and every
  // action's handler is live, as under a viewer, whoever subscribes.
  const { $UI: _, ...offered } = schema.properties ?? {};
  result.asSchema({ ...schema, properties: offered }).sink(() => {});
  await runtime.idle();
  return {
    result,
    description: describe(schema, String(result.key("$NAME").get() ?? main)),
    runtime,
    idle: () => runtime.idle(),
  };
}

/**
 * The fields and actions `schema` declares: a property read as a stream
 * is an action, its schema the event's; `$UI` is the VDOM path's, not this
 * one's; every other property is a field.
 */
export function describe(schema: Schema, name: string): Description {
  const fields: Offered[] = [];
  const actions: Offered[] = [];
  for (const [key, entry] of Object.entries(schema.properties ?? {})) {
    if (key === "$UI" || key === "$NAME") continue;
    const asCell = typeof entry === "object" ? entry.asCell : undefined;
    if (Array.isArray(asCell) && asCell.includes("stream")) {
      const { asCell: _, ...event } = entry as Schema;
      actions.push({ name: key, schema: event });
    } else {
      fields.push({ name: key, schema: entry });
    }
  }
  return { name, fields, actions, $defs: schema.$defs ?? {} };
}

/** `base` with `over` laid on it, object by object; `over` wins a leaf. */
export function overlay(base: unknown, over: unknown): unknown {
  if (
    typeof base !== "object" || base === null || Array.isArray(base) ||
    typeof over !== "object" || over === null || Array.isArray(over)
  ) return over === undefined ? base : over;
  const out: Record<string, unknown> = { ...base };
  for (const [key, value] of Object.entries(over)) {
    out[key] = overlay((base as Record<string, unknown>)[key], value);
  }
  return out;
}

/** A field's schema, standing alone: with the document's `$defs`. */
function standing(running: Running, field: string): JSONSchema {
  const declared = running.description.fields.find((offered) =>
    offered.name === field
  )?.schema;
  return typeof declared === "object"
    ? { ...declared, $defs: running.description.$defs }
    : declared ?? false;
}

/**
 * Serves `running` on `socket`: a description on asking, each field
 * subscribed sent whole on every change, and an event sent to an action
 * the description declares, answered once its handling has committed.
 */
export function attach(socket: WebSocket, running: Running): void {
  const subscribed = new Map<string, () => void>();
  const send = (message: object) => {
    if (socket.readyState === WebSocket.OPEN) {
      socket.send(JSON.stringify(message));
    }
  };
  socket.onmessage = (frame) => {
    // A client that breaks the protocol loses its own socket, not the
    // server every other client shares.
    let message: ClientMessage;
    try {
      message = JSON.parse(frame.data);
    } catch {
      return socket.close(1007, "not a JSON text message");
    }
    switch (message.type) {
      case "describe":
        send({ type: "description", ...running.description });
        break;
      case "sub":
        for (const field of message.fields) {
          if (subscribed.has(field)) continue;
          if (!running.description.fields.some((f) => f.name === field)) {
            send({ type: "value", field, error: "no such field" });
            continue;
          }
          const cell = running.result.key(field).asSchema(
            standing(running, field),
          );
          subscribed.set(
            field,
            cell.sink((value) => {
              send({ type: "value", field, value: value ?? null });
            }),
          );
        }
        break;
      case "unsub":
        for (const field of message.fields) {
          subscribed.get(field)?.();
          subscribed.delete(field);
        }
        break;
      case "send": {
        const { id, action, event } = message;
        if (!running.description.actions.some((a) => a.name === action)) {
          send({ type: "sent", id, ok: false, error: "no such action" });
          break;
        }
        sendEvent(
          running.result.key(action),
          event ?? {},
          (tx) => {
            const status = tx.status();
            send({
              type: "sent",
              id,
              ok: status.status === "done",
              ...(status.status === "error"
                ? { error: String(status.error?.name ?? status.status) }
                : {}),
            });
          },
        );
        break;
      }
      default:
        socket.close(1008, "not a Heddle message");
    }
  };
  socket.onclose = () => {
    for (const cancel of subscribed.values()) cancel();
    subscribed.clear();
  };
}

/** Serves `running` on `127.0.0.1:port`; port 0 picks a free one. */
export function serve(
  running: Running,
  port: number,
): Deno.HttpServer<Deno.NetAddr> {
  return Deno.serve(
    { hostname: "127.0.0.1", port, onListen: () => {} },
    (request) => {
      const { socket, response } = Deno.upgradeWebSocket(request);
      attach(socket, running);
      return response;
    },
  );
}

if (import.meta.main) {
  const args = parseArgs(Deno.args, { string: ["hints", "seed"] });
  const [main, port = "7419"] = args._.map(String);
  const read = async (path?: string) =>
    path ? JSON.parse(await Deno.readTextFile(path)) : undefined;
  const running = await startPattern(main, await read(args.hints) ?? {});
  const plan = await read(args.seed);
  if (plan) await seed(running, plan);
  const server = serve(running, Number(port));
  console.error(`cf heddle: ws://127.0.0.1:${server.addr.port}/ ${main}`);
}
