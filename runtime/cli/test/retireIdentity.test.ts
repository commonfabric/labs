import { expect } from "@std/expect";
import { join } from "@std/path";

import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import {
  createSession,
  Identity,
  legacySpaceDid,
} from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import type { MemorySpace } from "@commonfabric/memory/interface";
import type { Server } from "@commonfabric/memory/v2/server";
import { PiecesController } from "@commonfabric/piece/ops";
import { ACLManager, Runtime } from "@commonfabric/runner";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { delegationsCause } from "../../runner/src/runtime.ts";
import { type RetiredSpace, retireIdentity } from "../lib/retire.ts";
import { throwOnSpaceAuthorizationError } from "../lib/utils.ts";
import { resetWriteReceipts } from "../lib/write-receipt.ts";

const alice = await Identity.fromPassphrase("cli retire identity alice", {
  implementation: "noble",
});
const bob = await Identity.fromPassphrase("cli retire identity bob");

describe("retireIdentity()", () => {
  let server: Server;
  let keyDir: string;
  let aliceKey: string;
  let cleanups: (() => Promise<void>)[];

  beforeEach(async () => {
    server = newLoopbackServer({
      aclMode: "enforce",
      subscriptionRefreshDelayMs: 0,
    });
    keyDir = await Deno.makeTempDir();
    aliceKey = join(keyDir, "alice.key");
    await Deno.writeFile(aliceKey, alice.toKeyFile());
    cleanups = [];
    resetWriteReceipts();
  });

  afterEach(async () => {
    for (const cleanup of cleanups.reverse()) await cleanup();
    await server.close();
    await Deno.remove(keyDir, { recursive: true });
  });

  /** Returns a runtime acting as `user` over the server. */
  function runtimeAs(user: Identity): Runtime {
    const storageManager = EmulatedStorageManager.connectTo(server, {
      as: user,
    });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
    });
    cleanups.push(async () => {
      await runtime.dispose();
      await storageManager.close();
    });
    return runtime;
  }

  /** A space that owns itself, with the delegation its key issued. */
  type SelfOwned = { space: MemorySpace; delegation: Uint8Array };

  /**
   * Records `spaces` in the space list of `runtime`'s Home space, and each of
   * `profiles` in its profile list; each of `profiles` and `delegated` is
   * recorded beside the delegation its key issued, and each of `delegated`
   * in the space list too, as a pattern in Home creating it would.
   */
  async function listInHome(
    runtime: Runtime,
    spaces: readonly MemorySpace[],
    profiles: readonly SelfOwned[] = [],
    delegated: readonly SelfOwned[] = [],
  ): Promise<void> {
    await new ACLManager(runtime, alice.did()).set(alice.did(), "OWNER");
    const written = await runtime.editWithRetry((tx) => {
      const home = runtime.getHomeSpaceCell(tx);
      for (const { space, delegation } of [...profiles, ...delegated]) {
        runtime.getCell(home.space, delegationsCause(space), undefined, tx)
          .set({ delegations: [new FabricBytes(delegation)] });
      }
      home.key("defaultPattern").set({
        spaces: [...spaces, ...delegated.map(({ space }) => space)].map((
          did,
        ) => ({ did, name: "" })),
        profiles: profiles.map(({ space }) =>
          runtime.getCell(space, "profile", undefined, tx)
        ),
      });
    });
    expect(written.error).toBeUndefined();
  }

  /**
   * Has `space` resolve the `inSpace` name `name`, as `runtime`, which
   * creates a space and writes the allocation record naming it, and returns
   * the space's DID.
   */
  async function allocate(
    runtime: Runtime,
    space: MemorySpace,
    name: string,
    request: { selfOwned?: boolean; spaceKind?: string } = {},
  ): Promise<MemorySpace> {
    const created = await runtime.resolveInSpaceName(space, name, request);
    const written = await runtime.editWithRetry((tx) => {
      expect(runtime.resolveInSpaceNameSync(space, name, tx, request)).toBe(
        created,
      );
    });
    expect(written.error).toBeUndefined();
    return created;
  }

  /** The value of `space`'s access-control document as the server holds it. */
  async function storedAcl(space: MemorySpace): Promise<unknown> {
    return (await server.readDocument(space, `of:${space}`))?.value;
  }

  /** Runs `retireIdentity()` as alice, returning what it reported. */
  async function retire(confirm: string = alice.did()) {
    const reported: RetiredSpace[] = [];
    await retireIdentity(
      { apiUrl: "http://unused.test", identity: aliceKey },
      confirm,
      (retired) => reported.push(retired),
      {
        // Opens Home as `loadPieces` does, refusing a Home the server refuses.
        loadPieces: async () => {
          const runtime = runtimeAs(alice);
          const pieces = new PiecesController(
            createSession({ identity: alice, spaceDid: alice.did() }),
            runtime,
            { deferSpaceCellSync: true },
          );
          await pieces.ensureSpaceSession();
          throwOnSpaceAuthorizationError(runtime.storageManager, alice.did());
          return pieces;
        },
      },
    );
    return reported;
  }

  it("deletes each space only alice can read that her records lead to, her Home last, and keeps every space anyone else can read", async () => {
    const owner = runtimeAs(alice);
    const solo = await owner.createSpace();
    const shared = await owner.createSpace({
      grants: { [bob.did()]: "WRITE", "*": "READ" },
    });
    const coOwned = await owner.createSpace({
      grants: { [bob.did()]: "OWNER" },
    });
    const bobs = await runtimeAs(bob).createSpace({
      grants: { [alice.did()]: "WRITE" },
    });
    const profile = await owner.createSelfOwnedSpace({
      grants: { "*": "WRITE" },
      spaceKind: "profile",
    });
    const absent = (await Identity.generate()).did();
    const notes = await owner.createSelfOwnedSpace({ spaceKind: "notes" });
    await listInHome(owner, [solo, shared, coOwned, bobs, absent], [profile], [
      notes,
    ]);
    // Spaces `inSpace` creates from Home and from a listed space, each
    // recorded only in the space that created it, and one created from a
    // space others can read, which keeps its record.
    const inbox = await allocate(owner, alice.did(), "inbox");
    const child = await allocate(owner, solo, "child");
    const hidden = await allocate(owner, shared, "hidden");

    expect(await retire()).toEqual([
      {
        space: profile.space,
        outcome: "kept",
        reason: "others can read it: anyone",
      },
      { space: child, outcome: "deleted" },
      { space: solo, outcome: "deleted" },
      {
        space: shared,
        outcome: "kept",
        reason: `others can read it: ${bob.did()}, anyone`,
      },
      {
        space: coOwned,
        outcome: "kept",
        reason: `others can read it: ${bob.did()}`,
      },
      {
        space: bobs,
        outcome: "kept",
        reason: `others can read it: ${bob.did()}`,
      },
      { space: absent, outcome: "absent" },
      { space: notes.space, outcome: "deleted" },
      { space: inbox, outcome: "deleted" },
      { space: alice.did(), outcome: "deleted" },
    ]);

    for (const space of [solo, child, notes.space, inbox, alice.did()]) {
      expect(await storedAcl(space)).toEqual({ deleted: { by: alice.did() } });
    }
    expect(await storedAcl(shared)).toEqual(
      {
        [bob.did()]: "WRITE",
        "*": "READ",
        [alice.did()]: "OWNER",
      } satisfies ACL,
    );
    expect(await storedAcl(profile.space)).toEqual({
      "*": "WRITE",
      [profile.space]: "OWNER",
    });
    expect(await storedAcl(coOwned)).toEqual(
      { [bob.did()]: "OWNER", [alice.did()]: "OWNER" } satisfies ACL,
    );
    expect(await storedAcl(bobs)).toEqual(
      { [alice.did()]: "WRITE", [bob.did()]: "OWNER" } satisfies ACL,
    );
    expect(await storedAcl(hidden)).toEqual({ [alice.did()]: "OWNER" });
  });

  it("deletes a space that owns itself, listed in Home before the space that records its delegation", async () => {
    const owner = runtimeAs(alice);
    const solo = await owner.createSpace();
    const notes = await allocate(owner, solo, "notes", {
      selfOwned: true,
      spaceKind: "notes",
    });
    await listInHome(owner, [notes, solo]);

    expect(await retire()).toEqual([
      { space: notes, outcome: "deleted" },
      { space: solo, outcome: "deleted" },
      { space: alice.did(), outcome: "deleted" },
    ]);
    expect(await storedAcl(notes)).toEqual({ deleted: { by: alice.did() } });
  });

  it("follows no record in a space someone else can read, so what others write there decides nothing", async () => {
    const owner = runtimeAs(alice);
    const shared = await owner.createSpace({
      grants: { [bob.did()]: "WRITE" },
    });
    const solo = await owner.createSpace();
    await listInHome(owner, [shared]);
    // Bob records, where he may write, alice's `solo`, and a space that owns
    // itself and declares no kind, whose key delegates it to alice, beside
    // that delegation. Followed, the first would be deleted, and the second
    // would stop the run.
    const writer = runtimeAs(bob);
    const theirs = await writer.createSelfOwnedSpace({ owner: alice.did() });
    const planted = await writer.editWithRetry((tx) => {
      writer.getCell(shared, "solo", undefined, tx).set({ did: solo });
      writer.getCell(shared, "theirs", undefined, tx).set({
        did: theirs.space,
      });
      writer.getCell(shared, delegationsCause(theirs.space), undefined, tx)
        .set({ delegations: [new FabricBytes(theirs.delegation)] });
    });
    expect(planted.error).toBeUndefined();

    expect(await retire()).toEqual([
      {
        space: shared,
        outcome: "kept",
        reason: `others can read it: ${bob.did()}`,
      },
      { space: alice.did(), outcome: "deleted" },
    ]);
    expect(await storedAcl(solo)).toEqual({ [alice.did()]: "OWNER" });
  });

  it("reports the Home already deleted, and changes nothing, once an earlier run finished", async () => {
    const owner = runtimeAs(alice);
    const solo = await owner.createSpace();
    await listInHome(owner, [solo]);
    await retire();

    expect(await retire()).toEqual([
      { space: alice.did(), outcome: "already-deleted" },
    ]);
  });

  it("carries on past a listed space an earlier run deleted", async () => {
    const owner = runtimeAs(alice);
    const first = await owner.createSpace();
    const second = await owner.createSpace();
    await listInHome(owner, [first, second]);
    await new ACLManager(owner, first).delete(alice.did());

    expect(await retire()).toEqual([
      { space: first, outcome: "already-deleted" },
      { space: second, outcome: "deleted" },
      { space: alice.did(), outcome: "deleted" },
    ]);
  });

  it("deletes nothing, naming the space, when Home records a space only alice can read that owns itself and declares no kind", async () => {
    // Such a space has a Home's shape, which only its own key deletes, so the
    // delegation Home records cannot, and deleting the Home would lose the
    // delegation that reaches it.

    const owner = runtimeAs(alice);
    const solo = await owner.createSpace();
    const homeShaped = await owner.createSelfOwnedSpace();
    await listInHome(owner, [solo], [], [homeShaped]);

    await expect(retire()).rejects.toThrow(
      "Spaces only the identity can read cannot be deleted, so nothing was " +
        `deleted: ${homeShaped.space}: it owns itself and declares no kind, ` +
        "so only its own key can delete it.",
    );

    expect(await storedAcl(solo)).toEqual({ [alice.did()]: "OWNER" });
    expect(await storedAcl(homeShaped.space)).toEqual({
      [homeShaped.space]: "OWNER",
    });
    expect(await storedAcl(alice.did())).toEqual({ [alice.did()]: "OWNER" });
  });

  it("keeps a Home someone else can read, and follows nothing it records", async () => {
    const owner = runtimeAs(alice);
    const solo = await owner.createSpace();
    await listInHome(owner, [solo]);
    await new ACLManager(owner, alice.did()).set(bob.did(), "READ");

    expect(await retire()).toEqual([
      {
        space: alice.did(),
        outcome: "kept",
        reason: `others can read it: ${bob.did()}`,
      },
    ]);
    expect(await storedAcl(solo)).toEqual({ [alice.did()]: "OWNER" });
  });

  it("reads a name-only list entry as the legacy space the name derives", async () => {
    const owner = runtimeAs(alice);
    await new ACLManager(owner, alice.did()).set(alice.did(), "OWNER");
    const written = await owner.editWithRetry((tx) => {
      owner.getHomeSpaceCell(tx).key("defaultPattern").set({
        spaces: [{ name: "team lunch" }],
      });
    });
    expect(written.error).toBeUndefined();

    expect(await retire()).toEqual([
      { space: await legacySpaceDid("team lunch"), outcome: "absent" },
      { space: alice.did(), outcome: "deleted" },
    ]);
  });

  it("reports the Home absent, deleting nothing, for an identity this server holds no Home for", async () => {
    expect(await retire()).toEqual([
      { space: alice.did(), outcome: "absent" },
    ]);

    expect(await storedAcl(alice.did())).toBeUndefined();
  });

  it("deletes nothing when the confirmation is not the identity's DID", async () => {
    const owner = runtimeAs(alice);
    const solo = await owner.createSpace();
    await listInHome(owner, [solo]);

    await expect(retire(solo)).rejects.toThrow(
      `--confirm ${solo} is not the DID of the identity, which is ${alice.did()}; ` +
        "nothing was deleted.",
    );

    expect(await storedAcl(solo)).toEqual({ [alice.did()]: "OWNER" });
    expect(await storedAcl(alice.did())).toEqual({ [alice.did()]: "OWNER" });
  });
});
