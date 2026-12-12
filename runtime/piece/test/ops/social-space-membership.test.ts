import { expect } from "@std/expect";
import { createSession, Identity } from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import {
  ACLManager,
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
import { PiecesController } from "../../src/ops/pieces-controller.ts";
import {
  offerSocialSpace,
  offerSocialSpaceToProfile,
  profileAddressee,
  removeFromSocialSpace,
  socialSpaceOf,
  type SocialSpaceOffer,
} from "../../src/ops/social-space-membership.ts";
import { callVerb } from "../../src/verb-call.ts";
import { installCustomRoot } from "../install-custom-root.ts";

/** The principal the runtime acts as, which owns every space a case makes. */
const owner = await Identity.fromPassphrase("social space owner");

/** The person an offer is for, who owns the profile it is offered through. */
const recipientIdentity = await Identity.fromPassphrase(
  "social space recipient",
);

/** The principal an offer is for. */
const recipient = recipientIdentity.did();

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

/**
 * A stand-in for an inbox made before an offer named the profile it is for,
 * whose `receive` declares every field of an offer but `toProfile`, as such an
 * inbox, still running the program it was made with, does.
 */
const inboxBeforeToProfileProgram: RuntimeProgram = {
  main: "/inbox.tsx",
  files: [{
    name: "/inbox.tsx",
    contents: `
import { handler, pattern, Writable } from "commonfabric";

type Offer = {
  kind: string;
  id: string;
  space: string;
  host: string;
  ownerOrigin: string;
  title: string;
  from: string;
  sharedAt: number;
};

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

/** A stand-in for a room whose `addParticipant` fails whatever it is sent. */
const failingRosterRoomProgram: RuntimeProgram = {
  main: "/room.tsx",
  files: [{
    name: "/room.tsx",
    contents: `
import { type Cell, handler, pattern, Writable } from "commonfabric";

const addParticipant = handler<
  { profile: Cell<unknown> },
  { participants: Writable<Cell<unknown>[]> }
>(() => {
  throw new Error("This roster takes no one");
});

export default pattern(() => {
  const participants = new Writable<Cell<unknown>[]>([]).for("participants");
  return { participants, addParticipant: addParticipant({ participants }) };
});`,
  }],
};

/** The offer each case makes, unless it says otherwise. */
const OFFER: SocialSpaceOffer = { access: "OWNER", id: "offer-1", title: "Hi" };

describe("social-space-membership", () => {
  let server: MemoryV2Server.Server;
  let runtimes: Runtime[];
  let runtime: Runtime;

  beforeEach(() => {
    runtimes = [];
    server = new MemoryV2Server.Server({
      namesInstances: namesInstancesByDefault,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-social-space-membership" },
      acl: { mode: "enforce" },
      subscriptionRefreshDelayMs: 0,
    });
    runtime = runtimeAs(owner);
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
   * Runs `program` into `space` through `by`, the owner's runtime unless
   * given, and links it as the space's root, at `cause` when given, and
   * returns the root.
   */
  async function placeRoot(
    space: MemorySpace,
    program: RuntimeProgram,
    cause?: string,
    by: { runtime: Runtime; identity: Identity } = { runtime, identity: owner },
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
   * A room's space granting `grants`, owned by the owner unless `by` names
   * another, declaring `fabrichat-room`, whose root runs `program`, a room by
   * default, at the address the space's genesis reserves.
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
   * The recipient's own profile, made through the real profile create
   * pattern, so that its label says it represents the recipient, pointing at
   * an inbox of the recipient's running `inbox`, in a space every principal
   * may write to, or at none for `null`. Both are read through the owner's
   * runtime.
   */
  async function profileOf(
    inbox: RuntimeProgram | null = inboxProgram,
  ): Promise<{ profile: Cell<unknown>; inbox?: Cell<unknown> }> {
    const theirs = runtimeAs(recipientIdentity);
    const listed = await createProfileThroughHome(theirs, "Recipient");
    const slot = theirs.getCellFromLink(listed);
    await slot.sync();
    const link = slot.resolveAsCell().getAsNormalizedFullLink();
    if (inbox === null) return { profile: runtime.getCellFromLink(link) };
    const held = await placeRoot(
      await theirs.createSpace({ grants: { "*": "WRITE" } }),
      inbox,
      undefined,
      { runtime: theirs, identity: recipientIdentity },
    );
    const pointed = await callVerb(theirs, link, "setInbox", {
      inbox: held.getAsLink(),
    });
    expect(pointed.status).toBe("settled");
    await theirs.storageManager.synced();
    return {
      profile: runtime.getCellFromLink(link),
      inbox: runtime.getCellFromLink(held.getAsNormalizedFullLink()),
    };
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

    it("returns `profile-principal-mismatch`, granting nothing, for a profile that represents someone else", async () => {
      const space = await roomSpace();
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: someoneElse,
        profile,
      });

      expect(outcome).toEqual({
        granted: false,
        listed: false,
        delivered: false,
        error: "profile-principal-mismatch",
      });
      expect((await aclOf(space))?.[someoneElse]).toBeUndefined();
      expect(await rosterOf(space)).toEqual([]);
      expect(await offersIn(inbox!)).toEqual([]);
    });

    it("returns `profile-principal-mismatch`, granting nothing, for a document whose label represents no one", async () => {
      const space = await roomSpace();
      const { inbox } = await profileOf();
      // Shaped as a profile pointing at the recipient's inbox, but written by
      // the owner, so no label says whom it represents.
      const unlabeled = runtime.getCell<unknown>(
        await runtime.createSpace(),
        crypto.randomUUID(),
      );
      await runtime.editWithRetry((tx) =>
        unlabeled.withTx(tx).set(
          { name: "Recipient", inbox: { piece: inbox } } as never,
        )
      );

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile: unlabeled,
      });

      expect(outcome.error).toBe("profile-principal-mismatch");
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
      expect(await offersIn(inbox!)).toEqual([]);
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

    it("writes the principal's entry at no less than the grant to every principal", async () => {
      const space = await roomSpace({ "*": "WRITE" });
      const { profile } = await profileOf();

      const outcome = await offerSocialSpace(
        runtime,
        space,
        { ...OFFER, access: "READ" },
        { principal: recipient, profile },
      );

      expect(outcome.error).toBeUndefined();
      expect(outcome.granted).toBe(true);
      expect((await aclOf(space))?.[recipient]).toBe("WRITE");
    });

    describe("observe-only", () => {
      it("lists and delivers, writing no grant, when the principal holds the level", async () => {
        const space = await roomSpace({ [recipient]: "OWNER" });
        const { profile, inbox } = await profileOf();
        const before = await aclOf(space);

        const outcome = await offerSocialSpace(runtime, space, OFFER, {
          principal: recipient,
          profile,
          grant: false,
        });

        expect(outcome.error).toBeUndefined();
        expect(outcome).toMatchObject({
          granted: true,
          listed: true,
          delivered: true,
        });
        expect(await aclOf(space)).toEqual(before);
        expect(await rosterOf(space)).toEqual([profile.space]);
        expect(await offersIn(inbox!)).toEqual([
          expect.objectContaining({ id: "offer-1", space }),
        ]);
      });

      it("returns `granted: false` and no error, granting, listing and delivering nothing, when the owner has removed the principal", async () => {
        const space = await roomSpace({ [recipient]: "OWNER" });
        const { profile, inbox } = await profileOf();
        expect(await removeFromSocialSpace(runtime, space, recipient))
          .toEqual({ removed: true });
        const before = await aclOf(space);
        expect(before?.[recipient]).toBeUndefined();

        const outcome = await offerSocialSpace(runtime, space, OFFER, {
          principal: recipient,
          profile,
          grant: false,
        });

        expect(outcome.error).toBeUndefined();
        expect(outcome).toMatchObject({
          granted: false,
          listed: false,
          delivered: false,
        });
        expect(await aclOf(space)).toEqual(before);
        expect(await rosterOf(space)).toEqual([]);
        expect(await offersIn(inbox!)).toEqual([]);
      });
    });

    describe("toProfile", () => {
      it("delivers an offer naming no profile for `toProfile: null`", async () => {
        const space = await roomSpace();
        const { profile, inbox } = await profileOf();

        const outcome = await offerSocialSpace(runtime, space, OFFER, {
          principal: recipient,
          profile,
          toProfile: null,
        });

        expect(outcome.error).toBeUndefined();
        expect(outcome.delivered).toBe(true);
        expect(await rosterOf(space)).toEqual([profile.space]);
        expect(await offersIn(inbox!)).toEqual([
          expect.objectContaining({ id: "offer-1", toProfile: null }),
        ]);
      });

      it("returns `profile-principal-mismatch`, granting nothing, for a `toProfile` naming another profile", async () => {
        const space = await roomSpace();
        const { profile, inbox } = await profileOf();

        const outcome = await offerSocialSpace(runtime, space, OFFER, {
          principal: recipient,
          profile,
          toProfile: someoneElse,
        });

        expect(outcome.error).toBe("profile-principal-mismatch");
        expect((await aclOf(space))?.[recipient]).toBeUndefined();
        expect(await offersIn(inbox!)).toEqual([]);
      });

      for (
        const [named, toProfile] of [
          ["the profile", undefined],
          ["no profile", null],
        ] as const
      ) {
        it(`delivers an offer naming ${named} to an inbox whose \`receive\` takes no \`toProfile\`, sending it none`, async () => {
          const space = await roomSpace();
          const { profile, inbox } = await profileOf(
            inboxBeforeToProfileProgram,
          );

          const outcome = await offerSocialSpace(runtime, space, OFFER, {
            principal: recipient,
            profile,
            ...(toProfile === undefined ? {} : { toProfile }),
          });

          expect(outcome.error).toBeUndefined();
          expect(outcome.detail).toBeUndefined();
          expect(outcome).toMatchObject({
            granted: true,
            listed: true,
            delivered: true,
          });
          const offers = await offersIn(inbox!);
          expect(offers).toEqual([
            expect.objectContaining({
              kind: "fabrichat-room",
              id: "offer-1",
              space,
              from: owner.did(),
            }),
          ]);
          expect("toProfile" in offers[0]).toBe(false);
        });
      }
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
      const { profile } = await profileOf(droppingInboxProgram);

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome).toMatchObject({
        granted: true,
        listed: true,
        delivered: false,
        error: "unconfirmed",
      });
    });

    it("delivers with `listed: false` and no error for a root with no `addParticipant`", async () => {
      const space = await roomSpace({}, undefined, rosterlessRoomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome.error).toBeUndefined();
      expect(outcome).toMatchObject({
        granted: true,
        listed: false,
        delivered: true,
      });
      expect(await offersIn(inbox!)).toEqual([
        expect.objectContaining({ id: "offer-1", space }),
      ]);
    });

    it("returns `roster`, delivering nothing, for a root whose `addParticipant` fails", async () => {
      const space = await roomSpace({}, undefined, failingRosterRoomProgram);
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
      const { profile } = await profileOf(null);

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

    it("returns `grant`, listing and delivering nothing, when the acting principal holds no `OWNER` and the principal holds the level already", async () => {
      const space = await roomSpace(
        { [owner.did()]: "WRITE", [recipient]: "OWNER" },
        someoneElse,
      );
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpace(runtime, space, OFFER, {
        principal: recipient,
        profile,
      });

      expect(outcome).toMatchObject({
        granted: false,
        listed: false,
        delivered: false,
        error: "grant",
      });
      expect(await rosterOf(space)).toEqual([]);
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

    it("removes the principal from a `loom` space whose root is not a Loom's", async () => {
      const space = await spaceOfKind("loom", roomProgram);
      await new ACLManager(runtime, space).set(recipient, "WRITE");

      const removal = await removeFromSocialSpace(runtime, space, recipient);

      expect(removal).toEqual({ removed: true });
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
    });

    it("removes the principal from a space declaring no kind whose root is not a Loom's", async () => {
      const space = await spaceOfKind(null, roomProgram);
      await new ACLManager(runtime, space).set(recipient, "WRITE");

      const removal = await removeFromSocialSpace(runtime, space, recipient);

      expect(removal).toEqual({ removed: true });
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
    });

    it("returns `space-not-social`, changing nothing, for a space declaring a profile's kind", async () => {
      const space = await spaceOfKind("profile", loomProgram);
      await new ACLManager(runtime, space).set(recipient, "WRITE");

      const removal = await removeFromSocialSpace(runtime, space, recipient);

      expect(removal).toEqual({ refused: "space-not-social" });
      expect((await aclOf(space))?.[recipient]).toBe("WRITE");
    });

    it("returns `space-not-social`, changing nothing, for a space declaring another kind", async () => {
      const space = await spaceOfKind("notebook", loomProgram);
      await new ACLManager(runtime, space).set(recipient, "WRITE");

      const removal = await removeFromSocialSpace(runtime, space, recipient);

      expect(removal).toEqual({ refused: "space-not-social" });
      expect((await aclOf(space))?.[recipient]).toBe("WRITE");
    });
  });

  describe("offerSocialSpaceToProfile()", () => {
    it("grants the principal the profile represents, lists the profile and delivers the offer naming it", async () => {
      const space = await roomSpace();
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpaceToProfile(
        runtime,
        space,
        OFFER,
        profile.space,
      );

      expect(outcome).toMatchObject({
        granted: true,
        listed: true,
        delivered: true,
      });
      expect((await aclOf(space))?.[recipient]).toBe("OWNER");
      expect(await rosterOf(space)).toEqual([profile.space]);
      expect(await offersIn(inbox!)).toEqual([
        expect.objectContaining({
          id: "offer-1",
          space,
          toProfile: { space: profile.space },
        }),
      ]);
    });

    it("returns `not-a-profile`, granting nothing, for a space whose root represents no one", async () => {
      const space = await roomSpace();
      const other = await roomSpace();

      const outcome = await offerSocialSpaceToProfile(
        runtime,
        space,
        OFFER,
        other,
      );

      expect(outcome).toEqual({ refused: "not-a-profile" });
      expect(Object.keys((await aclOf(space)) ?? {})).toEqual([owner.did()]);
    });

    it("returns what `offerSocialSpace()` refuses, for a space that is no social space", async () => {
      const space = await spaceOfKind("notebook", loomProgram);
      const { profile, inbox } = await profileOf();

      const outcome = await offerSocialSpaceToProfile(
        runtime,
        space,
        OFFER,
        profile.space,
      );

      expect(outcome).toMatchObject({ error: "space-not-social" });
      expect((await aclOf(space))?.[recipient]).toBeUndefined();
      expect(await offersIn(inbox!)).toEqual([]);
    });
  });

  describe("socialSpaceOf()", () => {
    it("returns the root and `fabrichat-room` for a room's space", async () => {
      const space = await roomSpace();

      const found = await socialSpaceOf(runtime, space, owner.did());

      expect("root" in found && found.kind).toBe("fabrichat-room");
      expect("root" in found && found.root.space).toBe(space);
    });

    it("returns `loom` for a space declaring no kind whose root is a Loom's", async () => {
      const space = await spaceOfKind(null, loomProgram);

      const found = await socialSpaceOf(runtime, space, owner.did());

      expect("kind" in found && found.kind).toBe("loom");
    });

    it("returns `space-not-social` for a space declaring another kind", async () => {
      const space = await spaceOfKind("notebook", loomProgram);

      expect(await socialSpaceOf(runtime, space, owner.did())).toEqual({
        refusal: "space-not-social",
      });
    });

    it("returns `recipient-access-refused` for a room the principal cannot write to", async () => {
      const space = await roomSpace();

      expect(await socialSpaceOf(runtime, space, someoneElse)).toEqual({
        refusal: "recipient-access-refused",
      });
    });
  });

  describe("profileAddressee()", () => {
    it("names the profile's space and the principal its label represents", async () => {
      const { profile } = await profileOf(null);

      const found = await profileAddressee(runtime, profile.space);

      expect(found).toEqual({
        addressee: { principal: recipient, profile: profile.space },
      });
    });

    it("returns `not-a-profile` for a space whose root represents no one", async () => {
      const space = await roomSpace();

      expect(await profileAddressee(runtime, space)).toEqual({
        refused: "not-a-profile",
      });
    });

    it("returns `profile-unavailable` for a space this runtime is refused", async () => {
      const space = await runtime.createSpace({ owner: someoneElse as never });

      expect(await profileAddressee(runtime, space)).toEqual({
        refused: "profile-unavailable",
      });
    });

    it("returns `not-a-profile` for a space with no root", async () => {
      const space = await runtime.createSpace({});

      expect(await profileAddressee(runtime, space)).toEqual({
        refused: "not-a-profile",
      });
    });
  });
});
