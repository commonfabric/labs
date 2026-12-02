import { expect } from "@std/expect";
import { createSession, Identity } from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import {
  ACLManager,
  type Cell,
  inSpaceRootCause,
  type MemorySpace,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { PiecesController } from "../../src/ops/pieces-controller.ts";
import {
  offerSocialSpace,
  removeFromSocialSpace,
  type SocialSpaceOffer,
} from "../../src/ops/social-space-membership.ts";
import { installCustomRoot } from "../install-custom-root.ts";

/** The principal the runtime acts as, which owns every space a case makes. */
const owner = await Identity.fromPassphrase("social space owner");

/** The principal an offer is for. */
const recipient = (await Identity.fromPassphrase("social space recipient"))
  .did();

/** A principal who is neither. */
const someoneElse = (await Identity.fromPassphrase("social space other"))
  .did();

/** The origin of the host the test's runtime is served by. */
const HOST = "https://home.example";

/**
 * The roster half of a root, which every social space's root has: a
 * `participants` list that `addParticipant` adds each profile to once.
 */
const ROSTER = `
const addParticipant = handler<
  { profile: Cell<unknown> },
  { participants: Writable<Cell<unknown>[]> }
>(({ profile }, { participants }) => {
  participants.addUnique(profile.resolveAsCell());
});
`;

/** A stand-in for a room, the root of a `fabrichat-room` space. */
const roomProgram: RuntimeProgram = {
  main: "/room.tsx",
  files: [{
    name: "/room.tsx",
    contents: `
import { type Cell, handler, pattern, Writable } from "commonfabric";
${ROSTER}
export default pattern(() => {
  const participants = new Writable<Cell<unknown>[]>([]).for("participants");
  return { participants, addParticipant: addParticipant({ participants }) };
});`,
  }],
};

/**
 * A stand-in for a Loom, with the public composition vetting a `loom` space
 * checks of its root, and the roster.
 */
const loomProgram: RuntimeProgram = {
  main: "/loom.tsx",
  files: [{
    name: "/loom.tsx",
    contents: `
import { type Cell, handler, pattern, Writable } from "commonfabric";
${ROSTER}
type Panel = { title: string };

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
  const panels = new Writable<Panel[]>([]).for("panels");
  const participants = new Writable<Cell<unknown>[]>([]).for("participants");
  return {
    panels,
    addPanel: addPanel({ panels }),
    removePanel: removePanel({ panels }),
    participants,
    addParticipant: addParticipant({ participants }),
  };
});`,
  }],
};

/**
 * A stand-in for a private inbox, whose `receive` keeps one offer per sender
 * and `id`, as the inbox does.
 */
const inboxProgram: RuntimeProgram = {
  main: "/inbox.tsx",
  files: [{
    name: "/inbox.tsx",
    contents: `
import { handler, pattern, Writable } from "commonfabric";

type Offer = { from: string; id: string; [field: string]: unknown };

const receive = handler<Offer, { offers: Writable<Offer[]> }>(
  (event, { offers }) => {
    const held = offers.get().some((each) =>
      each.from === event.from && each.id === event.id
    );
    if (!held) offers.push(event);
  },
);

export default pattern(() => {
  const offers = new Writable<Offer[]>([]).for("offers");
  return { offers, receive: receive({ offers }) };
});`,
  }],
};

/** A stand-in for an inbox whose `receive` keeps nothing it is sent. */
const droppingInboxProgram: RuntimeProgram = {
  main: "/inbox.tsx",
  files: [{
    name: "/inbox.tsx",
    contents: `
import { handler, pattern, Writable } from "commonfabric";

type Offer = { from: string; id: string; [field: string]: unknown };

const receive = handler<Offer, { offers: Writable<Offer[]> }>(() => {});

export default pattern(() => {
  const offers = new Writable<Offer[]>([]).for("offers");
  return { offers, receive: receive({ offers }) };
});`,
  }],
};

/** A stand-in for a room with no roster, so no `addParticipant`. */
const rosterlessRoomProgram: RuntimeProgram = {
  main: "/room.tsx",
  files: [{
    name: "/room.tsx",
    contents: `
import { pattern, Writable } from "commonfabric";

export default pattern(() => {
  const messages = new Writable<string[]>([]).for("messages");
  return { messages };
});`,
  }],
};

/** The offer each case makes, unless it says otherwise. */
const OFFER: SocialSpaceOffer = { access: "OWNER", id: "offer-1", title: "Hi" };

describe("social-space-membership", () => {
  let storage: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let controller: PiecesController;

  beforeEach(async () => {
    storage = StorageManager.emulate({ as: owner });
    runtime = new Runtime({
      apiUrl: new URL(HOST),
      storageManager: storage,
      experimental: { serverExecution: false },
    });
    controller = new PiecesController(
      createSession({ identity: owner, spaceDid: owner.did() }),
      runtime,
    );
    await controller.synced();
  });

  afterEach(async () => {
    await controller.dispose();
    await storage.close();
  });

  /**
   * Runs `program` into `space` and links it as the space's root, at `cause`
   * when given, and returns the root.
   */
  async function placeRoot(
    space: MemorySpace,
    program: RuntimeProgram,
    cause?: string,
  ): Promise<Cell<unknown>> {
    // Disposing a controller disposes the runtime, which `afterEach` does
    // through the Home space's controller.
    const roots = new PiecesController(
      createSession({ identity: owner, spaceDid: space }),
      runtime,
    );
    await roots.synced();
    return await installCustomRoot(
      runtime,
      roots,
      program,
      cause === undefined ? {} : { cause },
    );
  }

  /**
   * A room's space granting `grants`, owned by the owner unless `by` names
   * another, declaring `fabrichat-room`, whose root is a room at the address
   * the space's genesis reserves.
   */
  async function roomSpace(
    grants: ACL = {},
    by?: string,
    program: RuntimeProgram = roomProgram,
  ): Promise<MemorySpace> {
    const space = await runtime.createSpace({
      grants,
      ...(by === undefined ? {} : { owner: by as never }),
      root: (created) => ({ cause: inSpaceRootCause(created) }),
      spaceKind: "fabrichat-room",
    });
    await placeRoot(space, program, inSpaceRootCause(space));
    return space;
  }

  /**
   * A space declaring `spaceKind`, or none for `null`, whose root runs
   * `program`.
   */
  async function spaceOfKind(
    spaceKind: string | null,
    program: RuntimeProgram,
  ): Promise<MemorySpace> {
    const space = await runtime.createSpace(
      spaceKind === null ? {} : { spaceKind },
    );
    await placeRoot(space, program);
    return space;
  }

  /**
   * A profile in a space of its own, pointing at a new inbox in another space
   * every principal may write to, unless `withInbox` is `false`.
   */
  async function profileOf(
    withInbox = true,
  ): Promise<{ profile: Cell<unknown>; inbox?: Cell<unknown> }> {
    const inbox = withInbox
      ? await placeRoot(
        await runtime.createSpace({ grants: { "*": "WRITE" } }),
        inboxProgram,
      )
      : undefined;
    const profile = runtime.getCell<unknown>(
      await runtime.createSpace(),
      crypto.randomUUID(),
    );
    await runtime.editWithRetry((tx) =>
      profile.withTx(tx).set(
        {
          name: "Recipient",
          ...(inbox === undefined ? {} : { inbox: { piece: inbox } }),
        } as never,
      )
    );
    return { profile, inbox };
  }

  /** The access list of `space`, as stored. */
  async function aclOf(space: MemorySpace): Promise<ACL | null> {
    return await new ACLManager(runtime, space).get();
  }

  /** The offers `inbox` holds. */
  async function offersIn(
    inbox: Cell<unknown>,
  ): Promise<Record<string, unknown>[]> {
    return (await inbox.key("offers" as never).asSchema({
      type: "array",
      items: { type: "object", additionalProperties: true },
    }).pull() ?? []) as Record<string, unknown>[];
  }

  /** The spaces of the profiles the root of `space` lists. */
  async function rosterOf(space: MemorySpace): Promise<string[]> {
    const root = runtime.getSpaceCell(space).key("defaultPattern")
      .resolveAsCell();
    const listed = await root.key("participants" as never).asSchema({
      type: "array",
      items: { asCell: ["cell"] },
    }).pull() as Cell<unknown>[] | undefined;
    return (listed ?? []).map((each) => each.resolveAsCell().space);
  }

  describe("offerSocialSpace()", () => {
    it("grants the principal, lists the profile and delivers a room's offer to its inbox", async () => {
      const space = await roomSpace();
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBeUndefined();
      expect(outcome).toMatchObject({
        granted: true,
        listed: true,
        delivered: true,
      });
      expect(outcome.inbox?.equals(inbox!)).toBe(true);
      expect((await aclOf(space))?.[recipient]).toBe("OWNER");
      expect(await rosterOf(space)).toEqual([profile.space]);
      expect(await offersIn(inbox!)).toEqual([
        expect.objectContaining({
          kind: "fabrichat-room",
          id: "offer-1",
          space,
          host: HOST,
          ownerOrigin: HOST,
          title: "Hi",
          from: owner.did(),
          toProfile: { space: profile.space },
        }),
      ]);
    });

    it("names the kind a `loom` space declares", async () => {
      const space = await spaceOfKind("loom", loomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBeUndefined();
      expect(await offersIn(inbox!)).toEqual([
        expect.objectContaining({ kind: "loom", space }),
      ]);
    });

    it("offers a space declaring no kind whose root is a Loom's, as a `loom`", async () => {
      const space = await spaceOfKind(null, loomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBeUndefined();
      expect(await offersIn(inbox!)).toEqual([
        expect.objectContaining({ kind: "loom", space }),
      ]);
    });

    it("sends to the inbox the destination names, without reading the profile's", async () => {
      const space = await roomSpace();
      const { profile } = await profileOf(false);
      const { inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
        inbox,
      });

      expect(outcome.error).toBeUndefined();
      expect(outcome.delivered).toBe(true);
      expect(await offersIn(inbox!)).toHaveLength(1);
    });

    it("leaves a higher level the principal holds as it is", async () => {
      const space = await roomSpace({ [recipient]: "OWNER" });
      const { profile } = await profileOf();

      const outcome = await offerSocialSpace(
        runtime,
        space,
        { ...OFFER, access: "WRITE" },
        { principal: recipient, profile },
      );

      expect(outcome.error).toBeUndefined();
      expect(outcome.granted).toBe(true);
      expect((await aclOf(space))?.[recipient]).toBe("OWNER");
    });

    it("adds one roster entry and one offer when the offer is made again", async () => {
      const space = await roomSpace();
      const { profile, inbox } = await profileOf();
      const destination = { principal: recipient, profile };

      await offerSocialSpace(runtime, space, OFFER, destination);
      const again = await offerSocialSpace(runtime, space, OFFER, destination);

      expect(again.error).toBeUndefined();
      expect(await rosterOf(space)).toEqual([profile.space]);
      expect(await offersIn(inbox!)).toHaveLength(1);
    });

    it("returns `unconfirmed` when the inbox's offers hold no row for the offer sent", async () => {
      const space = await roomSpace();
      const { profile } = await profileOf(false);
      const inbox = await placeRoot(
        await runtime.createSpace({ grants: { "*": "WRITE" } }),
        droppingInboxProgram,
      );

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
        inbox,
      });

      expect(outcome).toMatchObject({
        granted: true,
        listed: true,
        delivered: false,
        error: "unconfirmed",
      });
    });

    it("returns `roster`, delivering nothing, for a root with no `addParticipant`", async () => {
      const space = await roomSpace({}, undefined, rosterlessRoomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome).toMatchObject({
        granted: true,
        listed: false,
        delivered: false,
        error: "roster",
      });
      expect(await offersIn(inbox!)).toEqual([]);
    });

    it("returns `no-inbox`, granting nothing, for a profile pointing at no inbox", async () => {
      const space = await roomSpace();
      const { profile } = await profileOf(false);

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome).toEqual({
        granted: false,
        listed: false,
        delivered: false,
        error: "no-inbox",
      });
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
      expect(await rosterOf(space)).toEqual([]);
    });

    it("returns `home-space`, granting nothing, for the acting principal's own Home space", async () => {
      const home = owner.did() as MemorySpace;
      await placeRoot(home, loomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, home, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBe("home-space");
      expect(outcome.granted).toBe(false);
      expect((await aclOf(home))?.[recipient]).toBeUndefined();
      expect(await offersIn(inbox!)).toEqual([]);
    });

    it("returns `space-not-social`, granting nothing, for a space declaring another kind", async () => {
      const space = await spaceOfKind("notebook", loomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBe("space-not-social");
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
      expect(await rosterOf(space)).toEqual([]);
      expect(await offersIn(inbox!)).toEqual([]);
    });

    it("returns `space-not-social`, granting nothing, for a space declaring no kind whose root is no Loom's", async () => {
      const space = await spaceOfKind(null, roomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBe("space-not-social");
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
      expect(await offersIn(inbox!)).toEqual([]);
    });

    it("returns `actor-entry`, changing nothing, for an offer to the acting principal", async () => {
      const space = await roomSpace();
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: owner.did(),
        profile,
      });

      expect(outcome.error).toBe("actor-entry");
      expect(await offersIn(inbox!)).toEqual([]);
    });

    it("returns `grant`, delivering nothing, when the acting principal holds no `OWNER`", async () => {
      const space = await roomSpace(
        { [owner.did()]: "WRITE" },
        someoneElse,
      );
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBe("grant");
      expect(outcome.granted).toBe(false);
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
      expect(await offersIn(inbox!)).toEqual([]);
    });
  });

  describe("removeFromSocialSpace()", () => {
    it("removes the principal's entry, leaving the roster as it is", async () => {
      const space = await roomSpace();
      const { profile } = await profileOf();
      await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      const removal = await removeFromSocialSpace(runtime, space, recipient);

      expect(removal).toEqual({ removed: true });
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
      expect(await rosterOf(space)).toEqual([profile.space]);
    });

    it("returns `removed: false` for a principal the list does not name", async () => {
      const space = await roomSpace();

      expect(await removeFromSocialSpace(runtime, space, recipient)).toEqual({
        removed: false,
      });
    });

    it("returns `actor-entry`, changing nothing, for the acting principal's own entry", async () => {
      const space = await roomSpace({ [someoneElse]: "OWNER" });

      const removal = await removeFromSocialSpace(runtime, space, owner.did());

      expect(removal).toEqual({ refused: "actor-entry" });
      expect((await aclOf(space))?.[owner.did()]).toBe("OWNER");
    });

    it("returns `no-concrete-owner`, changing nothing, for the space's last concrete `OWNER`", async () => {
      // The owner holds `OWNER` only through the grant to every principal, so
      // the entry of the space's creator is its last concrete one.
      const space = await roomSpace({ "*": "OWNER" }, someoneElse);

      const removal = await removeFromSocialSpace(runtime, space, someoneElse);

      expect(removal).toEqual({ refused: "no-concrete-owner" });
      expect((await aclOf(space))?.[someoneElse]).toBe("OWNER");
    });

    it("returns `not-owner`, changing nothing, when the acting principal holds no `OWNER`", async () => {
      const space = await roomSpace(
        { [owner.did()]: "WRITE", [recipient]: "WRITE" },
        someoneElse,
      );

      const removal = await removeFromSocialSpace(runtime, space, recipient);

      expect(removal).toEqual({ refused: "not-owner" });
      expect((await aclOf(space))?.[recipient]).toBe("WRITE");
    });

    it("returns `home-space` for the acting principal's own Home space", async () => {
      const home = owner.did() as MemorySpace;

      expect(await removeFromSocialSpace(runtime, home, recipient)).toEqual({
        refused: "home-space",
      });
    });

    it("returns `space-not-social`, changing nothing, for a space declaring another kind", async () => {
      const space = await spaceOfKind("notebook", loomProgram);
      await new ACLManager(runtime, space).set(recipient, "WRITE");

      const removal = await removeFromSocialSpace(runtime, space, recipient);

      expect(removal).toEqual({ refused: "space-not-social" });
      expect((await aclOf(space))?.[recipient]).toBe("WRITE");
    });
  });
});
