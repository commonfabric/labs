/**
 * The worker's social-space requests, `handleSocialSpaceDescribe()`,
 * `handleSocialSpaceOffer()`, `handleSocialSpaceRemove()` and
 * `handleSocialSpaceInvite()`, driven against a runtime over an in-process
 * memory server that serves invitations, through spaces the processor's
 * principal owns.
 */

import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { createSession, Identity } from "@commonfabric/identity";
import * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import { PiecesController } from "@commonfabric/piece/ops";
import {
  inSpaceRootCause,
  type MemorySpace,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import {
  parseInviteLink,
  SpaceInviteClient,
} from "@commonfabric/runner/space-invites";
import { namesInstancesByDefault } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { RuntimeProcessor } from "@/backends/runtime-processor.ts";
import { RequestType } from "@/protocol/mod.ts";
import { TestStorageManager } from "../../../runner/test/memory-v2-test-utils.ts";
import {
  createProfileThroughHome,
  PrincipalSessionFactory,
} from "../../../runner/test/support/profile-create-host.ts";
import { installCustomRoot } from "../../../piece/test/install-custom-root.ts";
import { buildProcessor } from "./build-processor.ts";

/** The principal the processor acts as, which owns every space a case makes. */
const owner = await Identity.fromPassphrase("social space requests owner");

/** A principal the access lists name beside the owner. */
const other = (await Identity.fromPassphrase("social space requests other"))
  .did();

/** The origin of the host the runtime is served by. */
const HOST = "https://home.example";

/** A stand-in for a room, titled `Lunch`, with its roster. */
const roomProgram: RuntimeProgram = {
  main: "/room.tsx",
  files: [{
    name: "/room.tsx",
    contents: `
import { type Cell, handler, NAME, pattern, Writable } from "commonfabric";

const addParticipant = handler<
  { profile: Cell<unknown> },
  { participants: Writable<Cell<unknown>[]> }
>(({ profile }, { participants }) => {
  participants.addUnique(profile.resolveAsCell());
});

export default pattern(() => {
  const participants = new Writable<Cell<unknown>[]>([]).for("participants");
  return {
    [NAME]: "Lunch",
    participants,
    addParticipant: addParticipant({ participants }),
  };
});`,
  }],
};

describe("social-space requests", () => {
  let server: MemoryV2Server.Server;
  let runtime: Runtime;
  let processor: RuntimeProcessor;

  beforeEach(() => {
    server = new MemoryV2Server.Server({
      namesInstances: namesInstancesByDefault,
      authorizeSessionOpen: authorizeLoopbackSessionOpen,
      sessionOpenAuth: { audience: "did:key:z6Mk-social-space-requests" },
      acl: { mode: "enforce" },
      subscriptionRefreshDelayMs: 0,
      inviteHost: HOST,
    });
    runtime = new Runtime({
      apiUrl: new URL(HOST),
      storageManager: TestStorageManager.create(
        { as: owner, memoryHost: new URL("memory://") },
        new PrincipalSessionFactory(server),
      ),
      experimental: { serverExecution: false },
    });
    processor = buildProcessor({ runtime, identity: owner });
  });

  afterEach(async () => {
    await runtime.dispose();
    await server.close();
  });

  /**
   * A room's space of the owner's, granting `other` `WRITE`, whose root is
   * the stand-in room at the address its genesis reserves.
   */
  async function roomSpace(): Promise<MemorySpace> {
    const space = await runtime.createSpace({
      grants: { [other]: "WRITE" },
      root: (created) => ({ cause: inSpaceRootCause(created) }),
      spaceKind: "fabrichat-room",
    });
    const roots = new PiecesController(
      createSession({ identity: owner, spaceDid: space }),
      runtime,
    );
    await roots.synced();
    await installCustomRoot(runtime, roots, roomProgram, {
      cause: inSpaceRootCause(space),
    });
    return space;
  }

  /**
   * The space of a profile `other` makes through the real profile create
   * pattern, so that its label says it represents `other`, pointing at no
   * inbox.
   */
  async function othersProfile(): Promise<MemorySpace> {
    const theirs = new Runtime({
      apiUrl: new URL(HOST),
      storageManager: TestStorageManager.create(
        {
          as: await Identity.fromPassphrase("social space requests other"),
          memoryHost: new URL("memory://"),
        },
        new PrincipalSessionFactory(server),
      ),
      experimental: { serverExecution: false },
    });
    try {
      const listed = await createProfileThroughHome(theirs, "Other");
      const slot = theirs.getCellFromLink(listed);
      await slot.sync();
      return slot.resolveAsCell().space;
    } finally {
      await theirs.dispose();
    }
  }

  describe("handleSocialSpaceDescribe()", () => {
    it("returns the kind of a room's space", async () => {
      const space = await roomSpace();

      expect(
        await processor.handleRequest({
          type: RequestType.SocialSpaceDescribe,
          space,
        }),
      ).toEqual({ kind: "fabrichat-room" });
    });

    it("returns the kind a room's space declares to a member who may only read it", async () => {
      const reader = await Identity.fromPassphrase(
        "social space requests reader",
      );
      const space = await runtime.createSpace({
        grants: { [reader.did()]: "READ" },
        spaceKind: "fabrichat-room",
      });
      const readerRuntime = new Runtime({
        apiUrl: new URL(HOST),
        storageManager: TestStorageManager.create(
          { as: reader, memoryHost: new URL("memory://") },
          new PrincipalSessionFactory(server),
        ),
        experimental: { serverExecution: false },
      });
      try {
        const readers = buildProcessor({
          runtime: readerRuntime,
          identity: reader,
        });

        expect(
          await readers.handleSocialSpaceDescribe({
            type: RequestType.SocialSpaceDescribe,
            space,
          }),
        ).toEqual({ kind: "fabrichat-room" });
      } finally {
        await readerRuntime.dispose();
      }
    });

    it("returns `space-not-social` for a space that is no social space", async () => {
      const space = await runtime.createSpace({});

      expect(
        await processor.handleSocialSpaceDescribe({
          type: RequestType.SocialSpaceDescribe,
          space,
        }),
      ).toEqual({ refusal: "space-not-social" });
    });

    it("throws for a space that is no DID", async () => {
      await expect(processor.handleSocialSpaceDescribe({
        type: RequestType.SocialSpaceDescribe,
        space: "nowhere" as never,
      })).rejects.toThrow("`space` must be a DID");
    });
  });

  describe("handleSocialSpaceOffer()", () => {
    it("returns `not-a-profile`, granting nothing, for a space whose root is no profile", async () => {
      const space = await roomSpace();
      const notAProfile = await roomSpace();

      expect(
        await processor.handleRequest({
          type: RequestType.SocialSpaceOffer,
          space,
          profile: notAProfile,
          access: "WRITE",
        }),
      ).toEqual({
        granted: false,
        listed: false,
        delivered: false,
        error: "not-a-profile",
      });
    });

    it("returns the step of the offer that failed, for a profile pointing at no inbox", async () => {
      const space = await roomSpace();
      const profile = await othersProfile();

      expect(
        await processor.handleSocialSpaceOffer({
          type: RequestType.SocialSpaceOffer,
          space,
          profile,
          access: "WRITE",
        }),
      ).toEqual({
        granted: false,
        listed: false,
        delivered: false,
        error: "no-inbox",
      });
    });

    it("returns the refusal of a space this runtime is refused, reading no title from it", async () => {
      const space = await runtime.createSpace({ owner: other as never });

      expect(
        await processor.handleSocialSpaceOffer({
          type: RequestType.SocialSpaceOffer,
          space,
          profile: await othersProfile(),
          access: "WRITE",
        }),
      ).toEqual({
        granted: false,
        listed: false,
        delivered: false,
        error: "recipient-access-refused",
      });
    });

    it("throws for an access that is no access level", async () => {
      const space = await roomSpace();

      await expect(processor.handleSocialSpaceOffer({
        type: RequestType.SocialSpaceOffer,
        space,
        profile: space,
        access: "ADMIN" as never,
      })).rejects.toThrow("access must be");
    });
  });

  describe("handleSocialSpaceRemove()", () => {
    it("removes a principal the access list names", async () => {
      const space = await roomSpace();

      expect(
        await processor.handleRequest({
          type: RequestType.SocialSpaceRemove,
          space,
          principal: other,
        }),
      ).toEqual({ removal: { removed: true } });
    });

    it("returns the refusal of a removal of the acting principal's own entry", async () => {
      const space = await roomSpace();

      expect(
        await processor.handleSocialSpaceRemove({
          type: RequestType.SocialSpaceRemove,
          space,
          principal: owner.did(),
        }),
      ).toEqual({ removal: { refused: "actor-entry" } });
    });
  });

  describe("handleSocialSpaceInvite()", () => {
    it("makes an open link on the shell's origin to the space, naming the space's kind and title", async () => {
      const space = await roomSpace();

      const made = await processor.handleRequest({
        type: RequestType.SocialSpaceInvite,
        space,
        access: "WRITE",
        shell: "https://shell.example",
      }) as { link: string };

      const link = new URL(made.link);
      expect(link.origin).toBe("https://shell.example");
      expect(link.pathname).toBe("/join");
      expect(parseInviteLink(made.link)).toMatchObject({ space, host: HOST });
      const listed = await runtime.storageManager.administerInvites!(space, {
        operation: "list",
        body: {},
      }) as { access: string; maxUses: number }[];
      expect(listed).toEqual([
        expect.objectContaining({ access: "WRITE", maxUses: 1000 }),
      ]);
    });

    it("makes a link addressed to a profile, admitting its principal alone, once", async () => {
      const space = await roomSpace();
      const profile = await othersProfile();

      const made = await processor.handleSocialSpaceInvite({
        type: RequestType.SocialSpaceInvite,
        space,
        access: "WRITE",
        profile,
        shell: "https://shell.example",
      });

      expect(made).toHaveProperty("link");
      const listed = await runtime.storageManager.administerInvites!(space, {
        operation: "list",
        body: {},
      });
      expect(listed).toEqual([
        expect.objectContaining({
          maxUses: 1,
          addressee: { principal: other, profile },
        }),
      ]);
    });

    it("returns the code the invitation service refuses a link with", async () => {
      const space = await roomSpace();
      const refusal = Object.assign(new Error("refused"), {
        name: "SpaceInviteRefusal",
        code: "not-owner",
      });
      using _refusing = stub(
        runtime.storageManager,
        "administerInvites",
        () => Promise.reject(refusal),
      );

      expect(
        await processor.handleSocialSpaceInvite({
          type: RequestType.SocialSpaceInvite,
          space,
          access: "WRITE",
          shell: "https://shell.example",
        }),
      ).toEqual({ refused: "not-owner" });
    });

    it("throws what making the invitation threw, where that is no refusal", async () => {
      const space = await roomSpace();
      using _failing = stub(
        SpaceInviteClient.prototype,
        "create",
        () => Promise.reject(new TypeError("the service went away")),
      );

      await expect(processor.handleSocialSpaceInvite({
        type: RequestType.SocialSpaceInvite,
        space,
        access: "WRITE",
        shell: "https://shell.example",
      })).rejects.toThrow("the service went away");
    });

    it("returns `space-not-social` for a space that is no social space", async () => {
      const space = await runtime.createSpace({});

      expect(
        await processor.handleSocialSpaceInvite({
          type: RequestType.SocialSpaceInvite,
          space,
          access: "READ",
          shell: "https://shell.example",
        }),
      ).toEqual({ refused: "space-not-social" });
    });

    it("returns `not-a-profile` for a link for a space whose root is no profile", async () => {
      const space = await roomSpace();

      expect(
        await processor.handleSocialSpaceInvite({
          type: RequestType.SocialSpaceInvite,
          space,
          access: "WRITE",
          profile: await roomSpace(),
          shell: "https://shell.example",
        }),
      ).toEqual({ refused: "not-a-profile" });
    });

    it("throws for an access a link may not admit", async () => {
      const space = await roomSpace();

      await expect(processor.handleSocialSpaceInvite({
        type: RequestType.SocialSpaceInvite,
        space,
        access: "OWNER" as never,
        shell: "https://shell.example",
      })).rejects.toThrow("access must be `READ` or `WRITE`");
    });
  });
});
