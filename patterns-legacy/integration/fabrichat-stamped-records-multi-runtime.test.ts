/**
 * FabriChat rooms created by a manager whose own records carry their owner's
 * `PersonalSpace` label, as a Home's manager comes to once an act decided over
 * labeled data records its outcome. The manager's records share one document,
 * as a Home's manager's arguments do. Ada's Home stand-in lives in her home
 * space, and a refused request recorded from her labeled share inbox carries
 * her label. A direct room with someone named by principal alone still
 * lands, in a space of its own that admits no such label, and the manager
 * queues a notice for the counterpart it couldn't offer the room to; a group
 * naming a member is refused, and its refusal is recorded beside the labeled
 * one.
 *
 * No toolshed or browser required (Deno workers + in-process storage server).
 */

import { expect } from "@std/expect";
import { join } from "@std/path";
import { FabricEpochNsec } from "@commonfabric/data-model/fabric-primitives";
import { Identity } from "@commonfabric/identity";
import {
  afterEach,
  beforeEach,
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
  "fabrichat-stamped-catalog",
  "main.tsx",
);
const ROOT_PATH = join(import.meta.dirname!, "..");

/** Ada's session, whose DID the fixture's label names. */
const ADA = "fabrichat-stamped-catalog-ada";

// The reviewed action a start is admitted from, as
// `../system/fabrichat/schemas.tsx` names it.
const START_ACTION = { surface: "ChatStartSurface", action: "ChatStart" };

// A stand-in for another principal, a base58btc key as a principal's is.
const CY = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";

describe("fabrichat stamped records across runtimes", () => {
  let harness: MultiRuntimeHarness;
  let ada: MultiRuntimeSession;

  beforeEach(async () => {
    // The stand-in lives in Ada's home space, where a Home does.
    const home =
      (await Identity.fromPassphrase(`multi-runtime-harness ${ADA}`, {
        implementation: "noble",
      })).did();
    harness = await MultiRuntimeHarness.create({
      programPath: PROGRAM_PATH,
      rootPath: ROOT_PATH,
      sessions: [ADA],
      aclMode: "enforce",
      spaceDid: home,
    });
    [ada] = harness.sessions;
    await ada.send("createProfile", { name: "Ada" });
    await ada.send("receive", {
      offer: {
        from: CY,
        id: "offer-1",
        space: "did:key:z6MkSharedSpaceAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        host: "https://example.com",
        title: "Labeled",
      },
    });
    await harness.settle();
    await ada.send("recordOffers", {});
    await harness.settle();
    expect(await ada.read(["requests", "offer-1"])).toMatchObject({
      status: "refused",
      reason: "Labeled",
    });
  });

  afterEach(async () => {
    await harness?.dispose();
  });

  it("refuses a group naming a member by principal, and queues no notice", async () => {
    await ada.send("createGroup", {
      requestId: "g-team",
      title: "Team",
      members: [CY],
    }, START_ACTION);
    await harness.settle();
    expect(await ada.read(["requests", "g-team"])).toMatchObject({
      status: "refused",
      reason:
        "This app can't start a group this way. Update the app, then create the group and add people to it.",
    });
    expect(await ada.read(["outgoingNotices", "length"])).toBe(0);
  });

  it("creates a direct room with a counterpart named by principal, and records it", async () => {
    await ada.send("openDirect", {
      requestId: "d-cy",
      counterpart: CY,
    }, START_ACTION);
    await harness.settle();
    expect(await ada.read(["requests", "d-cy", "status"])).toBe("done");

    const room = await ada.link(["requests", "d-cy", "entry", "room"]);
    expect(await ada.read(["about", "kind"], { piece: room })).toBe("direct");
    expect(await ada.read(["outgoingNotices", 0, "recipient"])).toBe(CY);
  });

  it("creates a group under the id of an outcome the manager discarded", async () => {
    // An outcome dated long past the retention period, which the next record
    // has discarded by an event that also read the labeled outcome.
    await ada.set(["requests", "g-again"], {
      status: "refused",
      reason: "Seeded.",
      at: new FabricEpochNsec(1_000_000_000n),
    });
    expect(await ada.read(["requests", "g-again", "status"])).toBe("refused");
    await ada.send("createGroup", {
      requestId: "g-first",
      title: "First",
      members: [],
    }, START_ACTION);
    await harness.settle();
    expect(await ada.read(["requests", "g-first", "status"])).toBe("done");
    expect(await ada.read(["requests", "g-again"])).toBeUndefined();

    await ada.send("createGroup", {
      requestId: "g-again",
      title: "Again",
      members: [],
    }, START_ACTION);
    await harness.settle();
    expect(await ada.read(["requests", "g-again", "status"])).toBe("done");
  });

  it("creates a group after a start sent again under a labeled outcome's id", async () => {
    // A start sent under the id of the labeled outcome is decided already,
    // and lists that outcome in the session's `startOutcomes`.
    await ada.send("openDirect", {
      requestId: "offer-1",
      counterpart: CY,
    }, START_ACTION);
    await harness.settleUntil(async () =>
      (await ada.read(["startOutcomes", 0, "requestId"])) === "offer-1"
    );

    await ada.send("createGroup", {
      requestId: "g-after",
      title: "After",
      members: [],
    }, START_ACTION);
    await harness.settle();
    expect(await ada.read(["requests", "g-after", "status"])).toBe("done");
    expect(await ada.read(["startOutcomes", 0, "requestId"])).toBe("g-after");
  });
});
