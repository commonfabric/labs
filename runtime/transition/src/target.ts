/** Ordinary signed client calls against an operator-pinned installation. */

import { delay } from "@std/async";

import { sha256 } from "@commonfabric/content-hash";
import { decodeExecutablePlan } from "@commonfabric/pattern-compiler";
import {
  type Bytes,
  decodeRows,
  type Described,
  encodeMessage,
  type EventMessage,
  type ResultValue,
  type StructuralType,
} from "@commonfabric/row-client/protocol";

import {
  type CliRowSession,
  openCliRowSession,
} from "../../cli/lib/row/client.ts";
import {
  parseDid,
  type SigningKey,
} from "../../row-client/src/identity/mod.ts";

import type { SourceRow } from "./source.ts";

/** The client uses the same executable bytes as the installed ordinary client. */
export interface Installation {
  instance: string;
  plan: string;
  lineage: string;
  planHash: string;
}

/** A signed deployment with a pinned identity. */
export interface Server {
  url: string;
  server: string;
}

/** Resolves a verb's handler and view from the executable, pinned by digest. */
export function destination(
  installation: Installation,
  map: { verb: string; view: string },
) {
  const bytes = Deno.readFileSync(installation.plan);
  const plan = decodeExecutablePlan(bytes);
  const entry = [...plan.interface.verbs].find(([, v]) =>
    v.name.current === map.verb
  );
  const outputs = [...plan.interface.outputs];
  const view = outputs.find(([, v]) => v.name.current === map.view)?.[0];
  if (sha256(bytes).toHex() !== installation.planHash) {
    throw new Error("Installed plan changed");
  }
  return {
    instance: installation.instance,
    planHash: installation.planHash,
    verb: entry?.[1],
    verbId: entry?.[0],
    plan,
    view,
  };
}

/** Authenticates each viewer independently and refuses a principal substitution. */
export async function connect(server: Server, key: SigningKey) {
  const origin = new URL(server.url);
  if (
    !parseDid(server.server) || origin.origin !== server.url ||
    (origin.protocol !== "https:" &&
      !(origin.protocol === "http:" &&
        ["localhost", "127.0.0.1", "[::1]"].includes(origin.hostname)))
  ) throw new Error("Expected a pinned HTTPS origin or loopback");
  const session = await openCliRowSession(server.url, key, server.server);
  if (session.principal !== key.did) {
    await session.close();
    throw new Error("Unexpected session principal");
  }
  return session;
}

type Destination = ReturnType<typeof destination>;

/** A stable retry scope includes both the source address and the actual arguments. */
export function eventFor(
  row: SourceRow,
  space: string,
  target: Destination,
  args: Bytes,
  createdAtMs: number,
): EventMessage {
  if (!target.verb) throw new TypeError("Missing exported verb");
  const { instance, planHash } = target;
  const handler = target.verbId!;
  const key = [
    row.file,
    row.scope,
    row.id,
    row.kind,
    row.index,
    row.fingerprint,
    space,
    instance,
    planHash,
    handler,
    sha256(args).toHex(),
  ];
  return {
    kind: "event",
    space,
    instance,
    planHash,
    handler,
    createdAtMs,
    clientEventId: sha256(new TextEncoder().encode(JSON.stringify(key)))
      .toHex(),
    arguments: args,
    sessionValues: new Uint8Array(),
    dependencies: [],
  };
}

/**
 * Resubmits the identical event once at the server's requested admission
 * time. Persistent backpressure remains visible in the refusal totals.
 */
export async function submit(
  session: Pick<CliRowSession, "invoke">,
  event: EventMessage,
  onBusy?: (ms: number) => void,
) {
  const wire = encodeMessage(event);
  const outcome = await session.invoke(wire, event.clientEventId);
  if (outcome.kind !== "busy") return outcome;
  onBusy?.(outcome.retryAfterMs);
  await delay(outcome.retryAfterMs);
  return await session.invoke(wire, event.clientEventId);
}

/** The native stored-value codec delivers a principal as opaque UTF-8 bytes. */
function wireType(type: StructuralType): StructuralType {
  if (type.kind === "scalar" && type.name === "principal") {
    return { kind: "scalar", name: "opaque" };
  }
  if (type.kind === "record") {
    return {
      ...type,
      fields: type.fields.map((f) => ({ ...f, type: wireType(f.type) })),
    };
  }
  return type;
}

/** Reads and decodes a bounded window of the pinned projection. */
export async function readWindow(
  session: CliRowSession,
  space: string,
  target: Destination,
  count: number,
  cursor = new Uint8Array(),
) {
  const { instance, planHash, view } = target;
  if (view === undefined) throw new Error("Missing verification view");
  const first = await session.subscribe(space, instance, view, {
    parameters: new Uint8Array(),
    once: true,
    window: { cursor, count },
  });
  const description = await session.describe(space, instance);
  const wire: Described = {
    ...description,
    exports: description.exports.map((e) =>
      e.kind === "verb" ? e : { ...e, rows: wireType(e.rows) }
    ),
  };
  const delivery = decodeRows(first, first.subId, wire);
  if (
    delivery.instance !== instance || delivery.planHash !== planHash ||
    delivery.view !== view
  ) throw new Error("Incomplete or mismatched verification view");
  return delivery;
}

/** Decodes a mapped record in permanent column order. */
export async function readView(
  session: CliRowSession,
  space: string,
  target: Destination,
) {
  const rows = new Map<string, ReadonlyMap<number, ResultValue>>();
  let cursor = new Uint8Array();
  for (;;) {
    const delivery = await readWindow(session, space, target, 256, cursor);
    const before = rows.size;
    for (const edit of delivery.edits) {
      if (edit.kind === "place") {
        cursor = Uint8Array.fromHex(edit.id);
        rows.set(edit.id, new Map());
      }
      if (edit.kind !== "update") continue;
      const columns = [...edit.fields.values()];
      const record = columns[0]?.value;
      if (columns.length === 1 && record?.kind === "record") {
        rows.set(edit.id, record.fields);
      } else {
        rows.set(
          edit.id,
          new Map(
            columns.flatMap((c) => c?.value ? [[c.field.id, c.value]] : []),
          ),
        );
      }
    }
    if (!delivery.hasMore) return rows;
    if (rows.size === before) {
      throw new Error("Nonadvancing verification window");
    }
  }
}
