/**
 * Recording the root delegations of spaces that own themselves from the
 * records the stores hold, over real standalone servers on store directories:
 * what a run records, what it leaves alone, and what a server then admits.
 */

import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { type DIDKey, Identity, issueDelegation } from "@commonfabric/identity";
import { aclDocId } from "@commonfabric/memory/acl";
import type { MemorySpace } from "@commonfabric/memory/interface";
import { toDocumentPath } from "@commonfabric/memory/v2";
import { backfillRootDelegations } from "@commonfabric/memory/v2/root-delegation-backfill";
import { StandaloneMemoryServer } from "@commonfabric/memory/v2/standalone";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { delegationRecordId } from "../src/runtime.ts";
import {
  createStorageAddressResolver,
  RemoteSessionFactory,
} from "../src/storage/v2-remote-session.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";

// Real WebSockets, so the real clock; see storage-self-owned-space.test.ts.
useRealClock();

const owner = await Identity.fromPassphrase("root-delegation-backfill owner");

describe("root-delegation-backfill", () => {
  let directories: string[];
  let cleanups: (() => Promise<void>)[];

  beforeEach(() => {
    directories = [];
    cleanups = [];
  });

  afterEach(async () => {
    for (const cleanup of cleanups.reverse()) await cleanup();
    for (const directory of directories) {
      await Deno.remove(directory, { recursive: true });
    }
  });

  const newStore = async (): Promise<URL> => {
    const directory = await Deno.makeTempDir({ prefix: "root-backfill-" });
    directories.push(directory);
    return toFileUrl(`${directory}/`);
  };

  const serve = (store: URL) => {
    const server = StandaloneMemoryServer.start({
      namesInstances: namesInstancesByDefault,
      acl: { mode: "enforce" },
      store,
    });
    cleanups.push(() => server.close());
    return server;
  };

  /** Commits `space`'s genesis on `server` as `key`, with `acl` and `kind`. */
  const genesis = async (
    server: StandaloneMemoryServer,
    key: Identity,
    acl: Record<string, "READ" | "WRITE" | "OWNER">,
    kind?: string,
  ) => {
    const space = key.did();
    const declared = kind === undefined ? {} : { spaceKind: kind };
    const factory = new RemoteSessionFactory(
      createStorageAddressResolver(server.url),
      key,
    );
    try {
      const { client, session } = await factory.create(space, key, declared);
      try {
        await session.transact({
          ...declared,
          localSeq: 1,
          reads: {
            confirmed: [{
              id: aclDocId(space),
              path: toDocumentPath([]),
              seq: 0,
            }],
            pending: [],
          },
          operations: [{
            op: "set",
            id: aclDocId(space),
            value: { value: acl },
          }],
        });
      } finally {
        await client.close();
      }
    } finally {
      await factory.close();
    }
  };

  /**
   * Creates a profile on `server` as one was created before its genesis
   * could name its root delegation, and returns its DID and key.
   */
  const legacyProfile = async (server: StandaloneMemoryServer) => {
    const key = await Identity.generate();
    const space = key.did();
    await genesis(server, key, { [space]: "OWNER", "*": "WRITE" }, "profile");
    return { key, space };
  };

  const toOwner = (key: Identity, space: DIDKey) =>
    issueDelegation(key, {
      aud: owner.did(),
      sub: space,
      cmd: "/memory",
      pol: [],
    });

  /**
   * Records `delegations` over `space` in the owner's Home, as its creator
   * does, making the Home first.
   */
  const record = async (
    server: StandaloneMemoryServer,
    space: MemorySpace,
    delegations: Uint8Array[],
  ) => {
    await genesis(server, owner, { [owner.did()]: "OWNER" });
    await server.server.writeDocument(owner.did(), delegationRecordId(space), {
      delegations: delegations.map((bytes) => new FabricBytes(bytes)),
    });
  };

  /** Whether `owner`, presenting `chain`, may open `space` on `server`. */
  const opens = async (
    server: StandaloneMemoryServer,
    space: MemorySpace,
    chain: Uint8Array[],
  ): Promise<boolean> => {
    const factory = new RemoteSessionFactory(
      createStorageAddressResolver(server.url),
      owner,
    );
    try {
      await factory.addDelegationChain(chain);
      const { client } = await factory.create(space);
      await client.close();
      return true;
    } catch {
      return false;
    } finally {
      await factory.close();
    }
  };

  it("records a profile's root from its creator's record, after which a second delegation from its key is refused", async () => {
    const store = await newStore();
    const first = serve(store);
    const { key, space } = await legacyProfile(first);
    const root = await toOwner(key, space);
    // The owner's own delegation onward over the profile is no root.
    const onward = await issueDelegation(owner, {
      aud: (await Identity.generate()).did(),
      sub: space,
      cmd: "/memory",
      pol: [],
    });
    await record(first, space, [root.bytes, onward.bytes]);
    await first.close();

    const result = await backfillRootDelegations({
      stores: [store],
      recordId: delegationRecordId,
      beforeCutOver: true,
    });
    expect(result).toMatchObject({
      recorded: [{ space, cid: root.cid }],
      missing: [],
      ambiguous: [],
    });
    expect(
      (await backfillRootDelegations({
        stores: [store],
        recordId: delegationRecordId,
        beforeCutOver: true,
      })).recorded,
      "a space recording a root keeps it",
    ).toEqual([]);

    const second = serve(store);
    expect(await opens(second, space, [(await toOwner(key, space)).bytes]))
      .toBe(false);
    expect(await opens(second, space, [root.bytes])).toBe(true);
  });

  it("throws, recording nothing, for a run not told the deployment is before cut-over", async () => {
    const store = await newStore();
    const server = serve(store);
    const { key, space } = await legacyProfile(server);
    const root = await toOwner(key, space);
    await record(server, space, [root.bytes]);
    await server.close();

    await expect(backfillRootDelegations({
      stores: [store],
      recordId: delegationRecordId,
      beforeCutOver: false,
    })).rejects.toThrow("only before cut-over");
    expect(
      (await backfillRootDelegations({
        stores: [store],
        recordId: delegationRecordId,
        beforeCutOver: true,
      })).recorded,
      "the refused run recorded nothing",
    ).toEqual([{ space, cid: root.cid }]);
  });

  it("leaves a Home alone, its key its user's, though a delegation its key issued over it is stored where a record is read", async () => {
    const store = await newStore();
    const first = serve(store);
    const user = await Identity.generate();
    await genesis(first, user, { [user.did()]: "OWNER" });
    // The user shares their Home; the holder writes what it was given where
    // a creator's record of the Home would be.
    const shared = await issueDelegation(user, {
      aud: owner.did(),
      sub: user.did(),
      cmd: "/memory",
      pol: [],
    });
    await record(first, user.did(), [shared.bytes]);
    await first.close();

    expect(
      await backfillRootDelegations({
        stores: [store],
        recordId: delegationRecordId,
        beforeCutOver: true,
        lookFor: [user.did()],
      }),
    ).toMatchObject({ recorded: [], missing: [], ambiguous: [] });
    const second = serve(store);
    expect(await second.server.spaceKeyRetired(user.did())).toBe(false);
  });

  it("records nothing for a space whose key issued two delegations over it, and reports it", async () => {
    const store = await newStore();
    const server = serve(store);
    const { key, space } = await legacyProfile(server);
    await record(server, space, [
      (await toOwner(key, space)).bytes,
      (await toOwner(key, space)).bytes,
    ]);
    await server.close();

    expect(
      await backfillRootDelegations({
        stores: [store],
        recordId: delegationRecordId,
        beforeCutOver: true,
      }),
    ).toMatchObject({ recorded: [], missing: [], ambiguous: [space] });
  });

  it("records nothing for a space whose record holds no delegation its own key issued", async () => {
    const store = await newStore();
    const server = serve(store);
    const { space } = await legacyProfile(server);
    const notTheKey = await issueDelegation(owner, {
      aud: owner.did(),
      sub: space,
      cmd: "/memory",
      pol: [],
    });
    await record(server, space, [notTheKey.bytes]);
    await server.close();

    expect(
      await backfillRootDelegations({
        stores: [store],
        recordId: delegationRecordId,
        beforeCutOver: true,
      }),
    ).toMatchObject({ recorded: [], missing: [space], found: [] });
  });

  it("records a root found in another server's stores from what a run there found", async () => {
    const profiles = await newStore();
    const homes = await newStore();
    const profileServer = serve(profiles);
    const { key, space } = await legacyProfile(profileServer);
    await profileServer.close();
    const homeServer = serve(homes);
    const root = await toOwner(key, space);
    await record(homeServer, space, [root.bytes]);
    await homeServer.close();

    // The profile's server holds no record of it.
    expect(
      (await backfillRootDelegations({
        stores: [profiles],
        recordId: delegationRecordId,
        beforeCutOver: true,
      })).missing,
    ).toEqual([space]);
    // The record's server holds no profile to record it in.
    const found = await backfillRootDelegations({
      stores: [homes],
      recordId: delegationRecordId,
      beforeCutOver: true,
      lookFor: [space],
    });
    expect(found.recorded).toEqual([]);
    expect(found.found).toEqual([root.bytes]);
    expect(
      (await backfillRootDelegations({
        stores: [profiles],
        recordId: delegationRecordId,
        beforeCutOver: true,
        roots: found.found,
      })).recorded,
    ).toEqual([{ space, cid: root.cid }]);
  });
});
