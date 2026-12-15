/**
 * FabriChat's rooms under an enforced access list, across runtimes and under
 * either server-execution posture: a manager creates each room in a space of
 * its own and joins its user to it, and the room's members, and no one else,
 * can read it.
 *
 * Four sessions share the harness's space, where the manager lives: the
 * starter, who creates the rooms; a member of the access-test rooms; a
 * stranger, named in none; and an invited sender with a room of their own. A
 * group's space grants its starter alone at creation, and the starter then
 * grants the member, as offering them its space does; a direct room's space
 * grants its counterpart at creation, and the start, which names them by their
 * profile, lists them among its participants. Either way the member reads the
 * room, and the stranger's read is refused.
 * `fabrichat-manager.test.ts` checks the access list each room's space holds.
 *
 * No toolshed or browser required (Deno workers + in-process storage server).
 */

import { expect } from "@std/expect";
import { join } from "@std/path";
import type { FabricValue } from "@commonfabric/data-model";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { PROFILE_SPACE_GRANTS } from "./counterpart-fixture.ts";
import {
  MultiRuntimeHarness,
  type MultiRuntimeSession,
  type PieceAddress,
} from "./multi-runtime-harness.ts";

const PROGRAM_PATH = join(
  import.meta.dirname!,
  "fixtures",
  "fabrichat-spaces",
  "main.tsx",
);
const ROOT_PATH = join(import.meta.dirname!, "..");
const PROFILE_HOLDER_PATH = join(
  import.meta.dirname!,
  "fixtures",
  "fabrichat-room-profile-wish",
  "main.tsx",
);

/** Returns the CFC write gate's refusal count in one runtime. */
function writeRefusals(
  counts: Record<string, Record<string, { total: number }> | number>,
): number {
  const cfc = counts.cfc;
  return typeof cfc === "object" ? cfc["write-policy-gate"]?.total ?? 0 : 0;
}

// The reviewed action a start is admitted from, as
// `../system/fabrichat/schemas.tsx` names it.
const START_ACTION = { surface: "ChatStartSurface", action: "ChatStart" };

describe("fabrichat spaces across runtimes", () => {
  let harness: MultiRuntimeHarness;
  let starter: MultiRuntimeSession;
  let member: MultiRuntimeSession;
  let stranger: MultiRuntimeSession;
  let invited: MultiRuntimeSession;

  /** The member's own profile, which anyone can read. */
  let memberProfile: FabricValue;

  beforeAll(async () => {
    harness = await MultiRuntimeHarness.create({
      programPath: PROGRAM_PATH,
      rootPath: ROOT_PATH,
      sessions: [
        "fabrichat-spaces-starter",
        "fabrichat-spaces-member",
        "fabrichat-spaces-stranger",
        "fabrichat-spaces-invited-sender",
      ],
      aclMode: "enforce",
    });
    [starter, member, stranger, invited] = harness.sessions;
    memberProfile = await member.createOwnProfile(
      "Member",
      PROFILE_SPACE_GRANTS,
    );
    await harness.settle();
  });

  afterAll(async () => {
    await harness?.dispose();
  });

  /**
   * Has the starter send `event` on the manager's `stream` from its reviewed
   * start control, checks that the request was done and that the room it
   * produced lists the starter, and whoever's profile named `counterpart` the
   * event names, and no one else, and returns that room's address.
   */
  async function start(
    stream: "openDirect" | "createGroup",
    event: Record<string, FabricValue> & { requestId: string },
    counterpart?: string,
  ): Promise<PieceAddress> {
    await starter.send(stream, event, START_ACTION);
    await harness.settle();
    expect(await starter.read(["requests", event.requestId, "status"]))
      .toBe("done");
    const room = await starter.link([
      "requests",
      event.requestId,
      "entry",
      "room",
    ]);
    // The room starts with no participants, and holds no messages whose
    // authors it would add, so those it lists are the starter's join and the
    // counterpart's, which either may precede. Under server execution each
    // join is an event the served start leads to, which commits in a later
    // wave than the start's own, and `settle()` waits only for the start's; so
    // the wait is for the room to list as many, and the assertions then say
    // who.
    const expected = [
      "Starter",
      ...(counterpart === undefined ? [] : [counterpart]),
    ].toSorted();
    const listed = async () =>
      await starter.read(["participants", "length"], {
        piece: room,
      }) as number;
    await harness.settleUntil(async () => (await listed()) >= expected.length);
    expect(await listed()).toBe(expected.length);
    const names = await Promise.all(
      expected.map((_, index) =>
        starter.read(["participants", index, "name"], { piece: room })
      ),
    );
    expect(names.toSorted()).toEqual(expected);
    return room;
  }

  it("lets a group room's member read it, and refuses a stranger", async () => {
    const room = await start("createGroup", {
      requestId: "g-1",
      title: "Team",
      members: [],
    });
    await starter.grantOwner(room.space, member.identity.did());

    expect(room.space).not.toBe(harness.spaceDid);
    expect(await member.read(["about", "title"], { piece: room }))
      .toBe("Team");
    await expect(stranger.read(["about", "title"], { piece: room })).rejects
      .toThrow(`lacks READ on space ${room.space}`);
  });

  it("reads a group room's message count through the manager's link, and starts a room after it", async () => {
    // The link is part of every manager handler's declared reads, so a room
    // started with one already listed shows that the link reaches nothing a
    // served handler may not read.
    const counted = await start("createGroup", {
      requestId: "g-count",
      title: "Counted",
      members: [],
    });
    await starter.grantOwner(counted.space, member.identity.did());

    expect(
      await starter.read([
        "requests",
        "g-count",
        "entry",
        "room",
        "messages",
        "count",
      ]),
    ).toBe(0);
    // The member, who started nothing, reads the same count through the
    // starter's manager, in either posture.
    expect(
      await member.read([
        "requests",
        "g-count",
        "entry",
        "room",
        "messages",
        "count",
      ]),
    ).toBe(0);
    const next = await start("createGroup", {
      requestId: "g-count-next",
      title: "Counted next",
      members: [],
    });
    await starter.grantOwner(next.space, member.identity.did());
    // And raw, through the room the member has read nothing of.
    expect(
      await member.readRaw([
        "requests",
        "g-count-next",
        "entry",
        "room",
        "messages",
        "count",
      ]),
    ).toBe(0);
  });

  it("tells a group room's member they may offer its space, and a direct room's counterpart they may not", async () => {
    const group = await start("createGroup", {
      requestId: "g-offer",
      title: "Offered team",
      members: [],
    });
    await starter.grantOwner(group.space, member.identity.did());
    const direct = await start("openDirect", {
      requestId: "d-offer",
      counterpart: member.identity.did(),
      profile: memberProfile,
    }, "Member");

    // A member granted the group's space holds OWNER, so a group room's views say
    // they may offer its space to someone, and a direct room's, which keeps
    // its two members, say they may not.
    await harness.settleUntil(async () =>
      (await member.read(["$VIEWS", "room", "canAdd"], { piece: group })) ===
        true
    );
    expect(
      await member.read(["$VIEWS", "room", "canAdd"], { piece: group }),
    ).toBe(true);
    expect(
      await member.read(["$VIEWS", "room", "canAdd"], { piece: direct }),
    ).toBe(false);
  });

  it("lets a direct room's counterpart read it, and refuses a stranger", async () => {
    const room = await start("openDirect", {
      requestId: "d-1",
      counterpart: member.identity.did(),
      profile: memberProfile,
    }, "Member");

    expect(room.space).not.toBe(harness.spaceDid);
    expect(await member.read(["about", "kind"], { piece: room }))
      .toBe("direct");
    await expect(stranger.read(["about", "kind"], { piece: room })).rejects
      .toThrow(`lacks READ on space ${room.space}`);
  });

  it("lets an invited member send through the manager-created root room", async () => {
    const refusalsBefore = await Promise.all(
      [starter, invited].map(async (session) =>
        writeRefusals(await session.loggerCounts())
      ),
    );
    const profile = await invited.createOwnProfile(
      "Invited member",
      PROFILE_SPACE_GRANTS,
    );
    const room = await start("openDirect", {
      requestId: "d-member-send",
      counterpart: invited.identity.did(),
      profile,
    }, "Invited member");
    // Open the room before selecting a profile, which the room listing it
    // among its participants does not do for them. The same session's existing
    // room must pick up that selection when its member sends.
    expect(await invited.read(["about", "kind"], { piece: room })).toBe(
      "direct",
    );
    expect(await invited.read(["messages", "count"], { piece: room })).toBe(0);
    expect(await invited.read(["canSend"], { piece: room })).toBe(false);

    await invited.client().call("createPiece", {
      programPath: PROFILE_HOLDER_PATH,
      rootPath: ROOT_PATH,
    });
    await invited.send("holdProfile", { profile });
    await harness.settle();
    await invited.client().call("selectProfile", { path: ["profile"] });
    await harness.settle();
    await harness.settleUntil(async () =>
      (await invited.read(["canSend"], { piece: room })) === true
    );
    expect(await invited.read(["canSend"], { piece: room })).toBe(true);
    await invited.send(
      "sendMessage",
      {
        body: "A message from the invited member",
      },
      { surface: "ChatSendSurface", action: "ChatSend" },
      { piece: room },
    );
    await harness.settle();
    expect(await invited.read(["messages", "count"], { piece: room })).toBe(1);
    expect(
      await starter.read(["messages", "latest", "messages", 0, "body"], {
        piece: room,
      }),
    ).toBe("A message from the invited member");
    expect(
      await invited.link([
        "messages",
        "latest",
        "messages",
        0,
        "authorProfile",
      ], { piece: room }),
    ).toEqual(await invited.link(["profile"]));
    const refusalsAfter = await Promise.all(
      [starter, invited].map(async (session) =>
        writeRefusals(await session.loggerCounts())
      ),
    );
    expect(refusalsAfter).toEqual(refusalsBefore);
  });
});
