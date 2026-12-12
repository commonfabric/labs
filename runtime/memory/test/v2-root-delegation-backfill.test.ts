import { expect } from "@std/expect";
import { dirname, fromFileUrl, toFileUrl } from "@std/path";

import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { type DIDKey, Identity, issueDelegation } from "@commonfabric/identity";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { MemorySpace } from "../interface.ts";
import {
  applyCommit,
  close,
  open,
  recordedRootDelegation,
  recordRootDelegation,
} from "../v2/engine.ts";
import { backfillRootDelegations } from "../v2/root-delegation-backfill.ts";
import {
  resolveMemoryEngineStoreRootUrl,
  resolveSpaceStoreUrl,
} from "../v2/storage-path.ts";

/** The id under which every space records the delegations it holds over
 * `space`, as the runtime's record does. */
const recordId = (space: MemorySpace): string => `of:delegations:${space}`;

describe("root-delegation-backfill", () => {
  let directory: string;
  let store: URL;

  beforeEach(async () => {
    directory = await Deno.makeTempDir({ prefix: "root-backfill-unit-" });
    store = resolveMemoryEngineStoreRootUrl(toFileUrl(`${directory}/`));
  });

  afterEach(async () => {
    await Deno.remove(directory, { recursive: true });
  });

  /** Opens `space`'s store, making it, and runs `use` on it. */
  const withStore = async <T>(
    space: string,
    use: (engine: Awaited<ReturnType<typeof open>>) => T,
  ): Promise<T> => {
    const url = resolveSpaceStoreUrl(store, space as MemorySpace);
    await Deno.mkdir(dirname(fromFileUrl(url)), { recursive: true });
    const engine = await open({ url });
    try {
      return use(engine);
    } finally {
      close(engine);
    }
  };

  /** Commits `space`'s first commit: an access list making the space its own
   * OWNER, and `kind` when one is given. */
  const genesis = (space: string, kind?: string) =>
    withStore(space, (engine) =>
      applyCommit(engine, {
        sessionId: "s:genesis",
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          ...(kind === undefined ? {} : { spaceKind: kind }),
          operations: [{
            op: "set",
            id: `of:${space}`,
            value: { value: { [space]: "OWNER" } },
          }],
        },
      } as never));

  /** Writes `delegations` into `holder`'s record of what it holds over
   * `space`. */
  const record = (
    holder: string,
    space: MemorySpace,
    delegations: Uint8Array[],
  ) =>
    withStore(holder, (engine) =>
      applyCommit(engine, {
        sessionId: "s:record",
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: recordId(space),
            value: {
              value: {
                delegations: delegations.map((bytes) => new FabricBytes(bytes)),
              },
            },
          }],
        },
      } as never));

  const rootOf = (space: string) => withStore(space, recordedRootDelegation);

  /** A root delegation `key` issues over its own space to `aud`. */
  const root = (key: Identity, aud: DIDKey, exp?: number) =>
    issueDelegation(key, {
      aud,
      sub: key.did(),
      cmd: "/memory",
      pol: [],
      ...(exp === undefined ? {} : { exp }),
    });

  const run = (
    options: Partial<Parameters<typeof backfillRootDelegations>[0]> = {},
  ) =>
    backfillRootDelegations({
      stores: [store],
      recordId,
      beforeCutOver: true,
      ...options,
    });

  it("records the root of a space that declares a kind from the record another space holds, and keeps it", async () => {
    const key = await Identity.generate();
    const creator = await Identity.generate();
    const space = key.did();
    await genesis(space, "profile");
    const delegation = await root(key, creator.did());
    await record(creator.did(), space, [delegation.bytes]);

    expect(await run()).toMatchObject({
      recorded: [{ space, cid: delegation.cid }],
      missing: [],
      ambiguous: [],
    });
    expect(await rootOf(space)).toBe(delegation.cid);
    expect((await run()).recorded, "a recorded root is not recorded again")
      .toEqual([]);
  });

  it("leaves a space that declares no kind alone, though its record holds a delegation its key issued", async () => {
    const user = await Identity.generate();
    const holder = await Identity.generate();
    await genesis(user.did());
    await record(holder.did(), user.did(), [
      (await root(user, holder.did())).bytes,
    ]);

    expect(await run({ lookFor: [user.did()] })).toMatchObject({
      recorded: [],
      missing: [],
      ambiguous: [],
    });
    expect(await rootOf(user.did())).toBeUndefined();
  });

  it("records nothing for a space whose key issued two root delegations, and reports it", async () => {
    const key = await Identity.generate();
    const creator = await Identity.generate();
    await genesis(key.did(), "profile");
    await record(creator.did(), key.did(), [
      (await root(key, creator.did())).bytes,
      (await root(key, creator.did())).bytes,
    ]);

    expect(await run()).toMatchObject({
      recorded: [],
      ambiguous: [key.did()],
    });
    expect(await rootOf(key.did())).toBeUndefined();
  });

  it("reports as missing a space whose record holds only delegations that are not its root", async () => {
    const key = await Identity.generate();
    const creator = await Identity.generate();
    const space = key.did();
    await genesis(space, "profile");
    const onward = await issueDelegation(creator, {
      aud: (await Identity.generate()).did(),
      sub: space,
      cmd: "/memory",
      pol: [],
    });
    const expiring = await root(
      key,
      creator.did(),
      Math.floor(Date.now() / 1000) + 3_600,
    );
    await record(creator.did(), space, [
      onward.bytes,
      expiring.bytes,
      new Uint8Array([1, 2, 3]),
    ]);

    expect(await run()).toMatchObject({ recorded: [], missing: [space] });
    expect(await rootOf(space)).toBeUndefined();
  });

  it("records a root another run found, and reports the root of a space it was asked to look for", async () => {
    const held = await Identity.generate();
    const elsewhere = await Identity.generate();
    const creator = await Identity.generate();
    await genesis(held.did(), "profile");
    const heldRoot = await root(held, creator.did());
    const elsewhereRoot = await root(elsewhere, creator.did());
    await record(creator.did(), elsewhere.did(), [elsewhereRoot.bytes]);

    const result = await run({
      roots: [heldRoot.bytes],
      lookFor: [elsewhere.did()],
    });
    expect(result.recorded).toEqual([{
      space: held.did(),
      cid: heldRoot.cid,
    }]);
    expect(result.found).toHaveLength(2);
    expect(await rootOf(held.did())).toBe(heldRoot.cid);
  });

  it("keeps the root a space already records", async () => {
    const key = await Identity.generate();
    const creator = await Identity.generate();
    const space = key.did();
    await genesis(space, "profile");
    await withStore(space, (engine) => recordRootDelegation(engine, "bafy"));
    await record(creator.did(), space, [
      (await root(key, creator.did())).bytes,
    ]);

    expect((await run()).recorded).toEqual([]);
    expect(await rootOf(space)).toBe("bafy");
  });

  it("throws, recording nothing, for a run not told the deployment is before cut-over", async () => {
    const key = await Identity.generate();
    const creator = await Identity.generate();
    await genesis(key.did(), "profile");
    await record(creator.did(), key.did(), [
      (await root(key, creator.did())).bytes,
    ]);

    await expect(run({ beforeCutOver: false })).rejects.toThrow(
      "only before cut-over",
    );
    expect(await rootOf(key.did())).toBeUndefined();
  });
});
