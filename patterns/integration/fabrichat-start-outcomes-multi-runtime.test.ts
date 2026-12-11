/**
 * A FabriChat manager's `startOutcomes` across two sessions of its one user,
 * as in a home space: a start's outcome is shown in the session that sent it
 * and in no other, and a start sent again under its id from the other
 * session is shown its outcome there, as a copy that session holds itself,
 * and creates nothing. A client that draws natively reads it through the
 * manager's `chats` view. The person has a Home stand-in, which holds their
 * profile and their manager.
 *
 * No toolshed or browser required (Deno workers + in-process storage server).
 */

import { expect } from "@std/expect";
import { join } from "@std/path";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";
import {
  MultiRuntimeHarness,
  type MultiRuntimeSession,
} from "./multi-runtime-harness.ts";

const PROGRAM_PATH = join(
  import.meta.dirname!,
  "fixtures",
  "fabrichat-add-offer",
  "main.tsx",
);
const ROOT_PATH = join(import.meta.dirname!, "..");

// The reviewed action a start is admitted from, as
// `../system/fabrichat/schemas.tsx` names it.
const START_ACTION = { surface: "ChatStartSurface", action: "ChatStart" };

// Where a client that draws natively reads the manager's facts.
const VIEW = ["chatManager", "$VIEWS", "chats"];

describe("fabrichat start outcomes across sessions", () => {
  let harness: MultiRuntimeHarness;
  let first: MultiRuntimeSession;
  let second: MultiRuntimeSession;

  beforeAll(async () => {
    harness = await MultiRuntimeHarness.create({
      programPath: PROGRAM_PATH,
      rootPath: ROOT_PATH,
      sessions: ["fabrichat-start-outcomes-first"],
      aclMode: "enforce",
    });
    [first] = harness.sessions;
    // A manager starts no chat for a person with no profile.
    await first.send("createProfile", { name: "Ada" });
    await harness.settle();
    second = await harness.addSession({
      label: "fabrichat-start-outcomes-second",
      identity: first.identity,
    });
    await harness.settle();
  });

  afterAll(async () => {
    await harness?.dispose();
  });

  it("shows a start's outcome in the session that sent it, and in no other", async () => {
    await first.send(
      "createGroup",
      { requestId: "g-1", title: "Team", members: [] },
      START_ACTION,
    );
    await harness.settleUntil(async () =>
      (await first.read([...VIEW, "startOutcomes", 0, "requestId"])) === "g-1"
    );
    expect(await first.read([...VIEW, "startOutcomes", 0, "outcome", "status"]))
      .toBe("done");

    // The control for the absence below: the other session holds the
    // request's outcome, so its own list is read after the start landed.
    await harness.settleUntil(async () =>
      (await second.read([...VIEW, "requests", "g-1", "status"])) === "done"
    );
    expect(await second.read([...VIEW, "startOutcomes"])).toEqual([]);
  });

  it("shows a start sent again under its id its outcome in the session sending it, and creates nothing", async () => {
    const rooms = await first.read([...VIEW, "rooms", "length"]);
    expect(rooms).toBe(1);

    await second.send(
      "createGroup",
      { requestId: "g-1", title: "Team", members: [] },
      START_ACTION,
    );
    await harness.settleUntil(async () =>
      (await second.read([...VIEW, "startOutcomes", 0, "requestId"])) === "g-1"
    );
    expect(
      await second.read([...VIEW, "startOutcomes", 0, "outcome", "status"]),
    ).toBe("done");
    // The outcome is stored in the session's own list, not as a link to
    // where `requests` holds it.
    const listed = await second.link([...VIEW, "startOutcomes", 0]);
    expect(
      await second.link([...VIEW, "startOutcomes", 0, "outcome", "entry"]),
    ).toEqual({ ...listed, path: [...listed.path, "outcome", "entry"] });
    expect(await second.read([...VIEW, "rooms", "length"])).toBe(rooms);
  });
});
