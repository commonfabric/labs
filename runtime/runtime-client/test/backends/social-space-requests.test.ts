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
  ACLManager,
  inSpaceRootCause,
  type MemorySpace,
  Runtime,
  type RuntimeProgram,
  spaceMemberListAt,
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

/**
 * A Home reduced to the stream a join sends: `registerSharedSpace`, which
 * records each registration and returns `registered`. It has no chat
 * manager, so a join of a room says its acceptance is `missing`.
 */
const homeProgram: RuntimeProgram = {
  main: "/home.tsx",
  files: [{
    name: "/home.tsx",
    contents: `
import { handler, pattern, Writable } from "commonfabric";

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
  { status: "registered"; space: string }
>((event, { registered }) => {
  registered.push(event);
  return { status: "registered", space: event.space };
});

export default pattern(() => {
  const registered = new Writable<Registration[]>([]).for("registered");
  return {
    registered,
    registerSharedSpace: registerSharedSpace({ registered }),
  };
});`,
  }],
};

/** A principal no access list names until an invitation admits it. */
const joiner = await Identity.fromPassphrase("social space requests joiner");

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

  /** The runtimes a case made beside the owner's, disposed after it. */
  const others: Runtime[] = [];

  afterEach(async () => {
    for (const each of others.splice(0)) await each.dispose();
    await runtime.dispose();
    await server.close();
  });

  /**
   * A processor acting as `as`, over a runtime of its own on the test
   * server, with a Home stand-in as its home space's root when `withHome`.
   */
  async function processorAs(
    as: Identity,
    withHome = false,
  ): Promise<{ processor: RuntimeProcessor; runtime: Runtime }> {
    const theirs = new Runtime({
      apiUrl: new URL(HOST),
      storageManager: TestStorageManager.create(
        { as, memoryHost: new URL("memory://") },
        new PrincipalSessionFactory(server),
      ),
      experimental: { serverExecution: false },
    });
    others.push(theirs);
    if (withHome) {
      const homes = new PiecesController(
        createSession({ identity: as, spaceDid: as.did() }),
        theirs,
      );
      await homes.synced();
      await installCustomRoot(theirs, homes, homeProgram);
    }
    return {
      processor: buildProcessor({ runtime: theirs, identity: as }),
      runtime: theirs,
    };
  }

  /**
   * Stands in for the invitation service's HTTP preview of `runtime`, which
   * answers every request with `status` and `body`, and returns the stub.
   */
  function previewing(
    on: Runtime,
    body: unknown,
    status = 200,
  ): { restore(): void; calls: unknown[] } & Disposable {
    return stub(
      on,
      "fetch",
      () =>
        Promise.resolve(
          new Response(JSON.stringify(body), {
            status,
            headers: { "Content-Type": "application/json" },
          }),
        ),
    );
  }

  /**
   * Stands in for the invitation service's HTTP route on `on`, which hands
   * each request to the test server's invitation service as `as` would be
   * authenticated there, and returns the stub. The test's sessions cannot
   * carry an invitation, so a redemption goes over HTTP.
   */
  function servedAs(
    on: Runtime,
    as: Identity,
  ): { restore(): void; calls: unknown[] } & Disposable {
    return stub(
      on,
      "fetch",
      async (input: string | URL | Request, init?: RequestInit) => {
        const path = new URL(String(input)).pathname.split("/");
        const result = await server.invite(
          {
            host: HOST,
            space: decodeURIComponent(path.at(-3)!) as MemorySpace,
            principal: as.did(),
            now: Date.now(),
            operation: path.at(-1),
            body: JSON.parse(String(init?.body)),
          } as Parameters<MemoryV2Server.Server["invite"]>[0],
        );
        return new Response(JSON.stringify(result), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      },
    );
  }

  /** An open link to `space`, made by the owner's processor. */
  async function linkTo(space: MemorySpace): Promise<string> {
    const made = await processor.handleSocialSpaceInvite({
      type: RequestType.SocialSpaceInvite,
      space,
      access: "WRITE",
      shell: "https://shell.example",
    }) as { link: string };
    return made.link;
  }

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

  describe("handleSpaceInvitePreview()", () => {
    it("returns `invalid-link` for a link that carries no invitation, or a malformed one", async () => {
      for (
        const link of [
          "https://shell.example/somewhere",
          "https://shell.example/join?host=x&space=y&invite=z",
          42,
        ]
      ) {
        expect(
          await processor.handleSpaceInvitePreview({
            type: RequestType.SpaceInvitePreview,
            link: link as never,
          }),
        ).toEqual({ refused: "invalid-link" });
      }
    });

    it("returns `invite-foreign-host` for an invitation of another service", async () => {
      const link = new URL(await linkTo(await roomSpace()));
      link.searchParams.set("host", "https://elsewhere.example");

      expect(
        await processor.handleRequest({
          type: RequestType.SpaceInvitePreview,
          link: link.toString(),
        }),
      ).toEqual({ refused: "invite-foreign-host" });
    });

    it("returns what the invitation shows, and that a member holds access already", async () => {
      const space = await roomSpace();
      const link = await linkTo(space);
      using _previewing = previewing(runtime, {
        access: "WRITE",
        spaceKind: "fabrichat-room",
      });

      expect(
        await processor.handleSpaceInvitePreview({
          type: RequestType.SpaceInvitePreview,
          link,
        }),
      ).toEqual({
        space,
        preview: { access: "WRITE", spaceKind: "fabrichat-room" },
        member: true,
      });
    });

    it("returns that a principal the grant to every principal admits is no member", async () => {
      const space = await roomSpace();
      await new ACLManager(runtime, space).set("*", "WRITE");
      const link = await linkTo(space);
      const theirs = await processorAs(joiner);
      using _served = servedAs(theirs.runtime, joiner);

      expect(
        await theirs.processor.handleSpaceInvitePreview({
          type: RequestType.SpaceInvitePreview,
          link,
        }),
      ).toMatchObject({ space, member: false });
    });

    it("returns that a principal the space refuses holds no access", async () => {
      const link = await linkTo(await roomSpace());
      using _previewing = previewing(runtime, { access: "WRITE" });
      using _failing = stub(
        ACLManager.prototype,
        "get",
        () => Promise.reject(new Error("refused")),
      );
      using _refused = stub(
        runtime.storageManager,
        "spaceAccessError",
        () => new Error("refused"),
      );

      expect(
        await processor.handleSpaceInvitePreview({
          type: RequestType.SpaceInvitePreview,
          link,
        }),
      ).toMatchObject({ member: false });
    });

    it("throws what previewing threw, where that is no refusal", async () => {
      const link = await linkTo(await roomSpace());
      using _failing = stub(
        runtime,
        "fetch",
        () => Promise.reject(new TypeError("the network went away")),
      );

      await expect(processor.handleSpaceInvitePreview({
        type: RequestType.SpaceInvitePreview,
        link,
      })).rejects.toThrow("the network went away");
    });

    it("returns the code the invitation service refuses a preview with", async () => {
      const link = await linkTo(await roomSpace());
      using _previewing = previewing(runtime, { code: "not-addressee" }, 403);

      expect(
        await processor.handleSpaceInvitePreview({
          type: RequestType.SpaceInvitePreview,
          link,
        }),
      ).toEqual({ refused: "not-addressee" });
    });
  });

  describe("handleSpaceInviteJoin()", () => {
    it("redeems nothing for a member, and joins a user with no Home to nothing more", async () => {
      const space = await roomSpace();
      const link = await linkTo(space);
      using previewed = previewing(runtime, { access: "WRITE" });

      expect(
        await processor.handleSpaceInviteJoin({
          type: RequestType.SpaceInviteJoin,
          link,
        }),
      ).toEqual({ space });
      expect(previewed.calls.length).toBe(1);
    });

    it("redeems the invitation for a principal it admits, and joins their Home to the space", async () => {
      const space = await roomSpace();
      const link = await linkTo(space);
      const theirs = await processorAs(joiner, true);
      // The test's sessions cannot carry an invitation, so redemption goes to
      // the service over HTTP, where this stands in for it: it previews, and
      // it redeems by granting the joiner as the service would.
      const asked: string[] = [];
      using _service = stub(
        theirs.runtime,
        "fetch",
        async (input: string | URL | Request) => {
          const operation = new URL(String(input)).pathname.split("/").pop()!;
          asked.push(operation);
          if (operation === "redeem") {
            await new ACLManager(runtime, space).set(joiner.did(), "WRITE");
          }
          return new Response(
            JSON.stringify(
              operation === "redeem"
                ? {
                  outcome: "redeemed",
                  redemption: { inviteId: "i", did: joiner.did() },
                  currentAccess: "WRITE",
                }
                : { access: "WRITE", spaceKind: "fabrichat-room" },
            ),
            { status: 200, headers: { "Content-Type": "application/json" } },
          );
        },
      );

      const joined = await theirs.processor.handleRequest({
        type: RequestType.SpaceInviteJoin,
        link,
      });

      expect(asked).toEqual(["preview", "redeem"]);
      expect(joined).toEqual({
        space,
        joined: { decision: "registered", listed: false, accept: "missing" },
      });
    });

    it("redeems the invitation for a principal the grant to every principal admits, which makes them a member", async () => {
      const space = await roomSpace();
      await new ACLManager(runtime, space).set("*", "WRITE");
      const link = await linkTo(space);
      const theirs = await processorAs(joiner);
      using served = servedAs(theirs.runtime, joiner);

      expect(
        await theirs.processor.handleSpaceInviteJoin({
          type: RequestType.SpaceInviteJoin,
          link,
        }),
      ).toEqual({ space });
      expect(served.calls.length).toBe(2);
      const fresh = (await processorAs(owner)).runtime;
      expect(await new ACLManager(fresh, space).get()).toMatchObject({
        [joiner.did()]: "WRITE",
        "*": "WRITE",
      });
      expect(spaceMemberListAt(fresh, fresh.edit(), space)?.principals)
        .toHaveProperty(joiner.did(), "WRITE");
    });

    it("redeems nothing for a principal with an entry of its own beside the grant to every principal", async () => {
      const space = await roomSpace();
      await new ACLManager(runtime, space).set("*", "WRITE");
      await new ACLManager(runtime, space).set(joiner.did(), "READ");
      const link = await linkTo(space);
      const theirs = await processorAs(joiner);
      using served = servedAs(theirs.runtime, joiner);

      expect(
        await theirs.processor.handleSpaceInviteJoin({
          type: RequestType.SpaceInviteJoin,
          link,
        }),
      ).toEqual({ space });
      expect(served.calls.length).toBe(1);
      const listed = await runtime.storageManager.administerInvites!(space, {
        operation: "receipts",
        body: {},
      });
      expect(listed).toEqual([]);
    });

    it("returns the code the invitation service refuses a join with", async () => {
      const link = await linkTo(await roomSpace());
      const theirs = await processorAs(joiner);
      using _previewing = previewing(
        theirs.runtime,
        { code: "invite-unavailable" },
        410,
      );

      expect(
        await theirs.processor.handleSpaceInviteJoin({
          type: RequestType.SpaceInviteJoin,
          link,
        }),
      ).toEqual({ refused: "invite-unavailable" });
    });

    it("throws what reading the access list threw, where that is no refusal", async () => {
      const link = await linkTo(await roomSpace());
      using _previewing = previewing(runtime, { access: "WRITE" });
      using _failing = stub(
        ACLManager.prototype,
        "get",
        () => Promise.reject(new TypeError("the store went away")),
      );

      await expect(processor.handleSpaceInviteJoin({
        type: RequestType.SpaceInviteJoin,
        link,
      })).rejects.toThrow("the store went away");
    });

    it("returns `invalid-link` for a link that carries no invitation", async () => {
      expect(
        await processor.handleSpaceInviteJoin({
          type: RequestType.SpaceInviteJoin,
          link: "https://shell.example/somewhere",
        }),
      ).toEqual({ refused: "invalid-link" });
    });
  });
});
