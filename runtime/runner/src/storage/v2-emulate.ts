import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { aclDocId, type DeletionTombstone } from "@commonfabric/memory/acl";
import type { DID, MemorySpace, Signer } from "@commonfabric/memory/interface";
import type { MemoryProtocolFlags } from "@commonfabric/memory/v2";
import * as MemoryV2Client from "@commonfabric/memory/v2/client";
import * as Engine from "@commonfabric/memory/v2/engine";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import { namesInstancesByDefault } from "../builder/instance-name.ts";
import { servingContextLoopback } from "../executor/serving-context.ts";
import type { SpaceHostRegistration } from "../space-host.ts";
import { DelegationStore } from "./delegation-store.ts";
import { type Options, type SessionFactory, StorageManager } from "./v2.ts";

const emulatedMemoryAudience = "did:key:z6Mk-runner-emulated-memory";

/**
 * Build a stock in-process memory server for loopback storage managers:
 * {@link authorizeLoopbackSessionOpen} as its authorizer, an emulated
 * audience, and optionally a fan-out cadence — `"manual"` disables
 * timer-driven fan-out entirely: either explicit synchronization point
 * (`flushSessions()`, or `idle()`, which drains held fan-out to keep its
 * quiescence contract) delivers it. The controlled-staleness shape. Its
 * posture (INV-16) names instances when `namesInstances` returns `true`, and
 * by default when a runtime of this build names them by default
 * (`namesInstancesByDefault()`): a toolshed publishes its runtime's resolved
 * flags as its posture, so that is the posture a toolshed of this build
 * serves with when its deployment sets none.
 */
export const newLoopbackServer = (options?: {
  audience?: string;
  subscriptionRefreshDelayMs?: number | "manual";
  store?: URL;

  /** A registry the caller owns (tests): the registry's own detached-session
   * TTL decides how long the sessions of a connection that closed without
   * ending them — and their watches, i.e. their DEMAND — linger, and pruning
   * against it is lazy, so a test that has to observe a session GONE removes
   * it rather than waiting the window out. A manager's `close()` ends its
   * sessions first, which leaves them no demand at once. Absent, the
   * server's default registry and resume window apply. */
  sessions?: MemoryV2Server.SessionRegistry;

  /** The server's delegating class (tests): the service identity a serving
   * runtime's sessions carry, as a toolshed running server execution lists
   * its own process identity. */
  delegatingDids?: readonly string[];

  /**
   * The server's access-list mode (tests), `"off"` when absent, as for a
   * memory server given no `acl` option. Under `"enforce"` the server refuses
   * what a space's list does not grant and reports `accessListsEnforced` when
   * a session opens.
   */
  aclMode?: MemoryV2Server.MemoryAclMode;

  /**
   * The server's posture (INV-16), asked at each open of an unmarked space
   * that declares `instanceNames: true`, as the memory server's own option
   * of that name is.
   */
  namesInstances?: () => boolean;
}): MemoryV2Server.Server =>
  new MemoryV2Server.Server({
    authorizeSessionOpen: authorizeLoopbackSessionOpen,
    namesInstances: options?.namesInstances ?? namesInstancesByDefault,
    sessionOpenAuth: {
      audience: options?.audience ?? emulatedMemoryAudience,
    },
    ...(options?.delegatingDids !== undefined || options?.aclMode !== undefined
      ? {
        acl: {
          mode: options?.aclMode ?? "off",
          ...(options?.delegatingDids !== undefined
            ? { delegatingDids: options.delegatingDids }
            : {}),
        },
      }
      : {}),
    ...(options?.subscriptionRefreshDelayMs !== undefined
      ? { subscriptionRefreshDelayMs: options.subscriptionRefreshDelayMs }
      : {}),
    ...(options?.store !== undefined ? { store: options.store } : {}),
    ...(options?.sessions !== undefined ? { sessions: options.sessions } : {}),
  });

/**
 * The unsigned open a loopback session on `space` makes as `signer`, which
 * {@link authorizeLoopbackSessionOpen} admits as the principal it names. The
 * chain `delegations` holds for the space and that principal, read at each
 * open, rides as a signed open would carry it, CIDs in the invocation and
 * bytes beside it, for the loopback server to verify the same way.
 */
export const loopbackSessionOpenAuth = (
  delegations: DelegationStore,
  space: MemorySpace,
  signer: Signer | undefined,
): MemoryV2Client.SessionOpenAuthFactory =>
(_space, _session, context) => {
  const chain = signer === undefined
    ? undefined
    : delegations.chainFor(space, signer.did());
  return {
    invocation: {
      aud: context.audience,
      challenge: context.challenge.value,
      ...(chain === undefined ? {} : { prf: chain.map((d) => d.cid) }),
    },
    authorization: {
      principal: signer?.did(),
      ...(chain === undefined ? {} : {
        proofs: chain.map((d) => new FabricBytes(d.bytes)),
      }),
    },
  };
};

class EmulatedSessionFactory implements SessionFactory {
  readonly #getServer: () => MemoryV2Server.Server;

  /** The chains held here, one of which a session's open presents. */
  readonly #delegations = new DelegationStore();

  /**
   * Whether this factory's sessions declare that their runtime names
   * instances: what `setInstanceNames()` last chose, and until then this
   * build's default.
   */
  #instanceNames = namesInstancesByDefault();

  /**
   * Whether this factory's connections take `cid:` schema documents by
   * reference: what `setSyncCidReferences()` last chose, and until then not.
   */
  #syncCidReferences = false;

  /** Whether this factory's sessions are demand (`Options.demand`). */
  readonly #demand: boolean;

  constructor(
    getServer: () => MemoryV2Server.Server,
    demand = true,
  ) {
    this.#getServer = getServer;
    this.#demand = demand;
  }

  async create(
    space: MemorySpace,
    signer?: Signer,
    mountOptions: MemoryV2Client.MountOptions = {},
  ) {
    // A client session's frames are no serving loop's work, whichever
    // session's request caused them.
    const transport = servingContextLoopback(this.#getServer(), false);
    const client = await MemoryV2Client.connect({
      transport,
      instanceNames: this.#instanceNames,
      syncCidReferences: this.#syncCidReferences,
      demand: this.#demand,
    });
    const session = await client.mount(
      space,
      mountOptions,
      loopbackSessionOpenAuth(this.#delegations, space, signer),
    );
    return { client, session };
  }

  /** @inheritDoc */
  setInstanceNames(enabled: boolean): void {
    this.#instanceNames = enabled;
  }

  /** @inheritDoc */
  setSyncCidReferences(enabled: boolean): void {
    this.#syncCidReferences = enabled;
  }

  /** @inheritDoc */
  async addDelegationChain(chain: readonly Uint8Array[]): Promise<void> {
    await this.#delegations.add(chain);
  }

  /** @inheritDoc */
  delegationChainFor(
    space: MemorySpace,
    principal: string,
  ): readonly Uint8Array[] | undefined {
    return this.#delegations.chainFor(space, principal)?.map((delegation) =>
      delegation.bytes.slice()
    );
  }

  /** @inheritDoc */
  async serverFlags(): Promise<MemoryProtocolFlags | null> {
    const client = await MemoryV2Client.connect({
      transport: MemoryV2Client.loopback(this.#getServer()),
    });
    try {
      return client.serverFlags;
    } finally {
      await client.close();
    }
  }
}

export class EmulatedStorageManager extends StorageManager {
  #serverFactory: (manager: EmulatedStorageManager) => MemoryV2Server.Server;
  #server?: MemoryV2Server.Server;
  #ownsServer = true;

  static emulate(
    options: Omit<Options, "memoryHost" | "spaceHostMap">,
  ): EmulatedStorageManager {
    return new this(
      {
        ...options,
        // Placeholder: the emulated session factory is loopback and never
        // resolves a storage address against this.
        memoryHost: new URL("memory://"),
      },
      // Single-manager emulation wants prompt fan-out: a zero-delay flush
      // keeps marker delivery in the same scheduling class as the request
      // round trips that stage it (each is one turn of the event loop), so
      // awaited commits settle without wall-clock coalescing.
      //
      // The turn is the point here, not the delay. A deployed server does
      // its own work on microtasks and then the sync frame crosses a real
      // boundary before any client sees it. Fan-out that arrives inside the
      // committing caller's own microtask cascade puts a client where no
      // deployment puts it, and leaves whatever races live at that boundary
      // invisible. Zero is as short as the boundary gets; it is still a
      // boundary.
      //
      // Harnesses that share one server across managers use connectTo()
      // and pick their own cadence — "manual" for controlled-staleness
      // premises that depend on frames NOT spreading until the test says.
      //
      // The server serves this manager alone, so its posture is the naming
      // mode of the runtime the manager serves (INV-16).
      (manager) =>
        newLoopbackServer({
          subscriptionRefreshDelayMs: 0,
          namesInstances: () => manager.namesInstances,
        }),
    );
  }

  /**
   * Connect a manager to an externally owned shared server: several managers
   * on one server model several real sessions, where data written by one
   * reaches another only through an explicit per-space server
   * query/subscription. Fan-out keeps the server's own cadence (no
   * flush-on-send nudge), and the CALLER owns the server's lifecycle —
   * closing this manager does not close the shared server.
   */
  static connectTo(
    server: MemoryV2Server.Server,
    options: Omit<Options, "memoryHost" | "spaceHostMap">,
  ): EmulatedStorageManager {
    const manager = new this(
      { ...options, memoryHost: new URL("memory://") },
      () => server,
    );
    manager.#ownsServer = false;
    return manager;
  }

  protected constructor(
    options: Options,
    serverFactory: (manager: EmulatedStorageManager) => MemoryV2Server.Server,
  ) {
    // The factory asks for the server only when it opens a session or reads
    // the server's flags, both after construction, so `manager` is assigned
    // by then.
    // deno-lint-ignore prefer-const -- assigned once `this` exists
    let manager: EmulatedStorageManager;
    super(
      options,
      new EmulatedSessionFactory(() => manager.server(), options.demand),
    );
    this.#serverFactory = serverFactory;
    manager = this;
  }

  /**
   * Emulated sessions are loopback — there is no per-space host to
   * resolve, so a host hint can never take effect. Refuse honestly
   * rather than inherit an acceptance that routes nothing.
   */
  override registerSpaceHostDetailed(): SpaceHostRegistration {
    return { accepted: false, reason: "no-remote-resolution" };
  }

  /**
   * Closes this manager, and its server if it owns one. A closed server stays
   * closed, so a manager used again after this gets a new server, and with it
   * a new in-memory store.
   */
  override async close(): Promise<void> {
    await super.close();
    if (this.#server && this.#ownsServer) {
      await this.#server.close();
      this.#server = undefined;
    }
  }

  /**
   * Deletes `space` on this manager's server, as a deletion by `by` leaves
   * it (INV-15 in `docs/specs/memory-v2/09-invariants.md`): a deletion
   * tombstone naming `by` where its access list was, and every session open
   * on it revoked as deleted. The tombstone is written into the space's store
   * directly, so a space whose list names others than `by`, such as a
   * self-owned space, is deleted too. It is for a test of what follows a
   * deletion, which the emulation lets it bring about on any space.
   */
  async deleteSpace(space: MemorySpace, by: DID): Promise<void> {
    const server = this.server();
    const engine = await server.engineForSpace(space);
    const tombstone: DeletionTombstone = { deleted: { by } };
    Engine.applyCommit(engine, {
      sessionId: "emulated-deletion",
      space,
      commitClass: "system",
      commit: {
        localSeq: Engine.serverSeq(engine) + 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: aclDocId(space),
          value: { value: tombstone },
        }],
      },
    });
    server.noticeDeletedSpace(space);
  }

  protected server(): MemoryV2Server.Server {
    this.#server ??= this.#serverFactory(this);
    return this.#server;
  }
}
