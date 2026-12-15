/**
 * A FabriChat direct room's offer, made through the creator's own manager,
 * across runtimes and under either server-execution posture. Ada and Grace
 * each have a Home stand-in, which holds their profile, their private inbox,
 * and their FabriChat manager, and which their home space's root links, so
 * that a room's `#chatManager` wish resolves there. A direct room Ada starts naming
 * Grace's profile reaches Grace's inbox through a pointer document whose
 * envelope holds a copy of her inbox's label beneath its slot.
 *
 * No toolshed or browser required (Deno workers + in-process storage server).
 */

import { expect } from "@std/expect";
import { join } from "@std/path";
import { cfcAtom } from "@commonfabric/api/cfc";
import type { FabricValue } from "@commonfabric/data-model";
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

/** A link to `address`, as an event carries one. */
const linkTo = (address: { id: string; space: string; path: string[] }) => ({
  "/": {
    "link@1": { id: address.id, path: address.path, space: address.space },
  },
});

describe("fabrichat direct offer across runtimes", () => {
  let harness: MultiRuntimeHarness;
  let ada: MultiRuntimeSession;
  let grace: MultiRuntimeSession;

  /** Whether Grace's private inbox holds an offer whose id is `offerId`. */
  const graceHolds = async (offerId: string): Promise<boolean> => {
    const inbox = await grace.link(["privateInbox", "piece"]);
    return ((await grace.read(["offers"], { piece: inbox })) as
      | { id: string }[]
      | undefined ?? []).some(({ id }) => id === offerId);
  };

  /**
   * Gives `session`'s stand-in a profile named `name`, and the private inbox
   * the profile points at, and links the session's home space's root to the
   * stand-in.
   */
  async function setUpHome(
    session: MultiRuntimeSession,
    name: string,
  ): Promise<void> {
    await session.send("createProfile", { name });
    await harness.settle();
    await session.client().call("ensurePrivateInbox", { path: [] });
    await harness.settleUntil(async () =>
      (await session.read(["profiles", 0, "inbox", "piece"])) !== undefined
    );
    await session.client().call("linkHomeRoot", {});
    await harness.settle();
  }

  beforeAll(async () => {
    harness = await MultiRuntimeHarness.create({
      programPath: PROGRAM_PATH,
      rootPath: ROOT_PATH,
      sessions: ["fabrichat-direct-offer-ada", "fabrichat-direct-offer-grace"],
      aclMode: "enforce",
    });
    [ada, grace] = harness.sessions;
    // Grace's stand-in is a piece of her own, which becomes her session's.
    await grace.client().call("createPiece", {
      programPath: PROGRAM_PATH,
      rootPath: ROOT_PATH,
    });
    await setUpHome(ada, "Ada");
    await setUpHome(grace, "Grace");
  });

  afterAll(async () => {
    await harness?.dispose();
  });

  it("offers a direct room through a profile whose pointer document holds a copy of the inbox's label beneath its slot", async () => {
    // A link write stores no such copy, but a stored envelope can hold one, as
    // legacy data. Taking the reference to send to the inbox reads no position
    // of the inbox, so the copy joins nothing the offer writes.
    const pointer = await grace.link(["profiles", 0, "inbox"]);
    const copy = {
      path: ["piece", "offers"],
      origin: "link",
      label: {
        confidentiality: [cfcAtom.personalSpace(grace.identity.did())],
      },
    };
    const stored = (await grace.rawRead(pointer)).value as unknown as {
      cfc: { labelMap: { entries: unknown[] } };
    };
    await grace.rawWrite(pointer, {
      ...stored,
      cfc: {
        ...stored.cfc,
        labelMap: {
          ...stored.cfc.labelMap,
          entries: [...stored.cfc.labelMap.entries, copy],
        },
      },
    } as unknown as FabricValue);
    await harness.settle();
    expect(
      ((await grace.rawRead(pointer)).value as unknown as typeof stored).cfc
        .labelMap.entries,
    ).toContainEqual(copy);

    const graceProfile = await grace.link(["profiles", 0]);
    await ada.send("openDirect", {
      requestId: "d-copied",
      counterpart: grace.identity.did(),
      profile: linkTo(graceProfile),
    }, START_ACTION);
    await harness.settle();
    expect(await ada.read(["requests", "d-copied", "status"])).toBe("done");
    // A new room's offer is keyed by the request that created it.
    await harness.settleUntil(() => graceHolds("d-copied"));
  });
});
