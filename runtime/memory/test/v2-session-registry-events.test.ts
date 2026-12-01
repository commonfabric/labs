import { expect } from "@std/expect";
import {
  type SessionLifecycleEvent,
  SessionRegistry,
} from "../v2/session-registry.ts";
import { describe, it } from "@commonfabric/test-support/test";

const space = "did:key:z6MkSessionRegistryEventsSpace";

const openSession = (
  registry: SessionRegistry,
  sessionId: string,
  connection = `connection-${sessionId}`,
) =>
  registry.open(
    space,
    { sessionId, sessionToken: `token-${sessionId}` },
    0,
    connection,
    `did:key:z6Mk${sessionId}`,
  );

describe("session-registry", () => {
  describe("lifecycle events", () => {
    it("reports a session opened, detached with its expiry, and removed to its observer", () => {
      const registry = new SessionRegistry({ ttlMs: 60_000 });
      const events: SessionLifecycleEvent[] = [];
      registry.setObserver((event) => events.push(event));

      openSession(registry, "one");
      registry.detach(space, "one", "connection-one");
      registry.remove(space, "one");

      expect(events.map((event) => event.kind)).toEqual([
        "opened",
        "detached",
        "removed",
      ]);
      expect(events[0]).toEqual({
        kind: "opened",
        space,
        sessionId: "one",
        principal: "did:key:z6Mkone",
      });
      const detached = events[1];
      expect(detached.kind === "detached" && detached.expiresAt > Date.now())
        .toBe(true);
      expect(events[2]).toEqual({ kind: "removed", space, sessionId: "one" });
    });

    it("reports a session its client closed as detached and closed, and holds it as not demand", () => {
      const registry = new SessionRegistry({ ttlMs: 60_000 });
      const events: SessionLifecycleEvent[] = [];
      openSession(registry, "closing");
      registry.setObserver((event) => events.push(event));

      registry.close(space, "closing", "connection-closing");

      expect(events).toEqual([{
        kind: "detached",
        space,
        sessionId: "closing",
        expiresAt: registry.get(space, "closing")?.expiresAt,
        closed: true,
      }]);
      expect(registry.get(space, "closing")?.notDemand).toBe(true);
      // A mirror built from the snapshot learns from the open that the
      // session is not demand, which is all the close changed.
      expect(registry.snapshot()).toEqual([
        {
          kind: "opened",
          space,
          sessionId: "closing",
          principal: "did:key:z6Mkclosing",
          notDemand: true,
        },
        {
          kind: "detached",
          space,
          sessionId: "closing",
          expiresAt: registry.get(space, "closing")?.expiresAt,
        },
      ]);
    });

    it("closes nothing for a connection that does not hold the session", () => {
      const registry = new SessionRegistry({ ttlMs: 60_000 });
      const events: SessionLifecycleEvent[] = [];
      openSession(registry, "held");
      registry.setObserver((event) => events.push(event));

      registry.close(space, "held", "connection-other");

      expect(events).toEqual([]);
      expect(registry.get(space, "held")?.ownerConnectionId).toBe(
        "connection-held",
      );
      expect(registry.get(space, "held")?.notDemand).toBeUndefined();
    });

    it("reports nothing once the observer is withdrawn", () => {
      const registry = new SessionRegistry();
      const events: SessionLifecycleEvent[] = [];
      registry.setObserver((event) => events.push(event));
      registry.setObserver(undefined);

      openSession(registry, "quiet");

      expect(events).toEqual([]);
    });

    it("snapshots every live session as an opened event, with a detached event after one awaiting its expiry", () => {
      const registry = new SessionRegistry({ ttlMs: 60_000 });
      openSession(registry, "attached");
      openSession(registry, "waiting");
      registry.detach(space, "waiting", "connection-waiting");

      const snapshot = registry.snapshot();

      expect(snapshot.map((event) => [event.kind, event.sessionId])).toEqual([
        ["opened", "attached"],
        ["opened", "waiting"],
        ["detached", "waiting"],
      ]);
    });

    it("snapshots one space's sessions alone when given the space", () => {
      const registry = new SessionRegistry({ ttlMs: 60_000 });
      const elsewhere = "did:key:z6MkSessionRegistryEventsElsewhere";
      openSession(registry, "here");
      registry.open(
        elsewhere,
        { sessionId: "there", sessionToken: "token-there" },
        0,
        "connection-there",
        "did:key:z6Mkthere",
      );
      registry.detach(elsewhere, "there", "connection-there");

      expect(
        registry.snapshot(space).map((event) => [event.kind, event.sessionId]),
      ).toEqual([["opened", "here"]]);
      expect(
        registry.snapshot(elsewhere).map((
          event,
        ) => [event.kind, event.space, event.sessionId]),
      ).toEqual([
        ["opened", elsewhere, "there"],
        ["detached", elsewhere, "there"],
      ]);
    });
  });
});
