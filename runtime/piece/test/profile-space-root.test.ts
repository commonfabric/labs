import { expect } from "@std/expect";

import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import {
  decodeDelegation,
  Identity,
  issueDelegation,
  type PrincipalDID,
  verifyDelegation,
} from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import {
  ACLManager,
  type Cell,
  DEFAULT_APP_PATTERN_SOURCE,
  type MemorySpace,
  type NormalizedFullLink,
  resolveSpaceRootPattern,
  Runtime,
  spaceRootPatternConfig,
} from "@commonfabric/runner";

import { delegationsCause } from "../../runner/src/runtime.ts";
import { TestStorageManager } from "../../runner/test/memory-v2-test-utils.ts";
import {
  createProfileThroughHome,
  PrincipalSessionFactory,
} from "../../runner/test/support/profile-create-host.ts";
import { PiecesController } from "../src/ops/pieces-controller.ts";
import {
  inspectProfileSpaceRoot,
  listedProfiles,
  repairProfileSpaceRoot,
} from "../src/ops/profile-space-root.ts";
import { namesInstancesByDefault } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const owner = await Identity.fromPassphrase("profile space root owner");
const admin = await Identity.fromPassphrase("profile space root admin");
const stranger = await Identity.fromPassphrase("profile space root stranger");

/** The default app's entry module, as the toolshed serves it. */
const DEFAULT_APP_MAIN = "/api/patterns/system/default-app/default-app.tsx";

/** A root that exports no `pieceRegistry` at all. */
const NO_REGISTRY_ROOT = [
  "import { pattern } from 'commonfabric';",
  "export default pattern(() => ({ note: 'no registry here' }));",
  "",
].join("\n");

/** A root the way an open of a space without one creates it, near enough. */
const PLANTED_ROOT = [
  "import { pattern, Writable } from 'commonfabric';",
  "export default pattern(() => {",
  "  const pieceRegistry = new Writable<string[]>(REGISTERED).for('pieceRegistry');",
  "  return { pieceRegistry };",
  "});",
  "",
].join("\n");

describe("profile-space-root", () => {
  let server: MemoryV2Server.Server;
  let serverCount = 0;
  let runtimes: Runtime[];

  const runtimeAs = (as: Identity) => {
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: TestStorageManager.create(
        { as, memoryHost: new URL("memory://") },
        new PrincipalSessionFactory(server),
      ),
    });
    runtimes.push(runtime);
    return runtime;
  };

  beforeEach(() => {
    runtimes = [];
    server = new MemoryV2Server.Server({
      namesInstances: namesInstancesByDefault,
      store: new URL(`memory://profile-space-root-${++serverCount}`),
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-profile-space-root" },
      acl: { mode: "enforce" },
      subscriptionRefreshDelayMs: 0,
    });
  });

  afterEach(async () => {
    for (const runtime of runtimes.reverse()) await runtime.dispose();
    await server.close();
  });

  /**
   * Creates a profile as one made before profiles were their space's root,
   * and returns the admin's controller over its space and the id its Home's
   * list names it by.
   */
  const legacyProfile = async () => {
    const listed = await createProfileThroughHome(runtimeAs(owner), "Ada", {
      shape: "not-root",
    });
    const controller = new PiecesController(
      { as: admin, space: listed.space as MemorySpace },
      runtimeAs(admin),
      { deferSpaceCellSync: true },
    );
    return { controller, id: listed.id };
  };

  /**
   * Plants a root in the controller's space at `cause`, following `origin`
   * or the system default source, compiled as `main` or as the default app
   * the toolshed serves, with `registered` in its registry, as the admin.
   */
  const plantRoot = async (
    controller: PiecesController,
    options: {
      cause?: string;
      registered?: string[];
      origin?: string;
      main?: string;
      contents?: string;
    } = {},
  ): Promise<Cell<unknown>> => {
    const runtime = controller.runtime;
    const space = controller.getSpace();
    const main = options.main ?? DEFAULT_APP_MAIN;
    const pattern = await runtime.patternManager.compilePattern({
      main,
      files: [{
        name: main,
        contents: options.contents ?? PLANTED_ROOT.replace(
          "REGISTERED",
          JSON.stringify(options.registered ?? []),
        ),
      }],
    }, { space });
    let root!: Cell<unknown>;
    const { error } = await runtime.editWithRetry((tx) => {
      root = runtime.getCell(
        space,
        options.cause ?? spaceRootPatternConfig(false).cause,
        undefined,
        tx,
      );
      runtime.runner.run(tx, pattern, {}, root, {
        sourceOrigin: options.origin ?? DEFAULT_APP_PATTERN_SOURCE,
      });
    });
    expect(error).toBeUndefined();
    await controller.linkDefaultPattern(root);
    await runtime.storageManager.synced();
    return root;
  };

  /** The space's root, as a fresh runtime of the admin's reads it. */
  const rootAddressOf = async (space: string) => {
    const root = await resolveSpaceRootPattern(
      runtimeAs(admin),
      space as MemorySpace,
    );
    return root?.getAsNormalizedFullLink().id;
  };

  it("links a profile whose space has no root, and finds it the root on a second run", async () => {
    const { controller, id } = await legacyProfile();
    const before = await inspectProfileSpaceRoot(controller, id);
    expect(before.status).toBe("unrooted");
    expect(before.action).toBe("link");
    expect(before.owner).toBe(owner.did());
    expect(before.root).toBeUndefined();

    const after = await repairProfileSpaceRoot(
      controller,
      id,
      before.inspection,
    );
    expect(after.status).toBe("root");
    expect(after.action).toBe("none");
    expect(after.root).toEqual(before.profile);
    expect(await rootAddressOf(before.profile.space)).toBe(before.profile.id);

    const again = await inspectProfileSpaceRoot(controller, id);
    expect(again).toEqual(after);
    expect(await repairProfileSpaceRoot(controller, id, again.inspection))
      .toEqual(after);
  });

  it("replaces a root an open of the space created, with nothing registered in it", async () => {
    const { controller, id } = await legacyProfile();
    const planted = await plantRoot(controller);
    const before = await inspectProfileSpaceRoot(controller, id);
    expect(before.status).toBe("junk-root");
    expect(before.action).toBe("replace");
    expect(before.root?.id).toBe(planted.getAsNormalizedFullLink().id);

    const after = await repairProfileSpaceRoot(
      controller,
      id,
      before.inspection,
    );
    expect(after.status).toBe("root");
    expect(await rootAddressOf(before.profile.space)).toBe(before.profile.id);
  });

  it("refuses to replace a junk root something is registered in while the repair links", async () => {
    const { controller, id } = await legacyProfile();
    const planted = await plantRoot(controller);
    const before = await inspectProfileSpaceRoot(controller, id);
    expect(before.status).toBe("junk-root");

    // Another writer registers a piece in the planted root after the repair's
    // own inspection and before its link commits.
    const link = controller.linkDefaultPattern.bind(controller);
    controller.linkDefaultPattern = async (...args) => {
      const runtime = controller.runtime;
      const { error } = await runtime.editWithRetry((tx) => {
        planted.withTx(tx).key("pieceRegistry").set(["registered meanwhile"]);
      });
      expect(error).toBeUndefined();
      return await link(...args);
    };

    await expect(repairProfileSpaceRoot(controller, id, before.inspection))
      .rejects.toThrow("no longer passes the check it was inspected under");
    expect(await rootAddressOf(controller.getSpace())).toBe(
      planted.getAsNormalizedFullLink().id,
    );
  });

  describe("an occupied root", () => {
    const occupiedCases: [
      string,
      {
        cause?: string;
        registered?: string[];
        origin?: string;
        main?: string;
        contents?: string;
      },
    ][] = [
      ["holds something registered", { registered: ["a piece"] }],
      ["is at another address", { cause: "a root chosen on purpose" }],
      ["follows another source", {
        origin: "https://example.test/root.tsx",
      }],
      ["runs a pattern other than the default app", {
        main: "/hand-authored-root.tsx",
      }],
      ["has no piece registry", { contents: NO_REGISTRY_ROOT }],
    ];
    for (const [condition, options] of occupiedCases) {
      it(`leaves a root alone that ${condition}`, async () => {
        const { controller, id } = await legacyProfile();
        const planted = await plantRoot(controller, options);
        const before = await inspectProfileSpaceRoot(controller, id);
        expect(before.status).toBe("occupied");
        expect(before.action).toBe("none");

        expect(await repairProfileSpaceRoot(controller, id, before.inspection))
          .toEqual(before);
        expect(await rootAddressOf(controller.getSpace())).toBe(
          planted.getAsNormalizedFullLink().id,
        );
      });
    }
  });

  it("reports a piece that is not a profile, and changes nothing", async () => {
    const { controller } = await legacyProfile();
    const planted = await plantRoot(controller, {
      cause: "something else entirely",
    });
    const plantedId = (planted.getAsNormalizedFullLink() as NormalizedFullLink)
      .id;
    const report = await inspectProfileSpaceRoot(controller, plantedId);
    expect(report.status).toBe("not-a-profile");
    expect(report.action).toBe("none");
    expect(report.owner).toBeUndefined();
    expect(report.reason).toBe(
      "its label names no single principal it represents: it names none",
    );
    expect(await rootAddressOf(controller.getSpace())).toBe(plantedId);
  });

  it("reports a profile whose owner is not its space's owner as not a profile", async () => {
    // The profile's label represents its creator, and the access list is
    // replaced by one naming another owner.
    const { controller, id } = await legacyProfile();
    const space = controller.getSpace();
    const creator = new ACLManager(runtimeAs(owner), space);
    await creator.set(admin.did(), "OWNER");
    await creator.remove(owner.did());

    const report = await inspectProfileSpaceRoot(controller, id);
    expect(report.status).toBe("not-a-profile");
    expect(report.action).toBe("none");
    expect(report.reason).toBe(
      `the principal its label represents, ${owner.did()}, is neither an owner of its space nor, by a delegation the running identity's Home records, the delegate of a space that owns itself; the space's owners are ${admin.did()}`,
    );
  });

  describe("a profile whose space owns itself", () => {
    // The space's own DID is its one owner, and the profile's creator holds
    // instead the delegation the space's key issued over it, which the
    // creator's Home records.

    /**
     * Creates a profile whose space owns itself, as `create` makes one, its
     * space's root, or as `not-root` makes one, with no root, and returns the
     * owner's controller over its space and the id Home's list names it by.
     */
    const selfOwnedProfile = async (shape: "create" | "not-root") => {
      const listed = await createProfileThroughHome(
        runtimeAs(owner),
        "Ada",
        shape === "create" ? {} : { shape, selfOwned: true },
      );
      const space = listed.space as MemorySpace;
      const controller = new PiecesController(
        { as: owner, space },
        runtimeAs(owner),
        { deferSpaceCellSync: true },
      );
      expect(await ownersOf(controller)).toEqual([space]);
      return { controller, id: listed.id, space };
    };

    /** The principals the controller's space's access list makes `OWNER`. */
    const ownersOf = async (controller: PiecesController) => {
      const acl = await new ACLManager(
        controller.runtime,
        controller.getSpace(),
      ).getStored() as Record<string, string>;
      return Object.keys(acl).filter((principal) => acl[principal] === "OWNER");
    };

    /**
     * Replaces what the Home of the controller's identity records for its
     * space with `delegations`.
     */
    const recordDelegations = async (
      controller: PiecesController,
      delegations: Uint8Array[],
    ) => {
      const runtime = controller.runtime;
      const { error } = await runtime.editWithRetry((tx) => {
        runtime.getCell(
          runtime.userIdentityDID,
          delegationsCause(controller.getSpace()),
          undefined,
          tx,
        ).set({
          delegations: delegations.map((bytes) => new FabricBytes(bytes)),
        });
      });
      expect(error).toBeUndefined();
      await runtime.storageManager.synced();
    };

    /** The reason a profile whose owner holds no delegation is reported. */
    const notDelegated = (space: string) =>
      `the principal its label represents, ${owner.did()}, is neither an owner of its space nor, by a delegation the running identity's Home records, the delegate of a space that owns itself; the space's owners are ${space}`;

    it("finds one the create pattern made its space's root to be the root, inspected as its owner", async () => {
      const { controller, id } = await selfOwnedProfile("create");
      const report = await inspectProfileSpaceRoot(controller, id);
      expect(report.status).toBe("root");
      expect(report.action).toBe("none");
      expect(report.owner).toBe(owner.did());
    });

    it("links one whose space has no root, inspected as its owner, and leaves the access list as it was", async () => {
      const { controller, id, space } = await selfOwnedProfile("not-root");
      const acl = await new ACLManager(controller.runtime, space).getStored();
      const before = await inspectProfileSpaceRoot(controller, id);
      expect(before.status).toBe("unrooted");
      expect(before.action).toBe("link");
      expect(before.owner).toBe(owner.did());

      const after = await repairProfileSpaceRoot(
        controller,
        id,
        before.inspection,
      );
      expect(after.status).toBe("root");
      expect(await rootAddressOf(space)).toBe(before.profile.id);
      expect(await new ACLManager(runtimeAs(admin), space).getStored())
        .toEqual(acl);
    });

    it("reports one as not a profile when the running identity's Home records no delegation from the space", async () => {
      const { id, space } = await selfOwnedProfile("not-root");
      const controller = new PiecesController(
        { as: admin, space },
        runtimeAs(admin),
        { deferSpaceCellSync: true },
      );
      const report = await inspectProfileSpaceRoot(controller, id);
      expect(report.status).toBe("not-a-profile");
      expect(report.action).toBe("none");
      expect(report.reason).toBe(notDelegated(space));
    });

    it("reports one as not a profile when its owner's Home records a delegation over the space that another key issued", async () => {
      const { controller, id, space } = await selfOwnedProfile("not-root");
      const issued = await issueDelegation(stranger, {
        aud: owner.did(),
        sub: space as PrincipalDID,
        cmd: "/memory",
        pol: [],
      });
      await recordDelegations(controller, [issued.bytes]);

      const report = await inspectProfileSpaceRoot(controller, id);
      expect(report.status).toBe("not-a-profile");
      expect(report.reason).toBe(notDelegated(space));
    });

    it("reports one as not a profile when its owner's Home records the space's delegation with its signature altered", async () => {
      const { controller, id, space } = await selfOwnedProfile("not-root");
      const [recorded] = await controller.runtime.recordedDelegations(space);
      // Byte 10 is inside the signature, which the envelope holds first, so
      // the altered bytes still decode, as the space's delegation to the
      // owner, and no longer verify.
      const altered = recorded.slice();
      altered[10] ^= 1;
      const decoded = await decodeDelegation(altered);
      expect(decoded.payload.iss).toBe(space);
      expect(decoded.payload.aud).toBe(owner.did());
      await expect(verifyDelegation(decoded)).rejects.toThrow();
      await recordDelegations(controller, [altered]);

      const report = await inspectProfileSpaceRoot(controller, id);
      expect(report.status).toBe("not-a-profile");
      expect(report.reason).toBe(notDelegated(space));
    });
  });

  it("reports an address that names no piece as not a profile", async () => {
    const { controller } = await legacyProfile();
    const nothing = controller.runtime.getCell(
      controller.getSpace(),
      "nothing was ever written here",
    ).getAsNormalizedFullLink().id;
    const report = await inspectProfileSpaceRoot(controller, nothing);
    expect(report.status).toBe("not-a-profile");
    expect(report.reason).toBe(
      "the address names no piece in the profile's space",
    );
  });

  it("refuses a receipt from before the space's root changed", async () => {
    const { controller, id } = await legacyProfile();
    const before = await inspectProfileSpaceRoot(controller, id);
    expect(before.status).toBe("unrooted");
    const planted = await plantRoot(controller);

    await expect(repairProfileSpaceRoot(controller, id, before.inspection))
      .rejects.toThrow("changed after inspection");
    expect(await rootAddressOf(controller.getSpace())).toBe(
      planted.getAsNormalizedFullLink().id,
    );
  });

  describe("listedProfiles()", () => {
    it("lists each profile a Home lists, by the slot it was appended through", async () => {
      const listed = await createProfileThroughHome(runtimeAs(owner), "Ada", {
        shape: "not-root",
        hostIsRoot: true,
      });
      const home = new PiecesController(
        { as: owner, space: owner.did() as MemorySpace },
        runtimeAs(owner),
        { deferSpaceCellSync: true },
      );
      expect(await listedProfiles(home)).toEqual([
        { space: listed.space, id: listed.id },
      ]);
    });

    it("refuses a space whose root is not a Home", async () => {
      const { controller } = await legacyProfile();
      await expect(listedProfiles(controller)).rejects.toThrow(
        "is not a Home with a profiles list",
      );
      await plantRoot(controller);
      await expect(listedProfiles(controller)).rejects.toThrow(
        "is not a Home with a profiles list",
      );
    });
  });
});
