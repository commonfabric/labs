/**
 * A storage manager sending the requests that act on a space through its
 * memory session there, over a real standalone server: a pattern-lifecycle
 * verb, an invitation's administration, and its redemption on a session's
 * open.
 */

import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import { aclDocId } from "@commonfabric/memory/acl";
import type { MemorySpace } from "@commonfabric/memory/interface";
import {
  createInviteCredentials,
  inviteCodeVerifier,
  type InviteMetadata,
} from "@commonfabric/memory/space-invites";
import * as Engine from "@commonfabric/memory/v2/engine";
import type { PatternLifecycleCall } from "@commonfabric/memory/v2/server";
import { StandaloneMemoryServer } from "@commonfabric/memory/v2/standalone";
import { useRealClock } from "@commonfabric/test-support/fake-clock";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { StorageManager } from "../src/storage/v2.ts";
import { namesInstancesByDefault } from "../src/builder/instance-name.ts";

// This file runs on the real clock because it uses real WebSockets.
// Auto-advance treats a handshake in flight as idle time and jumps past the
// transport's bounds on a silent socket, so the transport dials a second
// socket beside one that was about to open, and then abandons both. The
// tests wait on round trips.
useRealClock();

const INVITE_HOST = "https://invites.example";

describe("storage-session-requests", () => {
  let server: StandaloneMemoryServer;
  let owner: Identity;
  let space: MemorySpace;
  let cleanups: (() => Promise<void>)[];

  beforeEach(async () => {
    cleanups = [];
    server = StandaloneMemoryServer.start({
      namesInstances: namesInstancesByDefault,
      acl: { mode: "enforce" },
      inviteHost: INVITE_HOST,
    });
    cleanups.push(() => server.close());
    owner = await Identity.generate();
    space = owner.did() as MemorySpace;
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
    for (const cleanup of cleanups.reverse()) await cleanup();
  });

  const managerAs = (as: Identity) => {
    const manager = StorageManager.open({ as, memoryHost: server.url });
    cleanups.push(() => manager.close());
    return manager;
  };

  it("runs a pattern-lifecycle verb as the manager's principal, in the session its scoped addresses are keyed by, and returns its receipt", async () => {
    const calls: PatternLifecycleCall[] = [];
    server.server.setPatternLifecycleHandler((call) => {
      calls.push(call);
      return Promise.resolve({ ok: { pattern: "receipt" } });
    });

    const manager = managerAs(owner);
    const receipt = await manager.runPatternLifecycle(
      space,
      "upload",
      { program: { main: "/main.tsx" } },
    );

    expect(receipt).toEqual({ pattern: "receipt" });
    expect(calls).toEqual([{
      space,
      principal: owner.did(),
      sessionId: manager.scopeKeyIdentity().sessionId,
      verb: "upload",
      body: { program: { main: "/main.tsx" } },
    }]);
  });

  it("administers the space's invitations, and redeems one for a principal the access list does not name", async () => {
    const guest = await Identity.generate();
    const { inviteId, code } = createInviteCredentials();

    const created = await managerAs(owner).administerInvites(space, {
      operation: "create",
      body: {
        inviteId,
        codeVerifier: inviteCodeVerifier({
          host: INVITE_HOST,
          space,
          inviteId,
          code,
        }),
        access: "WRITE",
        ttlSeconds: 60,
      },
    }) as InviteMetadata;
    const receipt = await managerAs(guest).redeemInvite(space, {
      inviteId,
      code,
    });

    expect(created).toMatchObject({ inviteId, issuedBy: owner.did() });
    expect(receipt).toMatchObject({
      outcome: "redeemed",
      currentAccess: "WRITE",
    });
    expect(
      (await server.server.readDocument(space, aclDocId(space)))?.value,
    ).toEqual({ [owner.did()]: "OWNER", [guest.did()]: "WRITE" });
  });
});
