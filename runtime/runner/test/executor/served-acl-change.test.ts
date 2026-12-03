import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import type { URI } from "@commonfabric/memory/interface";
import { type ServedAclChange, Server } from "@commonfabric/memory/v2/server";
import { authorizeLoopbackSessionOpen } from "@commonfabric/memory/v2/session-open-auth";
import { describe, it } from "@commonfabric/test-support/test";
import { namesInstancesByDefault } from "../../src/builder/instance-name.ts";
import type { SpaceAccessChange } from "../../src/builder/types.ts";
import { TestStorageManager } from "../memory-v2-test-utils.ts";
import { PrincipalSessionFactory } from "../support/profile-create-host.ts";
import {
  type ServedAclChangeData,
  servedAclChangeData,
  servedAclChangeOf,
} from "../../src/executor/served-acl-change.ts";

const space = "did:key:served-acl-space";
const alice = "did:key:served-acl-alice";
const bob = "did:key:served-acl-bob";

/** Alice's change granting Bob `WRITE` in `space`, as data. */
const data: ServedAclChangeData = {
  space,
  actingPrincipal: alice,
  actingSession: "session-alice",
  capabilityRef: "event-consequence:evt-1",
  sourceEvent: { space, sidecarId: "of:sidecar", eventId: "evt-1" },
  changes: [{ principal: bob, level: "WRITE", actor: alice }],
};

describe("served-acl-change", () => {
  describe("servedAclChangeData()", () => {
    it("returns the change with its list in place of its function", () => {
      const change: ServedAclChange & ServedAclChangeData = {
        ...data,
        change: () => ({ [alice]: "OWNER" }),
      };

      expect(servedAclChangeData(change)).toEqual(data);
      expect("change" in servedAclChangeData(change)).toBe(false);
    });

    it("throws for a change that carries no list", () => {
      const { changes: _changes, ...unlisted } = data;
      const change: ServedAclChange = {
        ...unlisted,
        change: () => ({ [alice]: "OWNER" }),
      };

      expect(() => servedAclChangeData(change)).toThrow(
        `the access-list change to ${space} carries no change list`,
      );
    });
  });

  describe("servedAclChangeOf()", () => {
    it("returns a change whose function applies the list to the stored access list", () => {
      const change = servedAclChangeOf(data);

      expect(change.change({ [alice]: "OWNER" })).toEqual({
        [alice]: "OWNER",
        [bob]: "WRITE",
      });
      expect(() => change.change({ [bob]: "OWNER" })).toThrow(
        `which ${alice} does not hold`,
      );
      expect(servedAclChangeData(change)).toEqual(data);
    });

    it("has the memory server refuse a list naming the Home space, `*`, the space or the actor, leaving the list as it was", async () => {
      // A list no staging made: each change is one `grantSpaceAccess()` and
      // `revokeSpaceAccess()` refuse before staging, carried straight to the
      // server, which admits the change only through the function rebuilt
      // here.
      const actor = await Identity.generate();
      const member = (await Identity.generate()).did();
      const home = actor.did();
      const sidecarId = "of:stream-events:crafted";
      const server = new Server({
        namesInstances: namesInstancesByDefault,
        store: new URL(`memory://served-acl-crafted-${crypto.randomUUID()}`),
        authorizeSessionOpen: authorizeLoopbackSessionOpen,
        sessionOpenAuth: { audience: "did:key:z6Mk-served-acl-crafted" },
        acl: { mode: "enforce" },
        subscriptionRefreshDelayMs: 0,
      });
      const storage = TestStorageManager.create(
        { as: actor, memoryHost: new URL("memory://") },
        new PrincipalSessionFactory(server),
      );
      try {
        // The actor's Home gets its list when a session first opens on it,
        // and the shared space at its genesis.
        const opened = await storage.open(home).sync(`of:${home}` as URI);
        expect(opened.error).toBeUndefined();
        const shared = await storage.createSpace({
          [home]: "OWNER",
          [member]: "WRITE",
        });
        const lists: Record<string, unknown> = {};
        for (const space of [home, shared]) {
          lists[space] = (await server.readDocument(space, `of:${space}`))
            ?.value;
        }
        expect(lists[shared]).toEqual({ [home]: "OWNER", [member]: "WRITE" });
        expect(lists[home]).toEqual({ [home]: "OWNER" });
        await server.writeDocument(home, sidecarId, {
          entries: [{
            eventId: "e1",
            stream: { id: "of:crafted-stream", path: [] },
            firedAt: { user: home, session: "actor-session" },
          }],
        });
        const crafted: [string, string, SpaceAccessChange][] = [
          ["home-space", home, {
            principal: member as never,
            level: "READ",
            actor: home,
          }],
          ["principal-invalid", shared, {
            principal: "*" as never,
            level: "READ",
            actor: home,
          }],
          ["space-entry", shared, {
            principal: shared as never,
            level: "READ",
            actor: home,
          }],
          ["actor-entry", shared, {
            principal: home,
            level: undefined,
            actor: home,
          }],
        ];
        let localSeq = 0;
        for (const [code, space, change] of crafted) {
          const verdict = await server.commitServedAclChange({
            ...servedAclChangeOf({
              space,
              actingPrincipal: home,
              actingSession: "actor-session",
              capabilityRef: "event-consequence:e1",
              sourceEvent: { space: home, sidecarId, eventId: "e1" },
              changes: [change],
            }),
            sessionId: "crafted-holder",
            localSeq: ++localSeq,
          });

          expect(verdict).toEqual({
            refused: expect.stringContaining(`(\`${code}\`)`),
          });
          expect((await server.readDocument(space, `of:${space}`))?.value)
            .toEqual(lists[space]);
        }
      } finally {
        await storage.close();
        await server.close();
      }
    });

    it("throws for a list holding a change made by an actor other than the carried one", () => {
      const borrowed: ServedAclChangeData = {
        ...data,
        changes: [
          { principal: bob, level: "WRITE", actor: alice },
          { principal: bob, level: "OWNER", actor: bob },
        ],
      };

      expect(() => servedAclChangeOf(borrowed)).toThrow(
        `is made by ${alice}, but a change in it names ${bob} as its actor`,
      );
    });
  });
});
