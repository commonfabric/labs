/**
 * Measures `demandersOfRoots()`, which a serving loop's run supply calls for
 * each run of an action to find the demanding pairs of the action's demand
 * roots, over a registry shaped like a served chat room: a room piece with 164
 * demand keys filed under it and 200 message-row pieces with 36 each, every
 * key demanded by each of 8 sessions of 4 principals. One iteration resolves
 * the room's own roots once and each row's roots, the row and the room, once.
 *
 * `recomputed` keeps no roots' demanders from one call to the next, so each
 * call walks every key under each of its roots, as the first calls after a
 * change to the registry do. `recorded` keeps them across iterations, as the
 * calls between two changes do. Building the registry and the first filling of
 * what `recorded` keeps stay outside timing, and each result's size is checked
 * after the timed interval.
 */

import { expect } from "@std/expect";
import type { ScopeKeyIdentity } from "@commonfabric/memory/v2";

import { demandersOfRoots } from "../src/executor/space-server.ts";

const ROOM_KEYS = 164;
const ROWS = 200;
const ROW_KEYS = 36;
const PRINCIPALS = 4;
const SESSIONS_PER_PRINCIPAL = 2;

const identities: Array<[string, ScopeKeyIdentity]> = [];
for (let p = 0; p < PRINCIPALS; p++) {
  for (let s = 0; s < SESSIONS_PER_PRINCIPAL; s++) {
    const principal = `did:key:bench-${p}`;
    const sessionId = `session-${p}-${s}`;
    identities.push([
      `${principal}\0${sessionId}`,
      { principal, sessionId: sessionId as never },
    ]);
  }
}

const keysByRootId = new Map<string, Set<string>>();
const keysByResolvedRoot = new Map<string, Set<string>>();
const demandersByKey = new Map<string, Map<string, ScopeKeyIdentity>>();

/**
 * Files `count` keys under the piece at `rootId`, each demanded by every
 * session: the root's own space-scoped key, and keys of documents that
 * resolve to the piece.
 */
function fileKeys(rootId: string, count: number): void {
  const own = `space\0${rootId}`;
  keysByRootId.set(rootId, new Set([own]));
  demandersByKey.set(own, new Map(identities));
  const resolved = new Set<string>();
  for (let k = 1; k < count; k++) {
    const key = `space\0of:${rootId}-doc-${k}`;
    resolved.add(key);
    demandersByKey.set(key, new Map(identities));
  }
  keysByResolvedRoot.set(rootId, resolved);
}

fileKeys("of:room", ROOM_KEYS);
const chains: string[][] = [["of:room"]];
for (let r = 0; r < ROWS; r++) {
  fileKeys(`of:row-${r}`, ROW_KEYS);
  chains.push([`of:row-${r}`, "of:room"]);
}
const keyIndexes = [keysByRootId, keysByResolvedRoot];

/** Resolves every chain once, and returns the size of each result. */
function sweep(
  recorded?: Map<string, ReadonlyMap<string, ScopeKeyIdentity>>,
): number[] {
  return chains.map((chain) =>
    demandersOfRoots(chain, keyIndexes, demandersByKey, [], recorded).length
  );
}

const sizes = new Array(chains.length).fill(identities.length);

Deno.bench({
  name: "recomputed",
  group: "demanders of roots",
  fn(b) {
    b.start();
    const found = sweep();
    b.end();
    expect(found).toEqual(sizes);
  },
});

const recorded = new Map<string, ReadonlyMap<string, ScopeKeyIdentity>>();
sweep(recorded);

Deno.bench({
  name: "recorded",
  group: "demanders of roots",
  fn(b) {
    b.start();
    const found = sweep(recorded);
    b.end();
    expect(found).toEqual(sizes);
  },
});
