import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { stub } from "@std/testing/mock";
import { createSession, Identity } from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import {
  type Cell,
  inSpaceRootCause,
  type MemorySpace,
  Runtime,
  type RuntimeProgram,
  sendEvent,
} from "@commonfabric/runner";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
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
import {
  joinSocialSpaceOf,
  joinVisitedSpaceOf,
} from "../../src/ops/join-social-space.ts";
import { PiecesController } from "../../src/ops/pieces-controller.ts";
import { acceptRoom } from "../../src/ops/share-intake.ts";
import { callVerb } from "../../src/verb-call.ts";
import { installCustomRoot } from "../install-custom-root.ts";

/** The principal that owns every space a case makes. */
const owner = await Identity.fromPassphrase("social space join owner");

/** The principal that joins, whose Home the join registers the space in. */
const joiner = await Identity.fromPassphrase("social space join joiner");

/** The origin of the host the test's runtimes are served by. */
const HOST = "https://home.example";

/** The repository's pattern tree, which the FabriChat manager is read from. */
const PATTERNS = fromFileUrl(new URL("../../../../patterns/", import.meta.url));

/**
 * A Home reduced to what a join reads and sends: `registerSharedSpace`, which
 * records each registration, lists the space as saved in Home's catalog unless
 * it writes nothing, and returns `existing` for a space it has registered
 * already or one titled `Existing`, a `conflict` over the profile that finds
 * the space for one titled `Conflicted`, and a `conflict` that writes nothing
 * for one titled `Refused`; and, as `chatManager` says, a chat manager whose
 * `accept` records each room accepted and whose `joinRoom` each room joined
 * (`recording`), the one the Home is given as its argument (`given`), or none
 * (`none`). The catalog is Home's own, or with `catalog: "given"` the one the
 * Home is given as its argument, which its `registerSharedSpace` leaves to
 * the given chat manager to write. With `profiles`, Home lists the profiles
 * it is given as its argument.
 */
function homeProgram(
  chatManager: "recording" | "given" | "none",
  { catalog = "own", profiles = false }: {
    catalog?: "own" | "given";
    profiles?: boolean;
  } = {},
): RuntimeProgram {
  return {
    main: "/home.tsx",
    files: [{
      name: "/home.tsx",
      contents: `
import { type Cell, handler, pattern, spaceOf, type Stream, Writable } from "commonfabric";

type Registration = {
  space: string;
  host: string;
  kind: string;
  title?: string;
  profile?: string;
};

type Catalog = {
  entries: Record<string, { space: string; kind: string; state: string }>;
};

const registerSharedSpace = handler<
  Registration,
  { registered: Writable<Registration[]>; catalog: Writable<Catalog> },
  | { status: "registered" | "existing"; space: string }
  | { status: "conflict"; reason: string; space?: string; registration?: "existing" }
>((event, { registered, catalog }) => {
  const known = registered.get().some((each) => each.space === event.space);
  registered.push(event);
  if (event.title === "Refused") return { status: "conflict", reason: "kind" };
  catalog.key("entries").key(event.space).set({
    space: event.space,
    kind: event.kind,
    state: "saved",
  });
  if (event.title === "Conflicted") {
    return { status: "conflict", reason: "profile", space: event.space, registration: "existing" };
  }
  return {
    status: known || event.title === "Existing" ? "existing" : "registered",
    space: event.space,
  };
});

const accept = handler<
  { room?: Cell<unknown>; keepArchived?: boolean },
  { accepted: Writable<{ space?: string | undefined; keepArchived?: boolean | undefined }[]> }
>((event, { accepted }) => {
  accepted.push({ space: spaceOf(event.room), keepArchived: event.keepArchived });
});

const joinRoom = handler<
  { room?: Cell<unknown>; container?: Cell<unknown> },
  { joined: Writable<{ space?: string | undefined; container?: string | undefined }[]> }
>((event, { joined }) => {
  joined.push({
    space: spaceOf(event.room),
    ...(event.container ? { container: spaceOf(event.container) } : {}),
  });
});

export default pattern<{
  chatManager?: { accept: Stream<unknown> };
  sharedSpaceCatalog?: Catalog;
  profiles?: Cell<unknown>[];
}>(({ chatManager, sharedSpaceCatalog, profiles }) => {
  const registered = new Writable<Registration[]>([]).for("registered");
  const accepted = new Writable<{ space?: string | undefined; keepArchived?: boolean | undefined }[]>(
    [],
  ).for("accepted");
  const joined = new Writable<{ space?: string | undefined; container?: string | undefined }[]>(
    [],
  ).for("joined");
  const catalog = new Writable<Catalog>({ entries: {} }).for("catalog");
  return {
    registered,
    accepted,
    joined,
    registerSharedSpace: registerSharedSpace({ registered, catalog }),
    sharedSpaceCatalog: ${
        catalog === "given" ? "sharedSpaceCatalog" : "catalog"
      },
    ${profiles ? "profiles," : ""}
    ${
        {
          recording:
            "chatManager: { accept: accept({ accepted }), joinRoom: joinRoom({ joined }) },",
          given: "chatManager,",
          none: "",
        }[chatManager]
      }
  };
});`,
    }],
  };
}

/**
 * A stand-in for a social space's root of `kind`, titled `title`, with its
 * roster: a room's says it is a group room, as a FabriChat room's records
 * do, and a Loom's has panels and declares a conversation of its space as
 * its chat room. An `untitled` room shows `title` as its name and holds no
 * title of its own, as an untitled direct room shows "Direct chat".
 */
function rootProgram(
  title: string,
  kind: "fabrichat-room" | "loom",
  untitled = false,
): RuntimeProgram {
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
        kind === "loom"
          ? `panels, addPanel: addPanel({ panels }), removePanel: removePanel({ panels }),
    chatRoom: new Writable<{ about: { kind: string } }>({ about: { kind: "group" } }).for("chat"),`
          : `about: { kind: "group", ${
            untitled ? "" : `title: ${JSON.stringify(title)}, `
          }record: { kind: "group" } },`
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
   * A space of the owner's, declaring `kind`, granting the joiner `grant`,
   * `WRITE` by default and nothing where it is `none`, whose root is the
   * stand-in titled `title`, `untitled` as `rootProgram()` says, at the
   * address the genesis reserves for a room's.
   */
  async function socialSpace(
    kind: "fabrichat-room" | "loom",
    title = "Lunch",
    grant: "WRITE" | "READ" | "none" = "WRITE",
    untitled = false,
  ): Promise<MemorySpace> {
    const space = await ownerRuntime.createSpace({
      grants: grant === "none" ? {} : { [joiner.did()]: grant },
      spaceKind: kind,
      ...(kind === "fabrichat-room"
        ? { root: (created) => ({ cause: inSpaceRootCause(created) }) }
        : {}),
    });
    await placeRoot(
      { runtime: ownerRuntime, identity: owner },
      space,
      rootProgram(title, kind, untitled),
      kind === "fabrichat-room" ? inSpaceRootCause(space) : undefined,
    );
    return space;
  }

  /**
   * The joiner's Home stand-in, running in its home space, with the chat
   * manager `chatManager` says, given `given` when that is `given`, listing
   * `profiles` when given, and keeping, as its catalog, the one `given`
   * keeps when `catalog` is `given`.
   */
  async function home(
    chatManager: "recording" | "given" | "none" = "recording",
    given?: Cell<unknown>,
    { catalog = "own", profiles }: {
      catalog?: "own" | "given";
      profiles?: Cell<unknown>[];
    } = {},
  ): Promise<Cell<unknown>> {
    const roots = new PiecesController(
      createSession({ identity: joiner, spaceDid: joiner.did() }),
      runtime,
    );
    await roots.synced();
    const pattern = await runtime.patternManager.compilePattern(
      homeProgram(chatManager, { catalog, profiles: profiles !== undefined }),
      { space: joiner.did() },
    );
    let result!: Cell<unknown>;
    const { error } = await runtime.editWithRetry((tx) => {
      result = runtime.getCell(joiner.did(), "join test home", undefined, tx);
      runtime.run(
        tx,
        pattern,
        {
          ...(given === undefined ? {} : { chatManager: given }),
          ...(catalog === "given"
            ? { sharedSpaceCatalog: managerCatalog().withTx(tx) }
            : {}),
          ...(profiles === undefined ? {} : { profiles }),
        },
        result,
      );
    });
    if (error) throw new Error(error.message);
    await runtime.idle();
    return result;
  }

  /**
   * The FabriChat manager, running in the joiner's home space over a catalog
   * of its own there, which lists nothing to begin with.
   */
  async function chatManager(): Promise<Cell<unknown>> {
    const program = await resolveLocalProgram(
      runtime.harness.resolve.bind(runtime.harness),
      { root: PATTERNS, main: `${PATTERNS}system/fabrichat/manager.tsx` },
    );
    const pattern = await runtime.patternManager.compilePattern(
      { ...program, mainExport: "FabriChatManagerCore" },
      { space: joiner.did() },
    );
    let result!: Cell<unknown>;
    const { error } = await runtime.editWithRetry((tx) => {
      const catalog = managerCatalog().withTx(tx);
      catalog.set({ entries: {}, offers: {} } as never);
      result = runtime.getCell(
        joiner.did(),
        "join test manager",
        undefined,
        tx,
      );
      runtime.run(tx, pattern, { sharedSpaceCatalog: catalog }, result);
    });
    if (error) throw new Error(error.message);
    await runtime.idle();
    return result;
  }

  /** The catalog {@link chatManager} runs its manager over. */
  function managerCatalog(): Cell<unknown> {
    return runtime.getCell(joiner.did(), "join test catalog");
  }

  /**
   * The rooms `manager` records a membership of, each with its space and
   * whether the membership is `saved` or `archived`, and the rooms it lists,
   * each with its space and the revision a forget of it names.
   */
  async function chatsOf(manager: Cell<unknown>): Promise<{
    memberships: { space: string; state: string }[];
    rooms: { space: string; room: Cell<unknown>; revision: string }[];
  }> {
    await runtime.idle();
    await manager.pull();
    const entries = (key: string) =>
      (manager.key(key as never).asSchema({
        type: "array",
        items: {
          type: "object",
          properties: {
            room: { asCell: ["cell"] },
            state: { type: "string" },
            revision: { type: "string" },
          },
        },
      }).get() ?? []) as {
        room: Cell<unknown>;
        state?: string;
        revision?: string;
      }[];
    return {
      memberships: entries("roomMembership").map(({ room, state }) => ({
        space: room.resolveAsCell().space,
        state: state ?? "",
      })),
      rooms: entries("rooms").map(({ room, revision }) => ({
        space: room.resolveAsCell().space,
        room,
        revision: revision ?? "",
      })),
    };
  }

  /** What the joiner's Home stand-in recorded under `field`. */
  async function recorded(
    home: Cell<unknown>,
    field: "registered" | "accepted" | "joined",
  ): Promise<Record<string, unknown>[]> {
    await runtime.idle();
    return (await home.key(field as never).asSchema({
      type: "array",
      items: { type: "object", additionalProperties: true },
    }).pull() ?? []) as Record<string, unknown>[];
  }

  /**
   * The spaces of the profiles the root of `space` lists, as the owner reads
   * them once every write the server holds has reached the owner.
   */
  async function rosterOf(space: MemorySpace): Promise<string[]> {
    await runtime.idle();
    await ownerRuntime.storageManager.pullOpenSpacesToHead();
    const root = ownerRuntime.getSpaceCell(space).key("defaultPattern")
      .resolveAsCell();
    const listed = await root.key("participants" as never).asSchema({
      type: "array",
      items: { asCell: ["cell"] },
    }).pull() as Cell<unknown>[] | undefined;
    return (listed ?? []).map((each) => each.resolveAsCell().space);
  }

  /**
   * A profile `by` creates, named `name`, as a cell of `by`'s, with its
   * space: the joiner's by default. Each name has a creating host of its own.
   */
  async function profileOf(
    by: Runtime = runtime,
    name = "Grace",
  ): Promise<{ cell: Cell<unknown>; space: MemorySpace }> {
    const cell = by.getCellFromLink(
      await createProfileThroughHome(by, name, {
        hostCause: `profile host ${name}`,
      }),
    );
    await cell.sync();
    return { cell, space: cell.resolveAsCell().space };
  }

  /** The newest commit the server holds in `space`, as the joiner reads it. */
  async function headOf(space: MemorySpace): Promise<number> {
    await runtime.idle();
    const head = await runtime.storageManager.open(space).serverHeadSeq?.();
    if (head === undefined) throw new Error("No head is readable");
    return head;
  }

  /** Has `joinerHome` list `space`, of `kind`, in its catalog. */
  async function catalogue(
    joinerHome: Cell<unknown>,
    space: MemorySpace,
    kind: "fabrichat-room" | "loom",
  ): Promise<void> {
    sendEvent(joinerHome.key("registerSharedSpace" as never), {
      space,
      host: HOST,
      kind,
    });
    await runtime.idle();
  }

  /** Adds `profile` to the roster of the root of `space`, as `by`. */
  async function addToRoster(
    by: Runtime,
    space: MemorySpace,
    profile: Cell<unknown>,
  ): Promise<void> {
    const slot = by.getSpaceCell(space).key("defaultPattern");
    await slot.sync();
    const root = slot.resolveAsCell();
    const added = await callVerb(
      by,
      root.getAsNormalizedFullLink(),
      "addParticipant",
      { profile: profile.resolveAsCell().getAsLink() },
    );
    expect(added.status).toBe("settled");
    await by.idle();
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

      expect(joined).toEqual({
        decision: "registered",
        listed: true,
        accept: "sent",
      });
      expect(await recorded(joinerHome, "registered")).toEqual([{
        space,
        host: HOST,
        kind: "fabrichat-room",
        title: "Lunch",
        profile: profileSpace,
      }]);
      expect(await recorded(joinerHome, "accepted")).toEqual([
        { space, keepArchived: false },
      ]);
      expect(await rosterOf(space)).toEqual([profileSpace]);
    });

    it("lists the profile once, writing nothing in the space for a join made again", async () => {
      const space = await socialSpace("loom");
      const profile = await profileOf();
      const joinerHome = await home();
      const join = () =>
        joinSocialSpaceOf(
          runtime,
          joinerHome,
          joiner.did(),
          space,
          "loom",
          profile.space,
        );

      const first = await join();
      const listed = await headOf(space);
      const again = await join();
      const rejoined = await headOf(space);

      expect(first).toEqual({ decision: "registered", listed: true });
      expect(again).toEqual({ decision: "existing", listed: true });
      expect(await rosterOf(space)).toEqual([profile.space]);
      expect(rejoined).toBe(listed);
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

      expect(joined).toEqual({
        decision: "existing",
        listed: false,
        accept: "sent",
      });
      expect(await recorded(joinerHome, "accepted")).toEqual([
        { space, keepArchived: false },
      ]);
    });

    it("lists again a room the person archived, which an acceptance keeping archived entries leaves archived", async () => {
      const space = await socialSpace("fabrichat-room");
      const manager = await chatManager();
      const joinerHome = await home("given", manager);
      const join = () =>
        joinSocialSpaceOf(
          runtime,
          joinerHome,
          joiner.did(),
          space,
          "fabrichat-room",
        );
      expect(await join()).toEqual({
        decision: "registered",
        listed: false,
        accept: "sent",
      });
      const [listed] = (await chatsOf(manager)).rooms;
      expect(listed?.space).toBe(space);
      sendEvent(manager.key("forget" as never), {
        room: listed.room,
        revision: listed.revision,
        requestId: "forget",
      });
      expect(await chatsOf(manager)).toEqual({
        memberships: [{ space, state: "archived" }],
        rooms: [],
      });
      const room = runtime.getSpaceCell(space).key("defaultPattern")
        .resolveAsCell();

      expect(acceptRoom(joinerHome, room, { keepArchived: true })).toBe(true);
      const offered = await chatsOf(manager);
      const joined = await join();
      const rejoined = await chatsOf(manager);

      expect(offered).toEqual({
        memberships: [{ space, state: "archived" }],
        rooms: [],
      });
      expect(joined).toEqual({
        decision: "existing",
        listed: false,
        accept: "sent",
      });
      expect(rejoined.memberships).toEqual([{ space, state: "saved" }]);
      expect(rejoined.rooms.map((each) => each.space)).toEqual([space]);
    });

    it("returns `accept: missing` for a room whose Home has no chat manager `accept`, having registered it and listed the profile", async () => {
      const space = await socialSpace("fabrichat-room");
      const listed = await createProfileThroughHome(runtime, "Grace");
      const profile = runtime.getCellFromLink(listed);
      await profile.sync();
      const profileSpace = profile.resolveAsCell().space;
      const joinerHome = await home("none");

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
        profileSpace,
      );

      expect(joined).toEqual({
        decision: "registered",
        listed: true,
        accept: "missing",
      });
      expect(await recorded(joinerHome, "registered")).toEqual([
        expect.objectContaining({ space, kind: "fabrichat-room" }),
      ]);
      expect(await rosterOf(space)).toEqual([profileSpace]);
    });

    it("has the chat manager accept a room a conflict over the profile registered all the same", async () => {
      const space = await socialSpace("fabrichat-room", "Conflicted");
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
      );

      expect(joined).toEqual({
        decision: "conflict",
        registration: "existing",
        listed: false,
        accept: "sent",
      });
      expect(await recorded(joinerHome, "accepted")).toEqual([
        { space, keepArchived: false },
      ]);
    });

    it("has no chat manager accept a room whose registration conflict wrote nothing", async () => {
      const space = await socialSpace("fabrichat-room", "Refused");
      const joinerHome = await home();

      const joined = await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
      );

      expect(joined).toEqual({ decision: "conflict", listed: false });
      expect(await recorded(joinerHome, "accepted")).toEqual([]);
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

      expect(joined).toEqual({
        decision: "registered",
        listed: false,
        accept: "sent",
      });
      const [registration] = await recorded(joinerHome, "registered");
      expect(registration).toEqual(expect.objectContaining({ space }));
      expect(registration).not.toHaveProperty("profile");
      expect(await rosterOf(space)).toEqual([]);
    });

    it("registers a room with no title of its own under none, rather than the name it shows", async () => {
      const space = await socialSpace(
        "fabrichat-room",
        "Direct chat",
        "WRITE",
        true,
      );
      const joinerHome = await home();

      await joinSocialSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
        "fabrichat-room",
      );

      const [registration] = await recorded(joinerHome, "registered");
      expect(registration).toEqual(expect.objectContaining({ space }));
      expect(registration).not.toHaveProperty("title");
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
      const space = await socialSpace("fabrichat-room", "Lunch", "none");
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

  describe("joinVisitedSpaceOf()", () => {
    it("lists a Loom Home's catalog holds no entry for, with Home's first profile on its roster, and tells the chat manager of its conversation", async () => {
      const space = await socialSpace("loom");
      const profile = await profileOf();
      const joinerHome = await home("recording", undefined, {
        profiles: [profile.cell],
      });

      const visit = await joinVisitedSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
      );

      expect(await recorded(joinerHome, "registered")).toEqual([{
        space,
        host: HOST,
        kind: "loom",
        title: "Lunch",
        profile: profile.space,
      }]);
      expect(await rosterOf(space)).toEqual([profile.space]);
      expect(await recorded(joinerHome, "joined")).toEqual([
        { space, container: space },
      ]);
      expect(visit).toEqual({
        joined: { decision: "registered", listed: true },
        decision: "sent",
      });
    });

    it("lists a room Home's catalog holds no entry for, having the chat manager accept it before telling it of the visit", async () => {
      const space = await socialSpace("fabrichat-room");
      const joinerHome = await home();

      const visit = await joinVisitedSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
      );

      expect(
        (await recorded(joinerHome, "registered")).map(({ space, kind }) => ({
          space,
          kind,
        })),
      ).toEqual([{ space, kind: "fabrichat-room" }]);
      expect(await recorded(joinerHome, "accepted")).toEqual([
        { space, keepArchived: false },
      ]);
      expect(await recorded(joinerHome, "joined")).toEqual([{ space }]);
      expect(visit).toEqual({
        joined: { decision: "registered", listed: false, accept: "sent" },
        decision: "sent",
      });
    });

    it("tells the chat manager of the room a space declares when joining the space fails, and then rejects with the failure", async () => {
      const space = await socialSpace("fabrichat-room");
      const joinerHome = await home();
      // The kind is unreadable the first time it is asked for, which is when
      // the join reads it, and readable after, when the room's vetting does.
      const spaceKind = runtime.spaceKind.bind(runtime);
      let asked = 0;
      using _kind = stub(
        runtime,
        "spaceKind",
        (of) =>
          asked++ === 0
            ? Promise.reject(new Error("The kind is unreadable"))
            : spaceKind(of),
      );

      const visit = joinVisitedSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
      );

      await expect(visit).rejects.toThrow("The kind is unreadable");
      expect(await recorded(joinerHome, "joined")).toEqual([{ space }]);
      expect(await recorded(joinerHome, "registered")).toEqual([]);
    });

    it("lists nothing, sends nothing and throws nothing for a room or a Loom the visitor cannot read", async () => {
      const room = await socialSpace("fabrichat-room", "Lunch", "none");
      const loom = await socialSpace("loom", "Lunch", "none");
      const joinerHome = await home();

      const visits = [
        await joinVisitedSpaceOf(runtime, joinerHome, joiner.did(), room),
        await joinVisitedSpaceOf(runtime, joinerHome, joiner.did(), loom),
      ];

      expect(await recorded(joinerHome, "registered")).toEqual([]);
      expect(await recorded(joinerHome, "accepted")).toEqual([]);
      expect(await recorded(joinerHome, "joined")).toEqual([]);
      expect(visits).toEqual([0, 1].map(() => ({
        joined: { decision: "recipient-access-refused" },
        decision: "recipient-access-refused",
      })));
    });

    it("opens no space for a visit to a space Home's catalog lists, beyond the visited one", async () => {
      const others = [
        await socialSpace("fabrichat-room"),
        await socialSpace("loom"),
        await socialSpace("fabrichat-room"),
      ];
      const space = await socialSpace("fabrichat-room");
      // A Home lists the visited space and the others, then is visited.
      const visitListed = async (joinerHome: Cell<unknown>) => {
        for (const listed of [...others, space]) {
          sendEvent(joinerHome.key("registerSharedSpace" as never), {
            space: listed,
            host: HOST,
            kind: "fabrichat-room",
          });
        }
        await runtime.idle();
        const before = new Set(runtime.storageManager.openedSpaces?.());
        const visit = await joinVisitedSpaceOf(
          runtime,
          joinerHome,
          joiner.did(),
          space,
        );
        await runtime.idle();
        return {
          visit,
          opened: (runtime.storageManager.openedSpaces?.() ?? []).filter(
            (each) => !before.has(each),
          ),
        };
      };

      // Of Home's catalog, a visit reads only the visited space's entry. The
      // space itself is vetted for listing the user on its roster, whether
      // or not there is a chat manager to tell of the room it declares, so
      // the second visit finds it open already.
      const unmanaged = await visitListed(await home("none"));
      const joinerHome = await home();
      const managed = await visitListed(joinerHome);

      expect(unmanaged).toEqual({
        visit: { listed: "no-profile", decision: "no-chat-manager" },
        opened: [space],
      });
      expect(managed).toEqual({
        visit: { listed: "no-profile", decision: "sent" },
        opened: [],
      });
      expect(await recorded(joinerHome, "accepted")).toEqual([]);
      expect(await recorded(joinerHome, "joined")).toEqual([{ space }]);
    });

    it("opens no space Home's catalog lists besides the one visited", async () => {
      const others = [
        await socialSpace("fabrichat-room"),
        await socialSpace("loom"),
        await socialSpace("fabrichat-room"),
      ];
      const space = await socialSpace("fabrichat-room");
      const joinerHome = await home();
      for (const other of others) {
        sendEvent(joinerHome.key("registerSharedSpace" as never), {
          space: other,
          host: HOST,
          kind: "fabrichat-room",
        });
      }
      await runtime.idle();
      const listed = await joinerHome.key("sharedSpaceCatalog" as never)
        .key("entries" as never).pull() as Record<string, unknown>;
      const before = new Set(runtime.storageManager.openedSpaces?.());

      await joinVisitedSpaceOf(runtime, joinerHome, joiner.did(), space);
      await runtime.idle();

      expect(Object.keys(listed).sort()).toEqual([...others].sort());
      expect(
        (runtime.storageManager.openedSpaces?.() ?? []).filter((each) =>
          !before.has(each)
        ),
      ).toEqual([space]);
    });

    it("joins nothing again for a room the chat manager lists, writing nothing in the room's space, where the first visit listed it", async () => {
      const space = await socialSpace("fabrichat-room");
      const profile = await profileOf();
      const manager = await chatManager();
      const joinerHome = await home("given", manager, {
        catalog: "given",
        profiles: [profile.cell],
      });
      const unvisited = await headOf(space);

      const first = await joinVisitedSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
      );
      const listed = await headOf(space);
      const again = await joinVisitedSpaceOf(
        runtime,
        joinerHome,
        joiner.did(),
        space,
      );
      const revisited = await headOf(space);

      expect(listed).toBeGreaterThan(unvisited);
      expect(revisited).toBe(listed);
      expect(
        (await recorded(joinerHome, "registered")).map((each) => each.space),
      ).toEqual([space]);
      expect((await chatsOf(manager)).memberships).toEqual([
        { space, state: "saved" },
      ]);
      expect(first).toEqual({
        joined: { decision: "registered", listed: true, accept: "sent" },
        decision: "sent",
      });
      expect(again).toEqual({ listed: "found", decision: "sent" });
    });

    describe("for a space Home's catalog holds", () => {
      for (const kind of ["fabrichat-room", "loom"] as const) {
        it(`lists the user on the roster of a \`${kind}\` space that misses them, and writes nothing there on the next visit`, async () => {
          const space = await socialSpace(kind);
          const profile = await profileOf();
          const joinerHome = await home("none", undefined, {
            profiles: [profile.cell],
          });
          await catalogue(joinerHome, space, kind);
          const unvisited = await headOf(space);

          const first = await joinVisitedSpaceOf(
            runtime,
            joinerHome,
            joiner.did(),
            space,
          );
          const listed = await headOf(space);
          const roster = await rosterOf(space);
          const again = await joinVisitedSpaceOf(
            runtime,
            joinerHome,
            joiner.did(),
            space,
          );
          const revisited = await headOf(space);

          expect(first).toEqual({
            listed: "added",
            decision: "no-chat-manager",
          });
          expect(roster).toEqual([profile.space]);
          expect(listed).toBeGreaterThan(unvisited);
          expect(again).toEqual({
            listed: "found",
            decision: "no-chat-manager",
          });
          expect(await rosterOf(space)).toEqual([profile.space]);
          expect(revisited).toBe(listed);
          expect(
            (await recorded(joinerHome, "registered")).map((each) =>
              each.space
            ),
          ).toEqual([space]);
        });
      }

      it("lists the user on a Loom's own roster, which its chat room lists, and writes nothing there on the next visit", async () => {
        const space = await ownerRuntime.createSpace({
          grants: { [joiner.did()]: "WRITE" },
          spaceKind: "loom",
        });
        const loom = await placeRoot(
          { runtime: ownerRuntime, identity: owner },
          space,
          await resolveLocalProgram(
            ownerRuntime.harness.resolve.bind(ownerRuntime.harness),
            { root: PATTERNS, main: `${PATTERNS}system/loom/main.tsx` },
          ),
        );
        const ensured = await callVerb(
          ownerRuntime,
          loom.getAsNormalizedFullLink(),
          "ensureChatRoom",
          {},
        );
        expect(ensured.status).toBe("settled");
        const profile = await profileOf();
        const joinerHome = await home("none", undefined, {
          profiles: [profile.cell],
        });
        await catalogue(joinerHome, space, "loom");
        const unvisited = await headOf(space);

        const first = await joinVisitedSpaceOf(
          runtime,
          joinerHome,
          joiner.did(),
          space,
        );
        const listed = await headOf(space);
        const again = await joinVisitedSpaceOf(
          runtime,
          joinerHome,
          joiner.did(),
          space,
        );
        const revisited = await headOf(space);
        const chat = await loom.asSchema({
          type: "object",
          properties: { chatRoom: { type: "unknown", asCell: ["cell"] } },
        }).key("chatRoom").pull();
        const chatParticipants = await chat!.resolveAsCell().asSchema({
          type: "object",
          properties: {
            participants: {
              type: "array",
              items: { type: "unknown", asCell: ["cell"] },
            },
          },
        }).key("participants").pull();

        expect(first).toEqual({ listed: "added", decision: "no-chat-manager" });
        expect(again).toEqual({ listed: "found", decision: "no-chat-manager" });
        expect(await rosterOf(space)).toEqual([profile.space]);
        expect(
          (chatParticipants ?? []).map((each) => each.resolveAsCell().space),
        ).toEqual([profile.space]);
        expect(listed).toBeGreaterThan(unvisited);
        expect(revisited).toBe(listed);
      });

      it("adds nothing to the roster of a space the user can only read, or cannot open", async () => {
        const readable = await socialSpace("loom", "Lunch", "READ");
        const closed = await socialSpace("fabrichat-room", "Lunch", "none");
        const profile = await profileOf();
        const joinerHome = await home("none", undefined, {
          profiles: [profile.cell],
        });
        await catalogue(joinerHome, readable, "loom");
        await catalogue(joinerHome, closed, "fabrichat-room");
        const unvisited = await headOf(readable);

        const visits = [
          await joinVisitedSpaceOf(runtime, joinerHome, joiner.did(), readable),
          await joinVisitedSpaceOf(runtime, joinerHome, joiner.did(), closed),
        ];

        expect(visits).toEqual([0, 1].map(() => ({
          listed: "recipient-access-refused",
          decision: "no-chat-manager",
        })));
        expect(await rosterOf(readable)).toEqual([]);
        expect(await rosterOf(closed)).toEqual([]);
        expect(await headOf(readable)).toBe(unvisited);
      });

      it("adds none of the user's profiles to a roster listing one of them that is not the one Home puts first", async () => {
        const space = await socialSpace("loom");
        const first = await profileOf(runtime, "Grace");
        const second = await profileOf(runtime, "Grace Hopper");
        const joinerHome = await home("none", undefined, {
          profiles: [first.cell, second.cell],
        });
        await catalogue(joinerHome, space, "loom");
        await addToRoster(runtime, space, second.cell);
        const unvisited = await headOf(space);

        const visit = await joinVisitedSpaceOf(
          runtime,
          joinerHome,
          joiner.did(),
          space,
        );

        expect(visit).toEqual({ listed: "found", decision: "no-chat-manager" });
        expect(await rosterOf(space)).toEqual([second.space]);
        expect(await headOf(space)).toBe(unvisited);
      });

      it("opens no space but the visited one where the roster lists the user, the profiles it lists being in spaces of their own", async () => {
        const space = await socialSpace("loom");
        const profile = await profileOf();
        await addToRoster(runtime, space, profile.cell);
        const owners = await profileOf(ownerRuntime, "Ada");
        await addToRoster(ownerRuntime, space, owners.cell);
        const joinerHome = await home("none", undefined, {
          profiles: [profile.cell],
        });
        await catalogue(joinerHome, space, "loom");
        // A runtime of the joiner's that has read Home and the profile it
        // lists, as a shell's has by the time it shows a piece, and nothing
        // of the visited space.
        const visiting = runtimeAs(joiner);
        const visitingHome = visiting.getCellFromLink(
          joinerHome.getAsNormalizedFullLink(),
        );
        await visitingHome.sync();
        await visiting.getCellFromLink(profile.cell.getAsNormalizedFullLink())
          .resolveAsCell().sync();
        const before = new Set(visiting.storageManager.openedSpaces?.());

        const visit = await joinVisitedSpaceOf(
          visiting,
          visitingHome,
          joiner.did(),
          space,
        );
        await visiting.idle();
        const opened = (visiting.storageManager.openedSpaces?.() ?? []).filter(
          (each) => !before.has(each),
        );

        expect(visit).toEqual({ listed: "found", decision: "no-chat-manager" });
        expect(opened).toEqual([space]);
        expect(await rosterOf(space)).toEqual([profile.space, owners.space]);
      });

      it("returns `no-profile`, adding nothing, where Home lists no profile", async () => {
        const space = await socialSpace("fabrichat-room");
        const joinerHome = await home("none");
        await catalogue(joinerHome, space, "fabrichat-room");
        const unvisited = await headOf(space);

        const visit = await joinVisitedSpaceOf(
          runtime,
          joinerHome,
          joiner.did(),
          space,
        );

        expect(visit).toEqual({
          listed: "no-profile",
          decision: "no-chat-manager",
        });
        expect(await rosterOf(space)).toEqual([]);
        expect(await headOf(space)).toBe(unvisited);
      });
    });
  });
});
