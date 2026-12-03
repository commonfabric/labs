import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import type { SessionViewInterest } from "@commonfabric/memory/v2";
import { describe, it } from "@commonfabric/test-support/test";
import {
  ServingPlane,
  servingPlaneEndpoint,
} from "../../src/executor/serving-port-plane.ts";
import {
  type BridgeNotices,
  type BridgeRequests,
  type PlaneNotices,
  type PlaneRequests,
  PortEndpoint,
} from "../../src/executor/serving-port-protocol.ts";
import { emptyServingLoopStats } from "../../src/executor/stats.ts";

const space = "did:key:z6MkPlaneSessionExpiry";

describe("serving-plane-sessions", () => {
  it("invalidates cached view interests when a detached session expires without a notice", async () => {
    const channel = new MessageChannel();
    const endpoint = servingPlaneEndpoint(channel.port1);
    const plane = new ServingPlane(endpoint);
    const bridge = new PortEndpoint<
      BridgeRequests,
      BridgeNotices,
      PlaneRequests,
      PlaneNotices
    >(channel.port2, () => {});
    let now = Date.now();
    using _now = stub(Date, "now", () => now);
    endpoint.onRequest("host.stats", emptyServingLoopStats);
    let reads = 0;
    const interest: SessionViewInterest = {
      handle: {
        sessionId: "a",
        sessionEpoch: "session",
        viewEpoch: "view",
        viewId: "view",
        revision: 1,
      },
      attached: false,
      view: { id: "view", revision: 1 } as SessionViewInterest["view"],
    };
    bridge.onRequest("server.viewInterestsForSpace", () => {
      reads++;
      return reads === 1 ? [interest] : [];
    });
    try {
      bridge.notify("observer.sessionChanged", {
        event: { kind: "opened", space, sessionId: "a" },
      });
      bridge.notify("observer.sessionChanged", {
        event: {
          kind: "detached",
          space,
          sessionId: "a",
          expiresAt: now + 100,
        },
      });
      await bridge.request("host.stats", null);
      expect(await plane.server.viewInterestsForSpace(space)).toEqual([
        interest,
      ]);
      expect(await plane.server.viewInterestsForSpace(space)).toEqual([
        interest,
      ]);
      expect(reads).toBe(1);
      now += 101;
      expect(await plane.server.viewInterestsForSpace(space)).toEqual([]);
      expect(reads).toBe(2);
      expect(plane.server.hasLiveSessionsForSpace(space)).toBe(false);
    } finally {
      await plane.close();
      bridge.close();
      channel.port1.close();
      channel.port2.close();
    }
  });

  it("counts no session that declared it is not demand as live, whoever signed it", async () => {
    // The declaration travels with the session's open, so the worker's
    // mirror leaves the session out where the server would.

    const channel = new MessageChannel();
    const endpoint = servingPlaneEndpoint(channel.port1);
    const plane = new ServingPlane(endpoint);
    const bridge = new PortEndpoint<
      BridgeRequests,
      BridgeNotices,
      PlaneRequests,
      PlaneNotices
    >(channel.port2, () => {});
    endpoint.onRequest("host.stats", emptyServingLoopStats);
    const service = "did:key:z6MkPlaneSessionService";
    try {
      bridge.notify("observer.sessionChanged", {
        event: {
          kind: "opened",
          space,
          sessionId: "mirror",
          principal: "did:key:z6MkPlaneSessionSomeoneElse",
          servingOwn: true,
          notDemand: true,
        },
      });
      await bridge.request("host.stats", null);
      expect(
        plane.server.hasLiveSessionsForSpace(space, {
          excludePrincipal: service,
        }),
      ).toBe(false);
    } finally {
      await plane.close();
      bridge.close();
      channel.port1.close();
      channel.port2.close();
    }
  });

  it("counts a session signed by the excluded principal as live unless it is a serving loop's own", async () => {
    // A client that signs with the serving loop's own key is still a
    // client, so the worker's mirror keeps it where the server would.

    const channel = new MessageChannel();
    const endpoint = servingPlaneEndpoint(channel.port1);
    const plane = new ServingPlane(endpoint);
    const bridge = new PortEndpoint<
      BridgeRequests,
      BridgeNotices,
      PlaneRequests,
      PlaneNotices
    >(channel.port2, () => {});
    endpoint.onRequest("host.stats", emptyServingLoopStats);
    const service = "did:key:z6MkPlaneSessionService";
    try {
      bridge.notify("observer.sessionChanged", {
        event: {
          kind: "opened",
          space,
          sessionId: "serving",
          principal: service,
          servingOwn: true,
        },
      });
      await bridge.request("host.stats", null);
      expect(
        plane.server.hasLiveSessionsForSpace(space, {
          excludePrincipal: service,
        }),
      ).toBe(false);

      bridge.notify("observer.sessionChanged", {
        event: {
          kind: "opened",
          space,
          sessionId: "client",
          principal: service,
        },
      });
      await bridge.request("host.stats", null);
      expect(
        plane.server.hasLiveSessionsForSpace(space, {
          excludePrincipal: service,
        }),
      ).toBe(true);
    } finally {
      await plane.close();
      bridge.close();
      channel.port1.close();
      channel.port2.close();
    }
  });

  it("counts no session its client closed as live, and reads no demand share for it, before its expiry", async () => {
    // The server keeps such a session resumable until its expiry, but no
    // longer as demand, and the detach it reports says so.

    const channel = new MessageChannel();
    const endpoint = servingPlaneEndpoint(channel.port1);
    const plane = new ServingPlane(endpoint);
    const bridge = new PortEndpoint<
      BridgeRequests,
      BridgeNotices,
      PlaneRequests,
      PlaneNotices
    >(channel.port2, () => {});
    const now = Date.now();
    using _now = stub(Date, "now", () => now);
    endpoint.onRequest("host.stats", emptyServingLoopStats);
    const service = "did:key:z6MkPlaneSessionService";
    const read: string[][] = [];
    bridge.onRequest("server.demandForSessions", ({ sessionIds }) => {
      read.push(sessionIds);
      return [];
    });
    try {
      for (const sessionId of ["closed", "dropped"]) {
        bridge.notify("observer.sessionChanged", {
          event: {
            kind: "opened",
            space,
            sessionId,
            principal: "did:key:z6MkPlaneSessionClient",
          },
        });
      }
      // The session whose connection dropped is the control: detached with no
      // close, it stays live and demand until its expiry.
      bridge.notify("observer.sessionChanged", {
        event: {
          kind: "detached",
          space,
          sessionId: "closed",
          expiresAt: now + 30_000,
          closed: true,
        },
      });
      bridge.notify("observer.sessionChanged", {
        event: {
          kind: "detached",
          space,
          sessionId: "dropped",
          expiresAt: now + 30_000,
        },
      });
      await bridge.request("host.stats", null);

      await plane.server.demandForSpace(space, { excludePrincipal: service });
      expect(read).toEqual([["dropped"]]);
      expect(
        plane.server.hasLiveSessionsForSpace(space, {
          excludePrincipal: service,
        }),
      ).toBe(true);

      bridge.notify("observer.sessionChanged", {
        event: { kind: "removed", space, sessionId: "dropped" },
      });
      await bridge.request("host.stats", null);

      expect(
        plane.server.hasLiveSessionsForSpace(space, {
          excludePrincipal: service,
        }),
      ).toBe(false);
    } finally {
      await plane.close();
      bridge.close();
      channel.port1.close();
      channel.port2.close();
    }
  });

  it("forgets a space's view interests once its last session is removed", async () => {
    const channel = new MessageChannel();
    const endpoint = servingPlaneEndpoint(channel.port1);
    const plane = new ServingPlane(endpoint);
    const bridge = new PortEndpoint<
      BridgeRequests,
      BridgeNotices,
      PlaneRequests,
      PlaneNotices
    >(channel.port2, () => {});
    endpoint.onRequest("host.stats", emptyServingLoopStats);
    bridge.onRequest("server.viewInterestsForSpace", () => []);
    try {
      for (const sessionId of ["a", "b"]) {
        bridge.notify("observer.sessionChanged", {
          event: { kind: "opened", space, sessionId },
        });
      }
      await bridge.request("host.stats", null);
      await plane.server.viewInterestsForSpace(space);
      expect(plane.heldViewInterestSpaces).toBe(1);

      bridge.notify("observer.sessionChanged", {
        event: { kind: "removed", space, sessionId: "a" },
      });
      await bridge.request("host.stats", null);
      await plane.server.viewInterestsForSpace(space);
      expect(plane.heldViewInterestSpaces).toBe(1);
      bridge.notify("observer.sessionChanged", {
        event: { kind: "removed", space, sessionId: "b" },
      });
      await bridge.request("host.stats", null);

      expect(plane.heldViewInterestSpaces).toBe(0);
    } finally {
      await plane.close();
      bridge.close();
      channel.port1.close();
      channel.port2.close();
    }
  });

  it("keeps no view interests for a space whose last session lapsed", async () => {
    const channel = new MessageChannel();
    const endpoint = servingPlaneEndpoint(channel.port1);
    const plane = new ServingPlane(endpoint);
    const bridge = new PortEndpoint<
      BridgeRequests,
      BridgeNotices,
      PlaneRequests,
      PlaneNotices
    >(channel.port2, () => {});
    let now = Date.now();
    using _now = stub(Date, "now", () => now);
    endpoint.onRequest("host.stats", emptyServingLoopStats);
    bridge.onRequest("server.viewInterestsForSpace", () => []);
    try {
      bridge.notify("observer.sessionChanged", {
        event: { kind: "opened", space, sessionId: "a" },
      });
      bridge.notify("observer.sessionChanged", {
        event: {
          kind: "detached",
          space,
          sessionId: "a",
          expiresAt: now + 100,
        },
      });
      await bridge.request("host.stats", null);
      await plane.server.viewInterestsForSpace(space);
      expect(plane.heldViewInterestSpaces).toBe(1);

      now += 101;
      expect(await plane.server.viewInterestsForSpace(space)).toEqual([]);
      expect(plane.heldViewInterestSpaces).toBe(0);
      bridge.notify("observer.sessionChanged", {
        event: { kind: "removed", space, sessionId: "a" },
      });
      await bridge.request("host.stats", null);

      expect(plane.heldViewInterestSpaces).toBe(0);
    } finally {
      await plane.close();
      bridge.close();
      channel.port1.close();
      channel.port2.close();
    }
  });
});
