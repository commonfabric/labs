/**
 * The serving runtime's loopback storage plane (serving-loop.md §1 plane
 * (a)): a StorageManager whose home-space session connects to the memory
 * server, in process or over transports that reach it on the thread that
 * holds it, as the only commit path the loop's runtime uses, with the same
 * signed `session.open` production clients present. With a route
 * (`serving-loop.md` §2), every other space's session dials that
 * space's owner the same way, so a foreign read is a session with the owner,
 * which wakes it on every commit there. No parallel auth scheme: the
 * session's principal is the service identity, verified by whatever
 * `authorizeSessionOpen` the host process configured, which is what makes
 * the read-row admission (protocol.md §2) meaningful in production.
 */

import type { MemorySpace, Signer } from "@commonfabric/memory/interface";
import type { SessionDescriptor } from "@commonfabric/memory/v2";
import * as MemoryClient from "@commonfabric/memory/v2/client";
import {
  type ClientBuild,
  type ClientInfo,
  createClientInfo,
} from "@commonfabric/memory/v2/client-info";
import { namesInstancesByDefault } from "../builder/instance-name.ts";
import type { LoopbackMemoryServer } from "./host-memory-server.ts";
import {
  normalizeSpaceHost,
  type SpaceHostRegistration,
} from "../space-host.ts";
import {
  type Options,
  type SessionFactory,
  StorageManager,
} from "../storage/v2.ts";
import {
  createSignedSessionOpenAuth,
  MEMORY_FIRST_HANDSHAKE_ATTEMPTS,
  storageAddressForHost,
  toSpaceWebSocketAddress,
  WebSocketTransport,
} from "../storage/v2-remote-session.ts";
import type { RouteOptions } from "./routed-plane.ts";
import { runInServingContext } from "./serving-context.ts";
import type { OwnerSpaceHosts } from "./owner-space-hosts.ts";

/**
 * Where a loopback session connects: the memory server reached in-process,
 * or a factory of transports that reach it another way, such as a port to
 * the thread that holds it.
 */
export type LoopbackPlane =
  | LoopbackMemoryServer
  | { createTransport(): MemoryClient.Transport };

/**
 * The options of a loopback storage manager: a storage manager's, and the
 * deployment's route to each space's owner
 * (`serving-loop.md` §2), over which every session but the home
 * space's (`servingHomeSpace`) reaches its space's owner instead of the
 * plane: the sessions of the spaces the runtime reads across, and a session
 * signed by a key other than the manager's own, the genesis of a space the
 * serving runtime creates signed by that space's key. A manager with a
 * route and no home space routes every session. A space the served space's
 * owner's own toolshed hosts (`installOwnerSpaceHosts()`) is read there
 * instead of through the route, and a space `spaceHostMap` seeds is read at
 * the host it names, in an ordinary session signed by the manager's own key
 * (serving-loop.md §2, "A space at a host the launch names").
 */
export type LoopbackOptions = Omit<Options, "memoryHost"> & {
  route?: Pick<RouteOptions, "createTransport">;

  /**
   * A transport to the toolshed at `address` that hosts `space`, for a space
   * the served space's owner's own toolshed hosts
   * (`installOwnerSpaceHosts()`), or for a space `spaceHostMap` seeds.
   * Absent, a WebSocket to that host's memory endpoint, which is what a
   * deployment dials.
   */
  spaceHostTransport?: SpaceHostTransport;
};

/** A transport to the toolshed at `address`, for its session on `space`. */
export type SpaceHostTransport = (
  address: URL,
  space: MemorySpace,
) => MemoryClient.Transport;

/** The WebSocket to the memory endpoint of the toolshed at `address`. */
const webSocketSpaceHostTransport: SpaceHostTransport = (address, space) =>
  new WebSocketTransport(
    toSpaceWebSocketAddress(storageAddressForHost(address), space),
  );

/**
 * `inner` with its receiver wrapped by `wrapReceiver`, every other member
 * delegated. A transport is a class instance as often as a plain object,
 * and a spread of one keeps no method of its class, so each member is
 * named here, and `executor-loopback-storage.test.ts` holds the list to the type's
 * members: a member the type gains and this leaves out is a member every
 * loopback session loses. An optional member `inner` lacks is absent here
 * too, since the client reads a member's presence as a capability.
 */
export function delegatingTransport(
  inner: MemoryClient.Transport,
  wrapReceiver: (
    next: (payload: string) => void,
  ) => (payload: string) => void,
): MemoryClient.Transport {
  return {
    ...(inner.supportsMessageCompression === undefined ? {} : {
      supportsMessageCompression: inner.supportsMessageCompression,
    }),
    ...(inner.supportsRouterStreaming === undefined ? {} : {
      supportsRouterStreaming: inner.supportsRouterStreaming,
    }),
    ...(inner.messageLimits === undefined
      ? {}
      : { messageLimits: inner.messageLimits }),
    send: (payload) => inner.send(payload),
    close: () => inner.close(),
    ...(inner.reset === undefined ? {} : { reset: () => inner.reset!() }),
    setReceiver: (next) => inner.setReceiver(wrapReceiver(next)),
    ...(inner.setCloseReceiver === undefined ? {} : {
      setCloseReceiver: (receiver: (error?: Error) => void) =>
        inner.setCloseReceiver!(receiver),
    }),
    ...(inner.setMessageCompressionEnabled === undefined ? {} : {
      setMessageCompressionEnabled: (enabled: boolean) =>
        inner.setMessageCompressionEnabled!(enabled),
    }),
    ...(inner.setRoutedMessagesEnabled === undefined ? {} : {
      setRoutedMessagesEnabled: (
        ...args: Parameters<
          NonNullable<MemoryClient.Transport["setRoutedMessagesEnabled"]>
        >
      ) => inner.setRoutedMessagesEnabled!(...args),
    }),
    ...(inner.delivered === undefined
      ? {}
      : { delivered: () => inner.delivered!() }),
  };
}

class LoopbackSessionFactory implements SessionFactory {
  readonly supportsAclBootstrap = true;

  readonly #plane: LoopbackPlane;
  readonly #route: Pick<RouteOptions, "createTransport"> | undefined;
  readonly #spaceHostTransport: SpaceHostTransport;

  /** The space the manager serves, whose session stays on the plane. */
  readonly #home: MemorySpace | undefined;

  /** The host each space `spaceHostMap` seeds is read at. */
  readonly #seeded: ReadonlyMap<string, URL>;

  /** The manager's own signer, which every session but a genesis is signed by. */
  readonly #as: Signer;

  /**
   * The spaces the served space's owner's own toolshed hosts, once installed (`LoopbackStorageManager.installOwnerSpaceHosts`).
   */
  #ownerHosts: OwnerSpaceHosts | undefined;

  /** Every space this factory has opened a session in. */
  readonly #opened = new Set<MemorySpace>();

  readonly #onServerFrame?: (frame: string) => void;
  readonly #clientInfo: Readonly<ClientInfo>;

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

  constructor(
    plane: LoopbackPlane,
    route: Pick<RouteOptions, "createTransport"> | undefined,
    home: MemorySpace | undefined,
    as: Signer,
    onServerFrame?: (frame: string) => void,
    clientBuild?: ClientBuild,
    spaceHostTransport: SpaceHostTransport = webSocketSpaceHostTransport,
    spaceHostMap: Readonly<Record<string, string>> = {},
  ) {
    this.#seeded = new Map(
      Object.entries(spaceHostMap).map((
        [space, host],
      ) => [space, normalizeSpaceHost(host)]),
    );
    this.#plane = plane;
    this.#route = route;
    this.#spaceHostTransport = spaceHostTransport;
    this.#home = home;
    this.#as = as;
    this.#onServerFrame = onServerFrame;
    this.#clientInfo = createClientInfo(clientBuild);
  }

  /**
   * Installs the hosts that sessions opened from now on dial. A space the
   * factory has already opened a session in stays where that session reads
   * it, so a host for one is refused: a runtime kept from an earlier tenure
   * read it under that tenure's site table, through the route.
   */
  installOwnerSpaceHosts(hosts: OwnerSpaceHosts): void {
    for (const space of hosts.keys()) {
      if (space !== this.#home && this.#opened.has(space as MemorySpace)) {
        throw new Error(
          `space ${space} was opened before its owner's site table placed ` +
            "it on their own toolshed",
        );
      }
    }
    this.#ownerHosts = hosts;
  }

  /**
   * Where a session on `space` reads it, for a space not reached through the
   * route or the plane: the host `spaceHostMap` seeds it at, with no
   * audience to hold that host to, since the session there is an ordinary
   * one (serving-loop.md §2, "A space at a host the launch names"); else
   * where its owner's own toolshed hosts it (serving-loop.md §2, "A space
   * hosted by the owner's own toolshed"). `undefined` for any other space
   * and for the served space itself.
   */
  #hostFor(
    space: MemorySpace,
  ): { address: URL; audience?: string } | undefined {
    if (space === this.#home) return undefined;
    const seeded = this.#seeded.get(space);
    return seeded !== undefined
      ? { address: seeded }
      : this.#ownerHosts?.get(space);
  }

  /**
   * The route a session on `space` signed by `signer` takes to the space's
   * owner, if any: with a route, every session but the home space's own,
   * signed by the manager's own key, is routed.
   */
  #routeFor(
    space: MemorySpace,
    signer: Signer,
  ): Pick<RouteOptions, "createTransport"> | undefined {
    if (this.#route === undefined) return undefined;
    return space === this.#home && signer.did() === this.#as.did()
      ? undefined
      : this.#route;
  }

  /**
   * The transport of a session on `space` signed by `signer`: the owner's
   * own toolshed's at `host`, for a space it hosts; otherwise the route's to
   * the space's owner where `#routeFor` routes it, and the plane's where it
   * does not.
   * Each server frame is taken in the serving context and reported AFTER
   * the session has taken it.
   */
  #transport(
    space: MemorySpace,
    signer: Signer,
    host: URL | undefined,
  ): MemoryClient.Transport {
    const route = this.#routeFor(space, signer);
    const inner = host !== undefined
      ? this.#spaceHostTransport(host, space)
      : route !== undefined
      ? route.createTransport(space)
      : "createTransport" in this.#plane
      ? this.#plane.createTransport()
      : MemoryClient.loopback(this.#plane);
    const report = this.#onServerFrame;
    return delegatingTransport(
      inner,
      (next) => (payload) =>
        runInServingContext(true, () => {
          next(payload);
          report?.(payload);
        }),
    );
  }

  /** @inheritDoc */
  setInstanceNames(enabled: boolean): void {
    this.#instanceNames = enabled;
  }

  /** @inheritDoc */
  setSyncCidReferences(enabled: boolean): void {
    this.#syncCidReferences = enabled;
  }

  async create(
    space: MemorySpace,
    signer: Signer,
    mountOptions: MemoryClient.MountOptions = {},
    signal?: AbortSignal,
  ) {
    // A routed session dials the owner over the network, with the handshake
    // attempts the routed plane gives its own sessions; a session at an
    // owner's own toolshed, or at a host the launch names, dials it once, so
    // one that cannot be reached fails the open with its reason. `signal`
    // aborts once the provider has no more use for the session, which ends
    // the dial.
    const host = this.#hostFor(space);
    this.#opened.add(space);
    const client = await MemoryClient.connect({
      transport: this.#transport(space, signer, host?.address),
      signal,
      client: this.#clientInfo,
      instanceNames: this.#instanceNames,
      syncCidReferences: this.#syncCidReferences,
      ...(host !== undefined || this.#routeFor(space, signer) === undefined
        ? {}
        : { firstHandshakeAttempts: MEMORY_FIRST_HANDSHAKE_ATTEMPTS }),
    });
    // Until this returns, nothing else holds the client, so an abort closes
    // it here. That ends whatever the mount is waiting on while its owner
    // cannot be reached: its turn to be sent, or, once the owner answered it
    // on a connection that then dropped, the restore of its session.
    const closeForAbort = (): void => {
      void client.close().catch(() => {});
    };
    signal?.addEventListener("abort", closeForAbort, { once: true });
    try {
      // A signal that has aborted by now is refused by the mount as it
      // starts, and the failure below closes the client.
      const session = await client.mount(
        space,
        mountOptions,
        (
          targetSpace: string,
          descriptor: SessionDescriptor,
          context: MemoryClient.SessionOpenAuthContext,
        ) => {
          if (
            host?.audience !== undefined && context.audience !== host.audience
          ) {
            throw new Error(
              `space ${space}: the toolshed at ${host.address.origin} ` +
                `answers as ${context.audience}, not as the space's ` +
                `recorded owner ${host.audience}`,
            );
          }
          return createSignedSessionOpenAuth(
            signer,
            targetSpace as MemorySpace,
            descriptor,
            context,
          );
        },
        signal,
      );
      return { client, session };
    } catch (error) {
      // A failed mount must not leak the in-process connection (repeated
      // auth/transient failures would accumulate server-side sessions) —
      // the same close-before-rethrow RemoteSessionFactory.create does.
      await client.close().catch(() => {});
      throw error;
    } finally {
      signal?.removeEventListener("abort", closeForAbort);
    }
  }
}

/**
 * The SpaceServer's storage manager: in-process transport, signed
 * session-open, the service identity as `as`. One manager per serving
 * runtime (per space activation) — the ExecutorHost's runtime factory
 * constructs and disposes it with the runtime.
 */
export class LoopbackStorageManager extends StorageManager {
  /** The factory of this manager's sessions. */
  #sessions: LoopbackSessionFactory | undefined;

  static connect(
    plane: LoopbackPlane,
    options: LoopbackOptions,
    /** DIAGNOSTIC (tests): each frame the server sends to this manager's
     * sessions, reported once the session has taken it. A session's own
     * termination arrives this way and nothing else reports it, so a test
     * that has to act after one waits on this. */
    onServerFrame?: (frame: string) => void,
  ): LoopbackStorageManager {
    const { route, spaceHostTransport, ...rest } = options;
    const sessions = new LoopbackSessionFactory(
      plane,
      route,
      rest.servingHomeSpace,
      rest.as,
      onServerFrame,
      rest.clientBuild,
      spaceHostTransport,
      rest.spaceHostMap,
    );
    const manager = new LoopbackStorageManager(
      {
        ...rest,
        // Placeholder: the loopback session factory never resolves a
        // storage address against this.
        memoryHost: new URL("memory://loopback"),
      },
      sessions,
    );
    manager.#sessions = sessions;
    return manager;
  }

  /**
   * Installs the spaces the served space's owner's own toolshed hosts: each
   * session opened from then on in one of them reads it there
   * (`readOwnerSpaceHosts()`). Installed before the serving runtime reads any
   * space but its own and its owner's home.
   */
  installOwnerSpaceHosts(hosts: OwnerSpaceHosts): void {
    this.#sessions?.installOwnerSpaceHosts(hosts);
  }

  /**
   * A host registered while the runtime runs, such as a site-table hint,
   * can never take effect: but for a space `spaceHostMap` seeded at a host
   * when the manager was made, or one its owner's own toolshed hosts, a
   * session here is in-process, with no per-space host to resolve. Refuse
   * honestly (as the emulated loopback manager does) rather than accept a
   * registration that resets the provisional replica while every new
   * session to the space still uses the same server as before.
   */
  override registerSpaceHostDetailed(): SpaceHostRegistration {
    return { accepted: false, reason: "no-remote-resolution" };
  }
}
