/** Durable CALL-10 records. A published file contains the exact event bytes. */

import { join } from "@std/path";

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { parseAddressStrict } from "@commonfabric/row-client/address";
import {
  decodeClientMessage,
  encodeMessage,
  type EventMessage,
} from "@commonfabric/row-client/protocol";

import { parseDid } from "../../../row-client/src/identity/mod.ts";
import { deployment, rowAddress, spaceId } from "./address.ts";
import type { CliRowSession } from "./client.ts";

/** Authority pinned across process and session lifetimes. */
type Binding = Pick<CliRowSession, "origin" | "principal" | "server">;

/** Metadata needed to reestablish session knowledge before redelivery. */
export interface JournalEntry extends Binding {
  /** The filename stem and stable receipt identifier. */
  readonly clientEventIdHex: string;

  /** Space digest from the event. */
  readonly spaceId: string;

  /** Permanent instance and export address. */
  readonly target: string;

  /** Export selected when the event was created. */
  readonly verbName: string;

  /** Encoded CRAB event, including the plan pin. */
  readonly wireHex: string;

  /** Original timestamp used by the server's retry window. */
  readonly createdAtMs: number;

  /** Row IDs supplied in typed reference positions. */
  readonly references: readonly string[];
}

const validId = /^[a-f0-9]{32}$/;

/** Rejects mixed metadata and wire images before any network operation. */
export function journalEvent(entry: JournalEntry) {
  const message = decodeClientMessage(Uint8Array.fromHex(entry.wireHex));
  const address = rowAddress(entry.target);
  const { entity, tokens } = parseAddressStrict(entry.target);
  if (
    message.kind !== "event" ||
    message.clientEventId !== entry.clientEventIdHex ||
    message.createdAtMs !== entry.createdAtMs ||
    message.space !== entry.spaceId ||
    message.space !== spaceId(address) || entity?.kind !== "row" ||
    entity.id.toHex() !== message.instance || tokens.length !== 1 ||
    tokens[0] !== entry.verbName ||
    deployment(address, entry.origin) !== entry.origin ||
    !parseDid(entry.principal) || !parseDid(entry.server) ||
    !message.planHash || encodeMessage(message).toHex() !== entry.wireHex
  ) {
    throw new Error("Invalid journal event");
  }
  return message;
}

function defaultDirectory() {
  const state = Deno.env.get("XDG_STATE_HOME");
  const home = Deno.env.get("HOME");
  if (!state && !home) {
    throw new Error("Set a journal directory with --journal-dir");
  }
  return join(state || join(home!, ".local", "state"), "cf", "row", "pending");
}

/** Persists the directory entry as well as the bytes it names. */
async function syncDirectory(path: string) {
  if (Deno.build.os === "windows") return;
  using dir = await Deno.open(path);
  await dir.sync();
}

/** One private directory shared by independent CLI processes. */
export class EventJournal {
  readonly #dir: string;

  /** Uses the user's state directory unless the caller selects another. */
  constructor(directory = defaultDirectory()) {
    this.#dir = directory;
  }

  /** Publishes a complete, synchronized record before the caller may send. */
  async record(
    binding: Binding,
    event: EventMessage,
    target: string,
    verbName: string,
    references: readonly string[],
  ) {
    const { origin, principal, server } = binding;
    const entry: JournalEntry = {
      origin,
      principal,
      server,
      target,
      verbName,
      references,
      spaceId: event.space,
      createdAtMs: event.createdAtMs,
      clientEventIdHex: event.clientEventId,
      wireHex: encodeMessage(event).toHex(),
    };
    journalEvent(entry);
    const path = this.#path(event.clientEventId);
    await Deno.mkdir(this.#dir, { recursive: true, mode: 0o700 });
    const temp = await Deno.makeTempFile({ dir: this.#dir });
    try {
      await Deno.writeTextFile(temp, JSON.stringify(entry), { mode: 0o600 });
      using file = await Deno.open(temp, { write: true });
      await file.sync();
      await Deno.rename(temp, path);
    } catch (error) {
      await Deno.remove(temp);
      throw error;
    }
    await syncDirectory(this.#dir);
    return entry;
  }

  /** Reads a complete record under its original identifier. */
  async recoverJournalEntry(id: string): Promise<JournalEntry> {
    const raw: unknown = JSON.parse(await Deno.readTextFile(this.#path(id)));
    if (
      !isObjectNotArray(raw) || raw.clientEventIdHex !== id ||
      typeof raw.wireHex !== "string" || typeof raw.createdAtMs !== "number" ||
      typeof raw.spaceId !== "string" || typeof raw.target !== "string" ||
      typeof raw.verbName !== "string" ||
      typeof raw.origin !== "string" || typeof raw.server !== "string" ||
      typeof raw.principal !== "string" ||
      !Array.isArray(raw.references) ||
      !raw.references.every((r) =>
        typeof r === "string" && /^[a-f0-9]{64}$/.test(r)
      )
    ) {
      throw new Error("Malformed journal entry " + id);
    }
    const entry = {
      clientEventIdHex: id,
      wireHex: raw.wireHex,
      createdAtMs: raw.createdAtMs,
      spaceId: raw.spaceId,
      target: raw.target,
      verbName: raw.verbName,
      origin: raw.origin,
      server: raw.server,
      principal: raw.principal,
      references: raw.references,
    };
    journalEvent(entry);
    return entry;
  }

  /** Ignores unpublished files and concurrently settled events. */
  async listPendingJournalEntries() {
    const entries: JournalEntry[] = [];
    try {
      for await (const file of Deno.readDir(this.#dir)) {
        if (!file.isFile || !/^[a-f0-9]{32}\.json$/.test(file.name)) continue;
        try {
          entries.push(await this.recoverJournalEntry(file.name.slice(0, -5)));
        } catch (error) {
          if (!(error instanceof Deno.errors.NotFound)) throw error;
        }
      }
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
    return entries.sort((a, b) => a.createdAtMs - b.createdAtMs);
  }

  /** Forgets a receipt or terminal rejection, including concurrent retries. */
  async settle(id: string) {
    try {
      await Deno.remove(this.#path(id));
      await syncDirectory(this.#dir);
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
  }

  #path(id: string) {
    if (!validId.test(id)) throw new TypeError("Invalid journal ID");
    return join(this.#dir, id + ".json");
  }
}
