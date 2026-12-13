/** Executes address-based row commands using only the public interface. */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { formatAddress } from "@commonfabric/row-client/address";
import {
  decodeRows,
  type EventMessage,
  type EventOutcome,
  type InterfaceExport,
  type SourceBundle,
} from "@commonfabric/row-client/protocol";

import {
  encodeToolArguments,
  TurnHandleTable,
} from "../../../cf-harness/src/row-adapter/handles.ts";
import type { SigningKey } from "../../../row-client/src/identity/mod.ts";
import { type RowAddress, rowAddress, rowName, spaceId } from "./address.ts";
import { type CliRowSession, openCliRowSession } from "./client.ts";
import { exitCode, reasonCodes, receipt } from "./exit-codes.ts";
import { EventJournal, type JournalEntry, journalEvent } from "./journal.ts";

/** The shared encoder consults this table only at declared references. */
class References extends TurnHandleTable {
  readonly #base: RowAddress;
  readonly #ids = new Set<string>();

  /** References stay in the target space. */
  constructor(base: RowAddress) {
    super();
    this.#base = base;
  }

  /** IDs that each fresh session must resolve before sending. */
  get ids() {
    return [...this.#ids];
  }

  /** Converts typed CLI input to the ABI's permanent row handle. */
  override resolve(input: string) {
    const address = rowAddress(input, this.#base);
    const entity = address.entity;
    if (
      entity?.kind !== "row" || address.tokens.length ||
      formatAddress(address) !== rowName(this.#base, entity.id.toHex())
    ) {
      throw new TypeError("Expected a row address in the target space");
    }
    const id = entity.id.toHex();
    this.#ids.add(id);
    return id;
  }
}

/** Encodes query literals and verb records using the C.6 declarations. */
export function argumentsFor(
  entry: InterfaceExport,
  args: unknown,
  address: RowAddress,
) {
  const table = new References(address);
  const input = entry.kind === "verb"
    ? entry.event
    : { kind: "record" as const, fields: entry.parameters };
  const bytes = encodeToolArguments({ kind: entry.kind, input }, args, table);
  return { bytes, references: table.ids };
}

/** Resolves a permanent target again on each socket that needs it. */
async function releaseId(session: CliRowSession, base: RowAddress, id: string) {
  const result = await session.resolve(rowAddress(rowName(base, id)));
  if (result.kind !== "found" || result.entity !== id) {
    throw new Error("Row reference unavailable");
  }
}

/** Keeps resolution failures uniform for absent and unreadable targets. */
export async function resolve(session: CliRowSession, address: RowAddress) {
  const result = await session.resolve(address);
  return {
    status: result.kind === "found"
      ? 0
      : result.kind === "notFound"
      ? reasonCodes["not-found"]
      : reasonCodes.unavailable,
    body: {
      address: result.kind === "found"
        ? result.canonical
        : formatAddress(address),
      ...result,
    },
  };
}

/** Binds the interface to the same permanent instance and plan as resolution. */
export async function describeInstance(
  session: CliRowSession,
  address: RowAddress,
) {
  const resolved = await session.resolve({ ...address, tokens: [] });
  if (resolved.kind !== "found") throw new Error(resolved.kind);
  if (resolved.target.kind !== "instance") {
    throw new TypeError("Expected an instance address");
  }
  const { space, entity: instance, canonical } = resolved;
  const demand = await session.demand(space, { instance });
  try {
    const description = await session.describe(space, instance);
    if (
      description.planHash !== resolved.target.plan ||
      (demand && description.planHash !== demand.planHash)
    ) {
      throw new Error("Plan changed during description");
    }
    // A directory advertises the entry view through its public interface.
    // Instances without one (including `~space`) require an explicit export.
    const view = demand?.view ??
      description.exports.find((e) =>
        (e.kind === "view" || e.kind === "output") && e.name === "[UI]"
      )?.id;
    return { address: canonical, space, instance, description, view };
  } finally {
    demand?.release();
  }
}

/** Resolves a named export or selects the configured entry view. */
function selectExport(
  exports: readonly InterfaceExport[],
  address: RowAddress,
  selector: number | undefined | "verb",
) {
  const [name] = address.tokens;
  const calling = selector === "verb";
  const matches = exports.filter((e) =>
    (calling ? e.kind === "verb" : e.kind !== "verb") &&
    (name === undefined ? e.id === selector : e.name === name)
  );
  if (matches.length !== 1 || address.tokens.length > 1) {
    throw new TypeError("Expected one exported name");
  }
  return matches[0];
}

/** Returns one projected durable window in the order delivered by the server. */
export async function read(
  session: CliRowSession,
  address: RowAddress,
  args: unknown,
  limit = 50,
  fields?: string,
) {
  if (!Number.isInteger(limit) || limit < 1 || limit > 65536) {
    throw new RangeError("Invalid row limit");
  }
  const { space, instance, description, view } = await describeInstance(
    session,
    address,
  );
  const entry = selectExport(description.exports, address, view);
  if (entry.kind === "verb" || entry.rows.kind !== "record") {
    throw new TypeError("Expected a row export");
  }
  const columns = entry.rows.fields;
  const projection = fields?.split(",").map((name) => {
    const selected = columns.filter((f) => f.name === name);
    if (selected.length !== 1) {
      throw new TypeError("Unknown or ambiguous field " + JSON.stringify(name));
    }
    return selected[0].id;
  });
  const { bytes, references } = argumentsFor(entry, args, address);
  for (const id of references) await releaseId(session, address, id);
  const first = await session.subscribe(space, instance, entry.id, {
    projection,
    once: true,
    parameters: entry.parameters.length ? bytes : new Uint8Array(),
    window: { count: limit, cursor: new Uint8Array() },
  });
  const delivery = decodeRows(first, first.subId, description);
  if (delivery.instance !== instance || delivery.view !== entry.id) {
    throw new Error("Unexpected row delivery");
  }
  const rows: string[] = [];
  const data = new Map<string, Map<string, unknown>>();
  for (const edit of delivery.edits) {
    if (edit.kind === "place") rows.splice(edit.at, 0, edit.id);
    if (edit.kind === "update") {
      const values = data.get(edit.id) ?? new Map();
      for (const [id, column] of edit.fields) {
        if (projection && !projection.includes(id)) {
          throw new Error("Unexpected projected field");
        }
        if (column?.value) values.set(column.field.name, column.value);
      }
      data.set(edit.id, values);
    }
  }
  return {
    address: rowName(address, instance, [entry.name]),
    positions: first.positions,
    hasMore: delivery.hasMore,
    rows: rows.map((id) => ({
      address: rowName(address, id),
      fields: data.get(id) ?? {},
    })),
  };
}

/** Prepares and journals a new action, or reuses an identical interrupted one. */
export async function prepareCall(
  session: CliRowSession,
  address: RowAddress,
  args: unknown,
  journal: EventJournal,
) {
  const { space, instance, description } = await describeInstance(
    session,
    address,
  );
  const verb = selectExport(description.exports, address, "verb");
  if (verb.kind !== "verb" || verb.callable === "doesNotMeet") {
    throw new Error("Verb unavailable to this principal");
  }
  const { bytes, references } = argumentsFor(verb, args, address);
  const target = rowName(address, instance, [verb.name]);
  const pending = (await journal.listPendingJournalEntries()).filter((e) =>
    e.origin === session.origin && e.principal === session.principal &&
    e.target === target
  );
  if (pending.length) {
    const matching = pending.filter((e) =>
      journalEvent(e).arguments.toHex() === bytes.toHex()
    );
    if (matching.length !== 1 || matching[0].server !== session.server) {
      throw new Error(
        "Pending action for this verb. Use --retry " +
          pending[0].clientEventIdHex,
      );
    }
    return matching[0];
  }
  for (const id of references) await releaseId(session, address, id);
  const event: EventMessage = {
    kind: "event",
    clientEventId: crypto.getRandomValues(new Uint8Array(16)).toHex(),
    space,
    instance,
    planHash: description.planHash,
    handler: verb.id,
    createdAtMs: Date.now(),
    arguments: bytes,
    sessionValues: new Uint8Array(),
    dependencies: [],
  };
  return await journal.record(session, event, target, verb.name, references);
}

/** Redelivers only the published bytes, including after a disconnect. */
export async function deliver(
  session: CliRowSession,
  key: SigningKey,
  journal: EventJournal,
  entry: JournalEntry,
) {
  const event = journalEvent(entry);
  if (
    key.did !== entry.principal || session.principal !== entry.principal ||
    session.origin !== entry.origin || session.server !== entry.server
  ) throw new Error("Journal binding mismatch");
  const address = rowAddress(entry.target);
  const id = entry.clientEventIdHex;
  async function send(connection: CliRowSession) {
    for (const ref of new Set([event.instance, ...entry.references])) {
      await releaseId(connection, address, ref);
    }
    return await connection.invoke(Uint8Array.fromHex(entry.wireHex), id);
  }
  let outcome: EventOutcome | { kind: "unsettled" };
  try {
    outcome = await send(session);
  } catch {
    await session.close();
    try {
      const retry = await openCliRowSession(entry.origin, key, entry.server);
      try {
        outcome = await send(retry);
      } finally {
        await retry.close();
      }
    } catch {
      outcome = { kind: "unsettled" };
    }
  }
  if (outcome.kind !== "busy" && outcome.kind !== "unsettled") {
    try {
      await journal.settle(id);
    } catch {
      // A cleanup error must not turn a confirmed commit into a failed action.
      console.error("Could not remove settled journal entry " + id);
    }
  }
  return {
    status: exitCode(outcome),
    body: {
      address: entry.target,
      journalId: id,
      ...receipt(outcome, address),
    },
  };
}

/** Reads the text modules and optional exact lock bytes printed by source. */
export function parseBundle(value: unknown): SourceBundle {
  if (
    !isObjectNotArray(value) || typeof value.entry !== "string" ||
    !isObjectNotArray(value.modules) ||
    (value.lock !== undefined && typeof value.lock !== "string")
  ) throw new TypeError("Invalid source bundle");
  const modules = new Map(
    Object.entries(value.modules).map(([name, text]) => {
      if (
        typeof text !== "string" || !text.isWellFormed()
      ) throw new TypeError("Invalid module text");
      return [name, new TextEncoder().encode(text)];
    }),
  );
  return {
    entry: value.entry,
    modules,
    lock: value.lock === undefined ? undefined : Uint8Array.fromHex(value.lock),
  };
}

/** A fresh 256-bit claim makes the server stop after compile, before admission. */
export async function save(
  session: CliRowSession,
  address: RowAddress,
  bundle: SourceBundle,
  check = false,
) {
  if (address.entity) throw new TypeError("Save requires a space address");
  const result = await session.save({
    space: spaceId(address),
    bundle,
    lockMode: bundle.lock ? "update" : "init",
    expectedPlanHash: check
      ? crypto.getRandomValues(new Uint8Array(32)).toHex()
      : undefined,
  });
  const target = formatAddress(address);
  if (check && result.kind === "mismatch") {
    return {
      status: 0,
      body: {
        address: target,
        kind: "checked",
        planHash: result.planHash,
        compilerVersion: result.compilerVersion,
      },
    };
  }
  const status = result.kind === "accepted"
    ? exitCode(result.outcome)
    : result.kind === "rejected"
    ? reasonCodes.invalid
    : result.kind === "refused"
    ? reasonCodes.policy
    : result.kind === "fault"
    ? 13
    : result.kind === "busy"
    ? reasonCodes.unavailable
    : 12;
  return { status, body: { address: target, ...result } };
}

/** Fetches source with live demand when the deployment lists the plan. */
export async function source(
  session: CliRowSession,
  address: RowAddress,
  planHash?: string,
) {
  if (address.tokens.length) {
    throw new TypeError("Expected a space or instance address");
  }
  const space = spaceId(address);
  if (address.entity) {
    const resolved = await session.resolve(address);
    if (resolved.kind !== "found" || resolved.target.kind !== "instance") {
      throw new Error("Instance unavailable");
    }
    planHash ??= resolved.target.plan;
    address = rowAddress(resolved.canonical);
  }
  if (!planHash || !/^[0-9a-f]{64}$/.test(planHash)) {
    throw new TypeError("Expected a plan hash");
  }
  const demand = await session.demand(space, { planHash });
  try {
    const result = await session.source(space, planHash);
    const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
    const modules = result.kind === "found"
      ? Object.fromEntries(
        [...result.modules].map(([path, text]) => [path, decoder.decode(text)]),
      )
      : undefined;
    return {
      status: result.kind === "refused" ? reasonCodes.policy : 0,
      body: { address: formatAddress(address), ...result, modules },
    };
  } finally {
    demand?.release();
  }
}
