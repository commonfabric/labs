/**
 * The real FabriChat manager, creating rooms in spaces of their own, each its
 * space's root, in a space that declares itself a `fabrichat-room`. Which
 * space a room lives in, what that space's root is, and what kind the space
 * declares are things a pattern can't read, so they are checked here, against
 * a runtime and storage of the test's own; `../system/fabrichat/creation.test.tsx`
 * covers the rest of what the manager does with the rooms it creates.
 */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { Identity } from "@commonfabric/identity";
import { aclDocId } from "@commonfabric/memory/acl";
import {
  type Cell,
  inSpaceRootCause,
  isCell,
  Runtime,
} from "@commonfabric/runner";
import {
  markRendererTrustedEvent,
  reviewedActionProvenance,
} from "@commonfabric/runner/cfc";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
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

import { writeCounterpartProfile } from "./counterpart-fixture.ts";
import { writeOwnProfile } from "./own-profile-fixture.ts";

const signer = await Identity.fromPassphrase("fabrichat-manager");
const home = signer.did();

// Someone with a profile of their own, whom the user starts a direct chat with.
const bob = await Identity.fromPassphrase("fabrichat-manager bob");
const BOB = bob.did();

// A stand-in for a principal, a base58btc key as a principal's is.
const CAROL = "did:key:z6MkCaro1";

const MANAGER_PATH = fromFileUrl(
  new URL("../system/fabrichat/manager.tsx", import.meta.url),
);

// The patterns package, which the manager's imports reach across.
const PATTERNS = fromFileUrl(new URL("..", import.meta.url));

const RESULT_CAUSE = "fabrichat manager";

// The reviewed action a start is admitted from, as
// `../system/fabrichat/schemas.tsx` names it.
const START_ACTION = { surface: "ChatStartSurface", action: "ChatStart" };

/**
 * `event` as a click on the manager's start control delivers it: carrying the
 * reviewed action, and marked as the renderer marks a click it delivers.
 */
const startClick = (
  event: Record<string, unknown>,
): Record<string, unknown> => {
  const click = {
    type: "click",
    ...event,
    provenance: reviewedActionProvenance("dom", START_ACTION),
  };
  markRendererTrustedEvent(click);
  return click;
};

// A stand-in for this user's `#profile`, labeled because a room's participants
// link only a document that carries a label. It names no principal, so it is
// no one's own profile; a test that needs the user's own writes one with
// `writeOwnProfile()`.
const profileSchema = {
  type: "object",
  properties: { name: { type: "string" } },
  ifc: { addIntegrity: ["fabrichat-test-profile"] },
  // deno-lint-ignore no-explicit-any
} as any;

// Reads a room's participants as links, not copies.
const participantListSchema = {
  type: "array",
  items: { type: "unknown", asCell: ["cell"] },
  // deno-lint-ignore no-explicit-any
} as any;

// Reads an index entry with its room as a link, not a copy.
const entryListSchema = {
  type: "array",
  items: {
    type: "object",
    properties: {
      room: { type: "unknown", asCell: ["cell"] },
      kind: { type: "string" },
      counterpart: { type: "string" },
    },
  },
  // deno-lint-ignore no-explicit-any
} as any;

describe("fabrichat-manager", () => {
  let server: ReturnType<typeof newLoopbackServer>;
  let storageManager: EmulatedStorageManager;
  let runtime: Runtime;

  beforeEach(() => {
    server = newLoopbackServer();
    storageManager = EmulatedStorageManager.connectTo(server, { as: signer });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager,
    });
  });

  afterEach(async () => {
    // Let the rooms the tests created finish starting before the replicas
    // close under them.
    await runtime?.idle();
    await storageManager?.synced();
    await runtime?.dispose();
    await storageManager?.close();
    await server?.close();
  });

  // Starts the manager, and returns a way to send it an event and wait for
  // the event's effect.
  const startManager = async () => {
    // The manager's core, given a profile of its own: `#profile` resolves
    // nothing here, and a manager starts no chat without one.
    const program = {
      ...await resolveLocalProgram(
        (resolver) => runtime.harness.resolve(resolver),
        { main: MANAGER_PATH, root: PATTERNS },
      ),
      mainExport: "FabriChatManagerCore",
    };
    const tx = runtime.edit();
    const pattern = await runtime.patternManager.compilePattern(program, {
      space: home,
      tx,
    });
    const profile = runtime.getCell<{ name: string }>(
      home,
      "profile",
      profileSchema,
      tx,
    );
    profile.set({ name: "Tester" });
    const resultCell = runtime.getCell<Record<string, unknown>>(
      home,
      RESULT_CAUSE,
      undefined,
      tx,
    );
    const manager = runtime.run(
      tx,
      // deno-lint-ignore no-explicit-any
      pattern as any,
      { sessionProfile: profile },
      resultCell,
    );
    runtime.prepareTxForCommit(tx);
    expect((await tx.commit().settled).error).toBeUndefined();
    await manager.pull();
    const send = async (stream: string, event: Record<string, unknown>) => {
      const sendTx = runtime.edit();
      manager.withTx(sendTx).key(stream).send(
        stream === "openDirect" || stream === "createGroup"
          ? startClick(event)
          : event,
      );
      expect((await sendTx.commit().settled).error).toBeUndefined();
      await runtime.idle();
      await manager.pull();
    };
    const bobProfile = runtime.getCellFromLink(
      await writeCounterpartProfile(server, bob, "Bob"),
    );
    const rooms = () =>
      // deno-lint-ignore no-explicit-any
      manager.key("rooms").asSchema(entryListSchema).get() as any[];
    return { manager, send, rooms, profile, bobProfile };
  };

  it("reads a chip's `target.name`, arriving as the link to a profile, as that profile's cell", async () => {
    const { send, manager } = await startManager();
    // The test's own profile, labeled as representing the principal the
    // manager runs for.
    const own = await writeOwnProfile(runtime, home, "own profile", "Tester");
    const link = own.toSigilLinkOrNull();
    if (link === null) throw new Error("The profile has no link.");

    // A bound target property crosses from the page as the link to its cell,
    // which is what the worker hands the stream; text in its place names no
    // one.
    await send("openDirect", { requestId: "d-linked", target: { name: link } });
    await send("openDirect", {
      requestId: "d-text",
      target: { name: "Tester" },
    });
    const requests = manager.key("requests").get() as Record<
      string,
      unknown
    >;
    expect(requests["d-linked"]).toMatchObject({
      status: "refused",
      reason: "The counterpart is this user.",
    });
    expect(requests["d-text"]).toMatchObject({
      status: "refused",
      reason: "The counterpart is not a principal.",
    });
  });

  it("creates each room as its space's root, at the address the space's genesis reserves for one", async () => {
    const { send, rooms, bobProfile } = await startManager();

    await send("openDirect", {
      requestId: "d-1",
      counterpart: BOB,
      profile: bobProfile,
    });
    await send("createGroup", {
      requestId: "g-1",
      title: "Team",
      members: [],
    });
    const listed = rooms();
    expect(listed.length).toBe(2);
    for (const entry of listed) {
      const room = entry.room.resolveAsCell();
      const space = room.getAsNormalizedFullLink().space;
      // Read as a host vetting an offer of the room reads it: the space's
      // root, as its space cell links it.
      const root = await runtime.getSpaceCell(space).key("defaultPattern")
        .pull();
      if (!isCell(root)) throw new Error("The room's space has no root.");
      expect(root.space).toBe(space);
      expect(root.getAsNormalizedFullLink().path).toEqual([]);
      expect(root.equalLinks(runtime.getCell(space, inSpaceRootCause(space))))
        .toBe(true);
      expect(root.equalLinks(room)).toBe(true);
    }
  });

  it("lists this user among the participants of each room it creates", async () => {
    const { send, rooms, profile, bobProfile } = await startManager();

    await send("openDirect", {
      requestId: "d-1",
      counterpart: BOB,
      profile: bobProfile,
    });
    await send("createGroup", {
      requestId: "g-1",
      title: "Team",
      members: [],
    });
    const listed = rooms();
    expect(listed.length).toBe(2);
    for (const entry of listed) {
      const room = entry.room.resolveAsCell();
      await room.pull();
      const participants = room.key("participants")
        .asSchema(participantListSchema).get() as Cell<unknown>[];
      const expected = entry.kind === "direct"
        ? [profile, bobProfile]
        : [profile];
      expect(participants.length).toBe(expected.length);
      for (const one of expected) {
        expect(participants.some((known) => known.equalLinks(one))).toBe(true);
      }
    }
  });

  it("declares each room's space a `fabrichat-room`", async () => {
    const { send, rooms, bobProfile } = await startManager();

    await send("openDirect", {
      requestId: "d-1",
      counterpart: BOB,
      profile: bobProfile,
    });
    await send("createGroup", {
      requestId: "g-1",
      title: "Team",
      members: [],
    });
    const spaces = rooms().map((entry) =>
      entry.room.getAsNormalizedFullLink().space
    );
    expect(spaces.length).toBe(2);
    for (const space of spaces) {
      expect(await runtime.spaceKind(space)).toBe("fabrichat-room");
    }
  });

  it("creates each room in a space of its own that grants its creator, and a direct room's counterpart, alone", async () => {
    const { send, rooms, bobProfile } = await startManager();

    await send("openDirect", {
      requestId: "d-1",
      counterpart: BOB,
      profile: bobProfile,
    });
    await send("createGroup", {
      requestId: "g-1",
      title: "Team",
      members: [],
    });
    const spaces = rooms().map((entry) =>
      entry.room.getAsNormalizedFullLink().space
    );
    expect(spaces.length).toBe(2);
    expect(spaces).not.toContain(home);
    expect(spaces[0]).not.toBe(spaces[1]);

    // This user holds OWNER, and so does a direct room's counterpart, and no
    // one else holds anything.
    const aclOf = async (space: string) =>
      (await server.readDocument(
        space as Parameters<typeof server.readDocument>[0],
        aclDocId(space) as Parameters<typeof server.readDocument>[1],
      ))?.value;
    const spaceOf = (kind: string) =>
      rooms().find((entry) => entry.kind === kind).room
        .getAsNormalizedFullLink().space;
    expect(await aclOf(spaceOf("direct"))).toEqual({
      [home]: "OWNER",
      [BOB]: "OWNER",
    });
    expect(await aclOf(spaceOf("group"))).toEqual({
      [home]: "OWNER",
    });
  });

  it("refuses a group naming other members, telling the person to update their app, and creates no space", async () => {
    const { send, manager, rooms } = await startManager();

    await send("createGroup", {
      requestId: "g-1",
      title: "Team",
      members: [CAROL],
    });
    const requests = manager.key("requests").get() as Record<
      string,
      unknown
    >;
    expect(requests["g-1"]).toMatchObject({
      status: "refused",
      reason:
        "This app can't start a group this way. Update the app, then create the group and add people to it.",
    });
    expect(rooms()).toEqual([]);
  });
});
