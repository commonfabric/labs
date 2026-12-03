import { expect } from "@std/expect";
import { createSession, Identity } from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import {
  type Cell,
  inSpaceRootCause,
  type MemorySpace,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import { namesInstancesByDefault } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { TestStorageManager } from "../../../runner/test/memory-v2-test-utils.ts";
import {
  createProfileThroughHome,
  PrincipalSessionFactory,
} from "../../../runner/test/support/profile-create-host.ts";
import { joinSocialSpaceOf } from "../../src/ops/join-social-space.ts";
import { PiecesController } from "../../src/ops/pieces-controller.ts";
import { installCustomRoot } from "../install-custom-root.ts";

/** The principal that owns every space a case makes. */
const owner = await Identity.fromPassphrase("social space join owner");

/** The principal that joins, whose Home the join registers the space in. */
const joiner = await Identity.fromPassphrase("social space join joiner");

/** The origin of the host the test's runtimes are served by. */
const HOST = "https://home.example";

// A Home reduced to the streams a join sends: `registerSharedSpace`, which
// records each registration and returns `existing` for one titled
// `Existing`, and `chatManager.accept`, which records each room accepted.
const homeProgram: RuntimeProgram = {
  main: "/home.tsx",
  files: [{
    name: "/home.tsx",
    contents: `
import { type Cell, handler, pattern, spaceOf, Writable } from "commonfabric";

type Registration = {
  space: string;
  host: string;
  kind: string;
  title?: string;
  profile?: string;
};

const registerSharedSpace = handler<
  Registration,
  { registered: Writable<Registration[]> },
  { status: "registered" | "existing"; space: string }
>((event, { registered }) => {
  registered.push(event);
  return {
    status: event.title === "Existing" ? "existing" : "registered",
    space: event.space,
  };
});

const accept = handler<
  { room?: Cell<unknown>; keepArchived?: boolean },
  { accepted: Writable<{ space?: string | undefined; keepArchived?: boolean | undefined }[]> }
>((event, { accepted }) => {
  accepted.push({ space: spaceOf(event.room), keepArchived: event.keepArchived });
});

export default pattern(() => {
  const registered = new Writable<Registration[]>([]).for("registered");
  const accepted = new Writable<{ space?: string | undefined; keepArchived?: boolean | undefined }[]>(
    [],
  ).for("accepted");
  return {
    registered,
    accepted,
    registerSharedSpace: registerSharedSpace({ registered }),
    chatManager: { accept: accept({ accepted }) },
  };
});`,
  }],
};

/** A stand-in for a social space's root, titled `title`, with its roster. */
function rootProgram(title: string, panels = false): RuntimeProgram {
  return {
    main: "/root.tsx",
    files: [{
      name: "/root.tsx",
      contents: `
import { type Cell, handler, NAME, pattern, Writable } from "commonfabric";

type Panel = { title: string };

const addParticipant = handler<
  { profile: Cell<unknown> },
  { participants: Writable<Cell<unknown>[]> }
>(({ profile }, { participants }) => {
  participants.addUnique(profile.resolveAsCell());
});

const addPanel = handler<{ panel: Panel }, { panels: Writable<Panel[]> }>(
  (event, { panels }) => {
    panels.push(event.panel);
  },
);

const removePanel = handler<{ panel: Panel }, { panels: Writable<Panel[]> }>(
  (event, { panels }) => {
    panels.set(panels.get().filter((each) => each.title !== event.panel.title));
  },
);

export default pattern(() => {
  const participants = new Writable<Cell<unknown>[]>([]).for("participants");
  const panels = new Writable<Panel[]>([]).for("panels");
  return {
    [NAME]: ${JSON.stringify(title)},
    participants,
    addParticipant: addParticipant({ participants }),
    ${
        panels
          ? "panels, addPanel: addPanel({ panels }), removePanel: removePanel({ panels }),"
          : ""
      }
  };
});`,
    }],
  };
}

describe("join-social-space", () => {
  let server: MemoryV2Server.Server;
  let runtimes: Runtime[];
  let ownerRuntime: Runtime;
  let runtime: Runtime;

  beforeEach(() => {
    runtimes = [];
    server = new MemoryV2Server.Server({
      namesInstances: namesInstancesByDefault,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-join-social-space" },
      acl: { mode: "enforce" },
      subscriptionRefreshDelayMs: 0,
    });
    ownerRuntime = runtimeAs(owner);
    runtime = runtimeAs(joiner);
  });

  afterEach(async () => {
    for (const each of runtimes.splice(0).reverse()) await each.dispose();
    await server.close();
  });

  /** A runtime acting as `as`, over the test server. */
  function runtimeAs(as: Identity): Runtime {
    const made = new Runtime({
      apiUrl: new URL(HOST),
      storageManager: TestStorageManager.create(
        { as, memoryHost: new URL("memory://") },
        new PrincipalSessionFactory(server),
      ),
      experimental: { serverExecution: false },
    });
    runtimes.push(made);
    return made;
  }

  /**
   * Runs `program` into `space` through `by`, at `cause` when given, links
   * it as the space's root, and returns the root.
   */
  async function placeRoot(
    by: { runtime: Runtime; identity: Identity },
    space: MemorySpace,
    program: RuntimeProgram,
    cause?: string,
  ): Promise<Cell<unknown>> {
    const roots = new PiecesController(
      createSession({ identity: by.identity, spaceDid: space }),
      by.runtime,
    );
    await roots.synced();
    return await installCustomRoot(
      by.runtime,
      roots,
      program,
      cause === undefined ? {} : { cause },
    );
  }

  /**
   * A space of the owner's, declaring `kind`, granting the joiner `WRITE`
   * unless `granted` is false, whose root is the stand-in titled `title`, at
   * the address the genesis reserves for a room's.
   */
  async function socialSpace(
    kind: "fabrichat-room" | "loom",
    title = "Lunch",
    granted = true,
  ): Promise<MemorySpace> {
    const space = await ownerRuntime.createSpace({
      grants: granted ? { [joiner.did()]: "WRITE" } : {},
      spaceKind: kind,
      ...(kind === "fabrichat-room"
        ? { root: (created) => ({ cause: inSpaceRootCause(created) }) }
        : {}),
    });
    await placeRoot(
      { runtime: ownerRuntime, identity: owner },
      space,
      rootProgram(title, kind === "loom"),
      kind === "fabrichat-room" ? inSpaceRootCause(space) : undefined,
    );
    return space;
  }

  /** The joiner's Home stand-in, running in its home space. */
  async function home(): Promise<Cell<unknown>> {
    const roots = new PiecesController(
      createSession({ identity: joiner, spaceDid: joiner.did() }),
      runtime,
    );
    await roots.synced();
    const pattern = await runtime.patternManager.compilePattern(homeProgram, {
      space: joiner.did(),
    });
    let result!: Cell<unknown>;
    const { error } = await runtime.editWithRetry((tx) => {
      result = runtime.getCell(joiner.did(), "join test home", undefined, tx);
      runtime.run(tx, pattern, {}, result);
    });
    if (error) throw new Error(error.message);
    await runtime.idle();
    return result;
  }

  /** What the joiner's Home stand-in recorded under `field`. */
  async function recorded(
    home: Cell<unknown>,
    field: "registered" | "accepted",
  ): Promise<Record<string, unknown>[]> {
    await runtime.idle();
    return (await home.key(field as never).asSchema({
      type: "array",
      items: { type: "object", additionalProperties: true },
    }).pull() ?? []) as Record<string, unknown>[];
  }

  /** The spaces of the profiles the root of `space` lists. */
  async function rosterOf(space: MemorySpace): Promise<string[]> {
    const root = ownerRuntime.getSpaceCell(space).key("defaultPattern")
      .resolveAsCell();
    const listed = await root.key("participants" as never).asSchema({
      type: "array",
      items: { asCell: ["cell"] },
    }).pull() as Cell<unknown>[] | undefined;
    return (listed ?? []).map((each) => each.resolveAsCell().space);
  }

  describe("joinSocialSpaceOf()", () => {
    it("registers a room under its kind and title with the profile, has the chat manager accept it, and lists the profile", async () => {
      const space = await socialSpace("fabrichat-room");
      const listed = await createProfileThroughHome(runtime, "Grace");
      const profile = runtime.getCellFromLink(listed);
      await profile.sync();
      const profileSpace = profile.resolveAsCell().space;
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
        profileSpace,
      );

      expect(joined).toEqual({ decision: "registered", listed: true });
      expect(await recorded(joinerHome, "registered")).toEqual([{
        space,
        host: HOST,
        kind: "fabrichat-room",
        title: "Lunch",
        profile: profileSpace,
      }]);
      expect(await recorded(joinerHome, "accepted")).toEqual([
        { space, keepArchived: true },
      ]);
      expect(await rosterOf(space)).toEqual([profileSpace]);
    });

    it("has a room Home lists already accepted again, so that a join made again accepts it", async () => {
      const space = await socialSpace("fabrichat-room", "Existing");
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
      );

      expect(joined).toEqual({ decision: "existing", listed: false });
      expect(await recorded(joinerHome, "accepted")).toEqual([
        { space, keepArchived: true },
      ]);
    });

    it("joins with no profile, registering and listing none, for an addressed profile whose space's root is another space's document", async () => {
      const space = await socialSpace("fabrichat-room");
      // A real profile, in a space of its own, and a second space of the
      // joiner's whose root links to that profile rather than holding one.
      const listed = await createProfileThroughHome(runtime, "Grace");
      const realProfile = runtime.getCellFromLink(listed);
      await realProfile.sync();
      const elsewhere = realProfile.resolveAsCell();
      const named = await runtime.createSpace({});
      const { error } = await runtime.editWithRetry((tx) => {
        runtime.getSpaceCell(named).withTx(tx).key("defaultPattern").set(
          elsewhere as never,
        );
      });
      expect(error).toBeUndefined();
      await runtime.storageManager.synced();
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
        named,
      );

      expect(joined).toEqual({ decision: "registered", listed: false });
      const [registration] = await recorded(joinerHome, "registered");
      expect(registration).toEqual(expect.objectContaining({ space }));
      expect(registration).not.toHaveProperty("profile");
      expect(await rosterOf(space)).toEqual([]);
    });

    it("registers a Loom, having no chat manager accept it", async () => {
      const space = await socialSpace("loom");
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "loom",
      );

      expect(joined).toEqual({ decision: "registered", listed: false });
      expect(await recorded(joinerHome, "registered")).toEqual([
        expect.objectContaining({ space, kind: "loom" }),
      ]);
      expect(await recorded(joinerHome, "accepted")).toEqual([]);
    });

    it("returns `not-social`, registering nothing, for a kind the share intake does not admit", async () => {
      const space = await socialSpace("fabrichat-room");
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "notebook",
      );

      expect(joined).toEqual({ decision: "not-social" });
      expect(await recorded(joinerHome, "registered")).toEqual([]);
    });

    it("returns the refusal vetting gives, registering nothing, for a room the joiner cannot write to", async () => {
      const space = await socialSpace("fabrichat-room", "Lunch", false);
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
      );

      expect(joined).toEqual({ decision: "recipient-access-refused" });
      expect(await recorded(joinerHome, "registered")).toEqual([]);
    });
  });
});
