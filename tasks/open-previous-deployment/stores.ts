/** What the check reads and writes in the SQLite files of a deployment. */

// deno-lint-ignore no-external-import -- Deno's own SQLite needs no download.
import { DatabaseSync } from "node:sqlite";

import { sleep } from "@commonfabric/async/sleep";

import { PATIENCE_MS } from "./cf.ts";
import type { Folder } from "./run.ts";
import { GRANT, SINK } from "./service.ts";

/** How often the servers of the check look for spaces to park. */
export const SWEEP_MS = 100;

/** Reads the catalog of a deployment, whether its server runs or not. */
function catalog(folder: Folder, query: string): Record<string, unknown>[] {
  const path = `${folder.deployment}/data/spaces/catalog.sqlite`;
  using store = new DatabaseSync(path, { readOnly: true });
  return store.prepare(query).all();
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
