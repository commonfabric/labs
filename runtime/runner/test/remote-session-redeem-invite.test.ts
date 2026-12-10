import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { Identity } from "@commonfabric/identity";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { aclDocId } from "@commonfabric/memory/acl";
import type { MemorySpace } from "@commonfabric/memory/interface";
import {
  createInviteCredentials,
  inviteCodeVerifier,
} from "@commonfabric/memory/space-invites";
import * as Engine from "@commonfabric/memory/v2/engine";
import { StandaloneMemoryServer } from "@commonfabric/memory/v2/standalone";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  createStorageAddressResolver,
  RemoteSessionFactory,
} from "../src/storage/v2-remote-session.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";

// This file runs on the real clock because it uses real WebSockets.
// Auto-advance treats a handshake in flight as idle time and jumps past the
// transport's bounds on a silent socket, so the transport abandons a socket
// that was about to open. The tests wait on round trips.
useRealClock();

const INVITE_HOST = "https://invites.example";

describe("RemoteSessionFactory.redeemInvite()", () => {
  // Every open here is signed, as on a deployment whose memory server
  // authenticates no connection.

  let server: StandaloneMemoryServer;
  let owner: Identity;
  let guest: Identity;
  let space: MemorySpace;
  let factory: RemoteSessionFactory;

  beforeEach(async () => {
    server = StandaloneMemoryServer.start({
      namesInstances: namesInstancesByDefault,
      acl: { mode: "enforce" },
      inviteHost: INVITE_HOST,
    });
    owner = await Identity.generate();
    guest = await Identity.generate();
    space = owner.did() as MemorySpace;
    factory = new RemoteSessionFactory(
      createStorageAddressResolver(server.url),
      guest,
    );
    Engine.applyCommit(await server.server.engineForSpace(space), {
      space,
      sessionId: "acl-seed",
      commitClass: "system",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: aclDocId(space),
          value: { value: { [owner.did()]: "OWNER" } },
        }],
      },
    });
  });

  afterEach(async () => {
    await factory.close();
    await server.close();
  });

  /** Issues a READ invitation from the owner, and returns its credentials. */
  const issue = async (): Promise<{ inviteId: string; code: string }> => {
    const credentials = createInviteCredentials();
    await server.server.invite({
      operation: "create",
      body: {
        inviteId: credentials.inviteId,
        codeVerifier: inviteCodeVerifier({
          host: INVITE_HOST,
          space,
          ...credentials,
        }),
        access: "READ",
        ttlSeconds: 60,
      },
      host: INVITE_HOST,
      space,
      principal: owner.did(),
      now: Date.now(),
    });
    return credentials;
  };

  it("returns the receipt, grants the invitation's access, and leaves no socket open", async () => {
    const invite = await issue();

    const receipt = await factory.redeemInvite(space, invite);
    const acl = await server.server.readDocument(space, aclDocId(space));

    expect(receipt).toEqual({
      outcome: "redeemed",
      redemption: { inviteId: invite.inviteId, did: guest.did() },
      currentAccess: "READ",
    });
    expect(acl?.value).toEqual({
      [owner.did()]: "OWNER",
      [guest.did()]: "READ",
    });
    expect(factory.getSizes().socketsOpen).toBe(0);
  });

  it("ends the session it opened on the server before it returns, which leaves the space no client session", async () => {
    // A session whose connection only closed would stay a client session for
    // its detach grace; the owner stands for the serving loop that asks.

    await factory.redeemInvite(space, await issue());

    expect(
      server.server.hasLiveSessionsForSpace(space, {
        excludePrincipal: owner.did(),
      }),
    ).toBe(false);
  });

  it("stops waiting for the answer to its close once the caller aborts, and leaves no socket open", async () => {
    // The stub holds the server's answer to the close: a request on an open
    // session asks first whether its space was deleted, and the one asked
    // once the invitation has been redeemed is the close's. The open asks
    // before it redeems.

    const controller = new AbortController();
    const cancelled = new Error("redemption cancelled for the test");
    const deletedSpaceRefusal = server.server.deletedSpaceRefusal.bind(
      server.server,
    );
    using _held = stub(
      server.server,
      "deletedSpaceRefusal",
      async (asked: string) => {
        const acl = await server.server.readDocument(space, aclDocId(space));
        if (
          !isObjectNotArray(acl?.value) || acl.value[guest.did()] === undefined
        ) {
          return deletedSpaceRefusal(asked);
        }
        controller.abort(cancelled);
        return await new Promise<never>(() => {});
      },
    );

    const failure = await factory.redeemInvite(
      space,
      await issue(),
      undefined,
      controller.signal,
    ).then(() => undefined, (error: unknown) => error);

    expect(failure).toBe(cancelled);
    expect(factory.getSizes().socketsOpen).toBe(0);
  });

  it("throws the service's refusal for a wrong code, and grants nothing", async () => {
    const { inviteId } = await issue();

    const failure = await factory.redeemInvite(space, {
      inviteId,
      code: createInviteCredentials().code,
    }).then(() => undefined, (error: unknown) => error as Error);
    const acl = await server.server.readDocument(space, aclDocId(space));

    expect(failure?.name).toBe("SpaceInviteRefusal");
    expect(acl?.value).toEqual({ [owner.did()]: "OWNER" });
  });
});
