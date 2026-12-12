import { setModernCellRepConfig } from "@commonfabric/data-model/cell-rep";
import * as FS from "@std/fs";
import { isDID } from "@commonfabric/identity/did";

import type { MemorySpace } from "@commonfabric/memory/interface";
import { normalizeInviteHost } from "@commonfabric/memory/space-invites";
import type { SpaceKeyStanding } from "@commonfabric/memory/v2";
import { verifyConnectionAuthorization } from "@commonfabric/memory/v2/connection-auth";
import * as MemoryServer from "@commonfabric/memory/v2/server";
import { verifySessionOpenAuthorization } from "@commonfabric/memory/v2/session-open-auth";
import type { EnvReader } from "@commonfabric/runner";
import { experimentalOptionsWithFollowedPosture } from "@commonfabric/runner/experimental-posture";

import { MemoryRouterPolicy } from "./memory-router.ts";
import { memoryEngineStoreUrl } from "./memory-store-url.ts";
import env from "@/env.ts";
import { buildInfo } from "@/lib/build-info.ts";
import { experimentalPosture } from "@/lib/experimental-posture.ts";
import { identity } from "@/lib/identity.ts";
import {
  memoryAclPrincipalsFor,
  serverExecutionEnabledFromEnv,
} from "@/lib/server-execution-flag.ts";

/** The environment settings the memory server is configured from. */
export type MemoryEnvironment = Pick<
  typeof env,
  | "MEMORY_ROUTER_CONFIG_FILE"
  | "MEMORY_ACL_MODE"
  | "DB_PATH"
  | "MEMORY_DIR"
  | "MEMORY_SERVICE_DIDS"
  | "MEMORY_DELEGATING_DIDS"
  | "MEMORY_MINIMUM_CLIENT_GENERATION"
  | "API_URL"
  | "MEMORY_SYNC_CID_REFERENCES"
  | "MEMORY_RETIRE_BARE_DID_LABELS"
  | "MEMORY_WATCH_WALK_YIELD"
  | "MEMORY_STORE_READS_DIGEST"
  | "MEMORY_ACL_DELEGATIONS"
  | "MEMORY_DOCUMENT_CACHE_BUDGET_BYTES"
  | "MEMORY_DOCUMENT_CACHE_MAX_ENTRIES"
  | "MEMORY_DOCUMENT_CACHE_TOTAL_BUDGET_BYTES"
  | "MEMORY_UNTRUSTED_MESSAGE_SLOTS"
>;

/** A memory server and the handle that closes it with its private listener. */
export interface OpenedMemory {
  server: MemoryServer.Server;
  memory: { close(): Promise<void> };
}

/**
 * Closes `routedListener`, when there is one, and then `server`. A server is
 * closed even when its listener fails to close, and the listener's failure is
 * thrown, aggregated with the server's when that fails too.
 */
export async function closeMemory(
  server: { close(): Promise<void> },
  routedListener: { close(): Promise<void> } | undefined,
): Promise<void> {
  try {
    await routedListener?.close();
  } catch (error) {
    try {
      await server.close();
    } catch (cleanup) {
      throw new AggregateError([error, cleanup], "Memory cleanup failed");
    }
    throw error;
  }
  await server.close();
}

/**
 * Builds this process's memory server over the store at `store`, configured
 * from `environment`, as this process's `identity`, with the experimental
 * flags `getEnv` reads, and starts its private Mode A listener when
 * `MEMORY_ROUTER_CONFIG_FILE` names one.
 *
 * @throws If Mode A and `MEMORY_DELEGATING_DIDS` are both configured; if
 * Mode A is configured without directory storage and enforced explicit ACLs,
 * or `MEMORY_DELEGATING_DIDS` without directory storage and enforced ACLs;
 * or if `MEMORY_DELEGATING_DIDS` is configured without server execution, or
 * lists a DID that is not an Ed25519 DID, is this process's own identity, or
 * is also in `MEMORY_SERVICE_DIDS`.
 */
export async function openMemory(
  environment: MemoryEnvironment,
  getEnv: EnvReader,
  store: URL,
): Promise<OpenedMemory> {
  const memoryAudience = identity.did();
  const routerPolicy = environment.MEMORY_ROUTER_CONFIG_FILE === ""
    ? undefined
    : new MemoryRouterPolicy(environment.MEMORY_ROUTER_CONFIG_FILE);
  if (
    routerPolicy !== undefined &&
    (environment.MEMORY_ACL_MODE !== "enforce" || environment.DB_PATH)
  ) {
    throw new Error(
      "Mode A requires directory storage and enforced explicit ACLs",
    );
  }
  const delegating = didList(environment.MEMORY_DELEGATING_DIDS);
  // A person's toolshed: its peers read as each space's owner and change
  // nothing, which rests on access lists being enforced over a store per
  // space, whose absence refuses a peer's open. It does not require an
  // explicit access list, as Mode A does: a space moved here without one
  // stays its owner's, and the holder's own key, which is no service DID
  // under server execution, keeps registering its disk sources.
  if (
    delegating.length > 0 &&
    (environment.MEMORY_ACL_MODE !== "enforce" || environment.DB_PATH)
  ) {
    throw new Error(
      "MEMORY_DELEGATING_DIDS requires directory storage and enforced ACLs",
    );
  }
  // A person's toolshed is in no deployment's directory as a delegating
  // toolshed, and a deployment's toolshed takes its peers from its directory.
  if (delegating.length > 0 && routerPolicy !== undefined) {
    throw new Error(
      "MEMORY_DELEGATING_DIDS and MEMORY_ROUTER_CONFIG_FILE cannot both be " +
        "set: a toolshed takes its delegating peers from one of them",
    );
  }

  if (routerPolicy !== undefined) {
    // Mode A runs at the cell representation the deployment configures, which
    // its clients must share: a hello at the other one fails the handshake.
    // Runtime startup later reads the same flag; initialize the Memory
    // encoder before the private listener advertises its capabilities.
    setModernCellRepConfig(
      experimentalOptionsWithFollowedPosture(getEnv).modernCellRep === true,
    );
  }

  // Server-execution v2 (OW31, RULED 2026-08-18/19): under the flag this
  // process's own identity is a DELEGATING principal — the serving loop's
  // loopback sessions carry the `actingAs: "space-owner"` READ binding, so
  // their reads run as the space's OWNER (the user whose space it is), and
  // the service identity itself reads a space's ACL only. It is NOT an
  // OWNER-class memory service principal: the operator's
  // `MEMORY_SERVICE_DIDS` list is used verbatim under the flag, and the
  // Phase-7 implicit-OWNER blanket is retired (the serving identity never
  // writes into users' home spaces; served writes ride the wave's §2b
  // delegated carriage under the acting user). Behind the memory router each
  // toolshed identity the directory lists, but for one listed
  // `delegating: false`, is a delegating principal too: a
  // crossing from the toolshed serving another space opens its session, with
  // the same binding, as that toolshed's identity. OFF the flag the
  // delegating class is empty, and the process identity is an OWNER-class
  // service principal: its indexed-collection host maintains the
  // collections of every space over loopback sessions
  // (docs/features/indexed-collections.md, "Which runtime maintains").
  const serverExecutionOn = serverExecutionEnabledFromEnv(getEnv);
  const memoryAclPrincipals = memoryAclPrincipalsFor({
    configured: didList(environment.MEMORY_SERVICE_DIDS),
    delegating,
    processIdentityDid: identity.did(),
    serverExecution: serverExecutionOn,
    // Behind the memory router each toolshed has an identity of its own, and
    // the directory lists them: a crossing from another toolshed arrives as
    // a session of that toolshed's identity. `listsToolshed` answers only
    // for those not listed `delegating: false`.
    ...(routerPolicy !== undefined
      ? { listsPeer: (did: string) => routerPolicy.listsToolshed(did) }
      : {}),
  });
  if (serverExecutionOn) {
    console.log(
      `Memory: server-execution v2 ON — process identity ${identity.did()} ` +
        "is a DELEGATING memory principal (ACL-only service reads; every " +
        "other served read runs under the acting user via the " +
        "actingAs binding; docs/specs/server-side-execution/protocol.md §2b)",
    );
    if (delegating.length > 0) {
      console.log(
        `Memory: MEMORY_DELEGATING_DIDS names ${delegating.length} ` +
          "delegating peer(s), which read as each space's owner and change " +
          "nothing here (docs/specs/memory-v2/04-protocol.md §4.3.13)",
      );
    } else if (memoryAclPrincipals.isDelegatingPeer !== undefined) {
      console.log(
        "Memory: each toolshed the memory router's directory lists, but for " +
          "one it lists `delegating: false`, is a DELEGATING memory " +
          "principal too (crossings from the toolshed serving another " +
          "space; docs/specs/memory-v2/routed-mode-a.md)",
      );
    }
    if (memoryAclPrincipals.serviceDids.includes(identity.did())) {
      console.log(
        "Memory: NOTE — the operator's MEMORY_SERVICE_DIDS also lists the " +
          "process identity, which keeps OWNER-class service semantics by " +
          "explicit configuration (OW31 scope report flag F1); the " +
          "delegating listing is then moot",
      );
    }
  } else {
    console.log(
      `Memory: server execution OFF — process identity ${identity.did()} ` +
        "is an OWNER-class memory service principal, for the sessions of " +
        "its indexed-collection host",
    );
  }

  // Session.open verification is shared with the standalone server. Toolshed
  // requires the signed invocation to carry its audience DID and the
  // challenge issued to this WebSocket connection.
  const authorizeSessionOpen = (
    message: Parameters<typeof verifySessionOpenAuthorization>[0],
    context: Parameters<typeof verifySessionOpenAuthorization>[1],
  ): Promise<string> => verifySessionOpenAuthorization(message, context);

  // Under `sharedMemoryConnection` a key authenticates once for a whole
  // connection, which may then carry the sessions of several spaces. Without
  // the flag the server verifies no `connection.auth` and does not advertise
  // the capability, so its clients sign each `session.open`.
  const sharedMemoryConnection =
    experimentalOptionsWithFollowedPosture(getEnv).sharedMemoryConnection ===
      true;

  // The store URL is derived in memory-store-url.ts (DB_PATH single-file mode
  // or MEMORY_DIR directory mode). Log which mode is active for this server.
  if (environment.DB_PATH) {
    console.log(`Memory: Using single database file: ${environment.DB_PATH}`);
  } else {
    console.log(`Memory: Using directory mode: ${environment.MEMORY_DIR}`);
  }

  await FS.ensureDir(store);

  const server = new MemoryServer.Server({
    serverBuild: buildInfo.commitSha ?? undefined,
    minimumClientGeneration: environment.MEMORY_MINIMUM_CLIENT_GENERATION,
    store,
    authorizeSessionOpen,
    ...(sharedMemoryConnection || routerPolicy !== undefined
      ? { authorizeConnection: verifyConnectionAuthorization }
      : {}),
    // Invitations issued here name this deployment's public origin, so the
    // HTTP routes and `space.invite` requests check codes against the same
    // host.
    inviteHost: normalizeInviteHost(environment.API_URL),
    // Offered unless the deployment turns it off; a client takes it only when
    // it opts in.
    syncCidReferences: environment.MEMORY_SYNC_CID_REFERENCES,
    // On unless the deployment turns it off; each store is respelled as it
    // opens, once.
    retireBareDidLabels: environment.MEMORY_RETIRE_BARE_DID_LABELS,
    // Off unless the deployment turns it on.
    ...(environment.MEMORY_WATCH_WALK_YIELD
      ? {
        watchWalkYield: {
          sliceMs: MemoryServer.DEFAULT_WATCH_WALK_SLICE_MS,
        },
      }
      : {}),
    // The posture this process publishes on `/api/meta`, read when an open
    // asks rather than now: it is published once the Runtime exists, after
    // this server is constructed, and until then it names no instances.
    namesInstances: () => experimentalPosture()?.instanceNames === true,
    sessionOpenAuth: {
      audience: memoryAudience,
    },
    acl: {
      mode: environment.MEMORY_ACL_MODE,
      serviceDids: memoryAclPrincipals.serviceDids,
      delegatingDids: memoryAclPrincipals.delegatingDids,
      ...(memoryAclPrincipals.isDelegatingPeer !== undefined
        ? { isDelegatingPeer: memoryAclPrincipals.isDelegatingPeer }
        : {}),
      delegations: environment.MEMORY_ACL_DELEGATIONS,
    },
    ...(routerPolicy !== undefined
      ? {
        ownsSpace: (space: string) => routerPolicy.owns(space),
        createsSpace: (space: string) => routerPolicy.creates(space),
        requireExplicitAcl: true,
        spaceKeyStandingElsewhere,
      }
      : {}),
    documentCacheBudgetBytes: environment.MEMORY_DOCUMENT_CACHE_BUDGET_BYTES,
    documentCacheMaxEntries: environment.MEMORY_DOCUMENT_CACHE_MAX_ENTRIES,
    // On unless the deployment turns it off, as it must before rolling back to
    // a version that predates digest-form rows.
    storeReadsDigest: environment.MEMORY_STORE_READS_DIGEST,
    documentCacheTotalBudgetBytes:
      environment.MEMORY_DOCUMENT_CACHE_TOTAL_BUDGET_BYTES,
    untrustedMessageSlots: environment.MEMORY_UNTRUSTED_MESSAGE_SLOTS,
  });
  const routedListener = await routerPolicy?.start(server).catch(
    async (error) => {
      await server.close();
      throw error;
    },
  );
  return {
    server,
    memory: { close: () => closeMemory(server, routedListener) },
  };
}

/** The DIDs a comma-separated environment setting lists. */
function didList(value: string): string[] {
  return value.split(",").map((did) => did.trim()).filter((did) =>
    did.length > 0
  );
}

export { memoryEngineStoreUrl };

/**
 * How this toolshed asks the toolshed holding a space what that space's key
 * is (`spaceKeyStandingElsewhere`): through this toolshed's own runtime,
 * which reaches every space's owner and is made after this server, so it is
 * given here when it starts. Until then, such a question fails.
 */
let spaceKeyStandingAsker:
  | ((space: MemorySpace) => Promise<SpaceKeyStanding | undefined>)
  | undefined;

/**
 * What the toolshed holding `space` knows of its key, asked through the
 * asker {@link askSpaceKeyStandingWith} set; `undefined` for a space that is
 * no DID, which names no key.
 *
 * @throws Until an asker is set.
 */
export function spaceKeyStandingElsewhere(
  space: string,
): Promise<SpaceKeyStanding | undefined> {
  if (spaceKeyStandingAsker === undefined) {
    throw new Error("This toolshed cannot yet ask another about a space's key");
  }
  return isDID(space)
    ? spaceKeyStandingAsker(space)
    : Promise.resolve(undefined);
}

/** Sets how this toolshed asks another about a space's key. */
export function askSpaceKeyStandingWith(
  asker: (space: MemorySpace) => Promise<SpaceKeyStanding | undefined>,
): void {
  spaceKeyStandingAsker = asker;
}

export const { server: memoryServer, memory } = await openMemory(
  env,
  Deno.env.get,
  memoryEngineStoreUrl,
);
console.log("Memory: Provider initialized successfully");
