/** What the check reads and writes in the SQLite files of a deployment. */

// deno-lint-ignore no-external-import -- Deno's own SQLite needs no download.
import { DatabaseSync } from "node:sqlite";

import { sleep } from "@commonfabric/async/sleep";

import { PATIENCE_MS } from "./cf.ts";
import { type Folder, reason } from "./run.ts";
import { GRANT, SINK } from "./service.ts";

/** How often the servers of the check look for spaces to park. */
export const SWEEP_MS = 100;

/** Reads the catalog of a deployment whose server runs. */
function catalog(folder: Folder, query: string): Record<string, unknown>[] {
  const path = `${folder.deployment}/data/spaces/catalog.sqlite`;
  using store = new DatabaseSync(path, { readOnly: true });
  return store.prepare(query).all();
}

/** The tables that decide which rule runs after a change in another space. */
const RULE_TABLES = [
  "active",
  "dep_edges",
  "rule_watches",
  "rule_intents",
  "rule_queue",
];

/** The most rows of a table that the report shows. */
const SHOWN_ROWS = 50;

/**
 * Describes which spaces are open, which space watches which, and the calls
 * between spaces that wait. A space has the 12 digits that the server's log
 * gives it, and its name where the check has one.
 */
export function queueState(folder: Folder): string[] {
  const names = new Map(
    [...folder.names].map(([id, name]) => [id.slice(0, 12), name]),
  );
  const shown = (value: unknown) => {
    if (!(value instanceof Uint8Array)) return String(value);
    const id = value.toHex().slice(0, 12);
    return names.has(id) ? `${id} (${names.get(id)})` : id;
  };
  try {
    const known = new Set(
      catalog(folder, "SELECT name FROM sqlite_schema").map(({ name }) => name),
    );
    return RULE_TABLES.filter((table) => known.has(table)).flatMap((table) => {
      const rows = catalog(folder, `SELECT * FROM ${table}`);
      const fields = (row: Record<string, unknown>) =>
        Object.entries(row).map(([name, value]) => `${name} ${shown(value)}`);
      return [
        `${table}: ${rows.length} rows`,
        ...rows.slice(0, SHOWN_ROWS).map((row) =>
          `  ${fields(row).join(", ")}`
        ),
      ];
    });
  } catch (error) {
    return [`The catalog cannot be read: ${reason(error)}`];
  }
}

/** Returns the number of calls between spaces that wait in the queue. */
export function queued(folder: Folder): number {
  return catalog(folder, "SELECT id FROM rule_queue").length;
}

/** Waits until the server has parked the space with the identifier `id`. */
export async function parked(folder: Folder, id: string): Promise<void> {
  const end = Date.now() + PATIENCE_MS;
  const query = "SELECT lower(hex(space_id)) AS id FROM active";
  while (catalog(folder, query).some((row) => row.id === id)) {
    if (Date.now() > end) throw new Error(`The space ${id} stays open`);
    // The server says nowhere that it parked a space, so the check looks
    // again at the interval in which the server looks for idle spaces.
    await sleep(SWEEP_MS);
  }
}

/**
 * Encodes the record of the grant that lets `grantee` send to the sink, as
 * the server stores it: a version, a tag and a MessagePack map.
 */
export function grantRecord(grantee: string): Uint8Array {
  const text = (value: string) => {
    const bytes = new TextEncoder().encode(value);
    return bytes.length < 32
      ? [0xa0 | bytes.length, ...bytes]
      : [0xd9, bytes.length, ...bytes];
  };
  const digest = (bytes: Uint8Array) => [
    ...[0xdc, 0, bytes.length],
    ...[...bytes].flatMap((byte) => byte < 0x80 ? [byte] : [0xcc, byte]),
  ];
  return Uint8Array.of(
    ...[1, 0, 0x85],
    ...[...text("id"), ...digest(GRANT)],
    ...[...text("kind"), ...text("send")],
    ...[...text("resource"), ...digest(SINK)],
    ...[...text("grantee"), 0x81, ...text("user"), ...text(grantee)],
    ...[...text("deadline"), 0xc0],
  );
}

/**
 * Records the grant in the store at `path`, whose server has stopped. No
 * command of `cf` records a grant to send.
 */
export function recordGrant(path: string, grantee: string): void {
  using store = new DatabaseSync(path);
  store.prepare(
    "INSERT INTO grants SELECT coalesce(max(id), 0) + 1, ? FROM grants",
  ).run(grantRecord(grantee));
}
