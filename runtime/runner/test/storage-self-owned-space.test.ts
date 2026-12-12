/**
 * A storage manager creating a space that owns itself, over a real standalone
 * server: the access list it writes, the kind it seals, the delegation its
 * key issues to the creator before being dropped, and a session acting under
 * the space's own grant through that delegation.
 */

import { expect } from "@std/expect";

import {
  decodeDelegation,
  Identity,
  verifyDelegation,
} from "@commonfabric/identity";
import { aclDocId } from "@commonfabric/memory/acl";
import { StandaloneMemoryServer } from "@commonfabric/memory/v2/standalone";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  createStorageAddressResolver,
  RemoteSessionFactory,
  type SessionFactory,
} from "../src/storage/v2-remote-session.ts";
import { StorageManager } from "../src/storage/v2.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";

// This file runs on the real clock because it uses real WebSockets.
// Auto-advance treats a handshake in flight as idle time and jumps past the
// transport's bounds on a silent socket, so the transport dials a second
// socket beside one that was about to open, and then abandons both. The
// tests wait on round trips.
useRealClock();

const owner = await Identity.fromPassphrase("self-owned-space owner");
const other = await Identity.fromPassphrase("self-owned-space other");

/** A storage manager over a session factory a test supplies. */
class FactoryStorageManager extends StorageManager {
  static over(
    as: Identity,
    memoryHost: URL,
    factory: SessionFactory,
  ): FactoryStorageManager {
    return new FactoryStorageManager({ as, memoryHost }, factory);
  }
}

/**
 * A factory over `factory` whose sessions opened as the space's own key report
 * every commit as lost, after letting it land when `lands`, as a connection
 * dropped before the answer and a refused reconnect would.
 */
const losingGenesis = (
  factory: SessionFactory,
  lands: boolean,
): SessionFactory =>
  new Proxy(factory, {
    get(target, property) {
      if (property !== "create") {
        // Bound to the factory itself, whose private members its methods use.
        const value = Reflect.get(target, property, target);
        return typeof value === "function" ? value.bind(target) : value;
      }
      const create: SessionFactory["create"] = async (
        space,
        signer,
        ...rest
      ) => {
        const opened = await target.create(space, signer, ...rest);
        if (signer?.did() !== space) return opened;
        const transact = opened.session.transact.bind(opened.session);
        opened.session.transact = async (commit) => {
          if (lands) await transact(commit);
          throw new Error("the connection was lost");
        };
        return opened;
      };
      return create;
    },
  });

describe("storage-self-owned-space", () => {
  let server: StandaloneMemoryServer;
  let cleanups: (() => Promise<void>)[];

  beforeEach(() => {
    cleanups = [];
    server = StandaloneMemoryServer.start({
      namesInstances: namesInstancesByDefault,
      acl: { mode: "enforce" },
    });
    cleanups.push(() => server.close());
  });

  afterEach(async () => {
    for (const cleanup of cleanups.reverse()) await cleanup();
  });

  const managerAs = (as: Identity) => {
    const manager = StorageManager.open({ as, memoryHost: server.url });
    cleanups.push(() => manager.close());
    return manager;
  };

  const factoryAs = (as: Identity) => {
    const factory = new RemoteSessionFactory(
      createStorageAddressResolver(server.url),
      as,
    );
    cleanups.push(() => factory.close());
    return factory;
  };

  const aclOf = async (space: string): Promise<unknown> =>
    (await server.server.readDocument(space, aclDocId(space)))?.value;

  /** The root delegation the space's store records, or `undefined`. */
  const recordedRootOf = async (space: string): Promise<unknown> =>
    (await server.server.engineForSpace(space)).database.prepare(
      "SELECT cid FROM root_delegation",
    ).get<{ cid: string }>()?.cid;

  it("writes the space's own DID as the one owner beside the grants, seals the kind, and returns a delegation to the creator", async () => {
    const manager = managerAs(owner);
    const { space, delegation } = await manager.createSelfOwnedSpace({
      grants: { "*": "WRITE" },
      delegateTo: owner.did(),
      spaceKind: "profile",
    });
    expect(await aclOf(space)).toEqual({ "*": "WRITE", [space]: "OWNER" });
    expect(await manager.spaceKind(space)).toBe("profile");

    const decoded = await decodeDelegation(delegation);
    await verifyDelegation(decoded);
    expect(decoded.payload).toMatchObject({
      iss: space,
      aud: owner.did(),
      sub: space,
      cmd: "/memory",
      pol: [],
      exp: null,
    });
  });

  it("has the server record the delegation it returns as the space's root delegation at genesis, and an ordinary space records none", async () => {
    const manager = managerAs(owner);
    const { space, delegation } = await manager.createSelfOwnedSpace({
      delegateTo: owner.did(),
      spaceKind: "profile",
    });
    expect(await recordedRootOf(space)).toBe(
      (await decodeDelegation(delegation)).cid,
    );

    const ordinary = await manager.createSpace({ [owner.did()]: "OWNER" });
    expect(await recordedRootOf(ordinary)).toBeUndefined();
  });

  describe("a genesis whose answer is lost", () => {
    const losingManager = (lands: boolean) => {
      const factory = factoryAs(owner);
      const manager = FactoryStorageManager.over(
        owner,
        server.url,
        losingGenesis(factory, lands),
      );
      cleanups.push(() => manager.close());
      return manager;
    };

    it("returns the self-owned space it landed, with its delegation", async () => {
      const { space, delegation } = await losingManager(true)
        .createSelfOwnedSpace({
          delegateTo: owner.did(),
          spaceKind: "profile",
        });
      expect(await aclOf(space)).toEqual({ [space]: "OWNER" });
      expect(await recordedRootOf(space)).toBe(
        (await decodeDelegation(delegation)).cid,
      );
    });

    it("returns the ordinary space it landed", async () => {
      const space = await losingManager(true).createSpace({
        [owner.did()]: "OWNER",
      });
      expect(await aclOf(space)).toEqual({ [owner.did()]: "OWNER" });
    });

    it("returns the ordinary space it landed whose access list does not admit its creator", async () => {
      const space = await losingManager(true).createSpace({
        [other.did()]: "OWNER",
      });
      expect(await aclOf(space)).toEqual({ [other.did()]: "OWNER" });
    });

    it("throws the loss when the genesis did not land", async () => {
      await expect(
        losingManager(false).createSelfOwnedSpace({ delegateTo: owner.did() }),
      ).rejects.toThrow("the connection was lost");
      await expect(
        losingManager(false).createSpace({ [owner.did()]: "OWNER" }),
      ).rejects.toThrow("the connection was lost");
      await expect(
        losingManager(false).createSpace({ [other.did()]: "OWNER" }),
      ).rejects.toThrow("the connection was lost");
    });
  });

  it("reports what the server knows of a space's key to a delegating principal: retired for a profile, a person's for a Home, active for a space with no history", async () => {
    const delegating = StandaloneMemoryServer.start({
      namesInstances: namesInstancesByDefault,
      acl: { mode: "enforce", delegatingDids: [owner.did()] },
    });
    cleanups.push(() => delegating.close());
    const manager = StorageManager.open({
      as: owner,
      memoryHost: delegating.url,
    });
    cleanups.push(() => manager.close());

    const { space } = await manager.createSelfOwnedSpace({
      delegateTo: owner.did(),
      spaceKind: "profile",
    });
    expect(await manager.spaceKeyStanding(space)).toBe("retired");

    // A Home, born on its first open with its user as owner.
    const user = await Identity.generate();
    const home = StorageManager.open({ as: user, memoryHost: delegating.url });
    cleanups.push(() => home.close());
    expect((await home.open(user.did()).sync(`of:${user.did()}`)).error)
      .toBeUndefined();
    expect(await manager.spaceKeyStanding(user.did())).toBe("person");

    expect(
      await manager.spaceKeyStanding((await Identity.generate()).did()),
    ).toBe("active");

    // A principal the server does not answer learns that it was not told,
    // refused the space or admitted to it.
    const stranger = StorageManager.open({
      as: other,
      memoryHost: delegating.url,
    });
    cleanups.push(() => stranger.close());
    await expect(stranger.spaceKeyStanding(space)).rejects.toThrow(
      "lacks READ",
    );
    const open = await manager.createSpace({
      [owner.did()]: "OWNER",
      "*": "READ",
    });
    await expect(stranger.spaceKeyStanding(open)).rejects.toThrow(
      "says nothing of its key",
    );
  });

  it("throws a failure to ask about a space's key other than the server's refusal", async () => {
    const failing = new Proxy(factoryAs(owner), {
      get(target, property) {
        if (property !== "create") {
          const value = Reflect.get(target, property, target);
          return typeof value === "function" ? value.bind(target) : value;
        }
        const create: SessionFactory["create"] = () =>
          Promise.reject(new Error("the connection was lost"));
        return create;
      },
    });
    const manager = FactoryStorageManager.over(owner, server.url, failing);
    cleanups.push(() => manager.close());

    await expect(
      manager.spaceKeyStanding((await Identity.generate()).did()),
    ).rejects.toThrow("the connection was lost");
  });

  it("throws for grants that make another principal OWNER, and creates nothing", async () => {
    const manager = managerAs(owner);
    await expect(
      manager.createSelfOwnedSpace({
        grants: { [other.did()]: "OWNER" },
        delegateTo: owner.did(),
      }),
    ).rejects.toThrow("grants OWNER to nobody else");
  });

  it("throws on a host that admits no proof chain, and creates nothing there", async () => {
    const refusing = StandaloneMemoryServer.start({
      namesInstances: namesInstancesByDefault,
      acl: { mode: "enforce", delegations: false },
    });
    cleanups.push(() => refusing.close());
    const manager = StorageManager.open({
      as: owner,
      memoryHost: refusing.url,
    });
    cleanups.push(() => manager.close());
    await expect(manager.createSelfOwnedSpace({ delegateTo: owner.did() }))
      .rejects.toThrow("does not admit a session.open proof chain");
  });

  it("lets a session holding the delegation act as the space's OWNER, where one holding nothing is refused", async () => {
    const { space, delegation } = await managerAs(owner).createSelfOwnedSpace({
      delegateTo: owner.did(),
    });

    // The key's own grant is nothing: the access list names the space alone.
    const bare = factoryAs(owner);
    await expect(bare.create(space)).rejects.toThrow("lacks READ");

    // Holding the delegation, the same key replaces the access list, which
    // only an OWNER may do.
    const holding = factoryAs(owner);
    await holding.addDelegationChain([delegation]);
    const { client, session } = await holding.create(space);
    cleanups.push(() => client.close());
    const replaced = await session.transact({
      localSeq: 1,
      reads: { confirmed: [], pending: [] },
      operations: [{
        op: "set",
        id: aclDocId(space),
        value: { value: { [space]: "OWNER", [other.did()]: "READ" } },
      }],
    });
    expect(replaced.seq).toBeGreaterThan(0);
    expect(await aclOf(space)).toEqual({
      [space]: "OWNER",
      [other.did()]: "READ",
    });
  });
});
