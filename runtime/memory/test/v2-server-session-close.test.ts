import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";

import type { PresenceJoinResult, WatchSetResult } from "../v2.ts";
import { Server } from "../v2/server.ts";
import {
  type SessionLifecycleEvent,
  SessionRegistry,
} from "../v2/session-registry.ts";
import {
  connectPeer,
  openSession,
  request,
  type WirePeer,
} from "./support/wire-peer.ts";
import { testSessionOpenServerOptions } from "./v2-auth-test-helpers.ts";
import { describe, it } from "@commonfabric/test-support/test";

const SPACE = "did:key:z6Mk-session-close";
const OTHER_SPACE = "did:key:z6Mk-session-close-other";
const DOC = "of:session-close-doc";
const ROOM = "room-0123456789abcdefghijklmnop";

/** The serving identity the demand cases leave out, as a serving loop does. */
const SERVICE = "did:key:z6Mk-session-close-service";

const createServer = (name: string, sessions?: SessionRegistry): Server =>
  new Server({
    ...testSessionOpenServerOptions,
    store: new URL(`memory://memory-v2-session-close-${name}`),
    subscriptionRefreshDelayMs: "manual",
    ...(sessions === undefined ? {} : { sessions }),
  });

/** The ids of the sessions in `SPACE`'s demand set, as a serving loop reads it. */
const demanding = (server: Server): string[] =>
  server.demandForSpace(SPACE, { excludePrincipal: SERVICE }).map((share) =>
    share.sessionId
  );

/** Whether `SPACE` has a live client session, as a serving loop asks it. */
const hasClientSession = (server: Server): boolean =>
  server.hasLiveSessionsForSpace(SPACE, { excludePrincipal: SERVICE });

const close = (peer: WirePeer, space: string, sessionId: string) =>
  request<Record<string, never>>(peer, {
    type: "session.close",
    space,
    sessionId,
  });

const query = (peer: WirePeer, space: string, sessionId: string) =>
  request(peer, {
    type: "graph.query",
    space,
    sessionId,
    query: { roots: [] },
  });

const watchDoc = (peer: WirePeer, sessionId: string) =>
  request<WatchSetResult>(peer, {
    type: "session.watch.set",
    space: SPACE,
    sessionId,
    watches: [{
      id: "watch",
      kind: "graph",
      query: { roots: [{ id: DOC, selector: { path: [], schema: false } }] },
    }],
  });

const writeDoc = (peer: WirePeer, sessionId: string, localSeq: number) =>
  request(peer, {
    type: "transact",
    space: SPACE,
    sessionId,
    commit: {
      localSeq,
      reads: { confirmed: [], pending: [] },
      operations: [{ op: "set", id: DOC, value: { value: { n: localSeq } } }],
    },
  });

describe("session.close", () => {
  it("advertises `sessionClose`", async () => {
    const server = createServer("flag");
    try {
      const peer = await connectPeer(server);
      expect(peer.flags.sessionClose).toBe(true);
    } finally {
      await server.close();
    }
  });

  it("responds with an empty result, after which the session's requests get a `SessionError`", async () => {
    const server = createServer("refuses");
    try {
      const peer = await connectPeer(server);
      const { sessionId } = await openSession(peer, SPACE);
      expect((await query(peer, SPACE, sessionId)).ok).toBeDefined();
      expect((await close(peer, SPACE, sessionId)).ok).toEqual({});
      expect((await query(peer, SPACE, sessionId)).error?.name).toBe(
        "SessionError",
      );
    } finally {
      await server.close();
    }
  });

  it("leaves the connection's other sessions open", async () => {
    const server = createServer("others");
    try {
      const peer = await connectPeer(server);
      const closing = await openSession(peer, SPACE);
      const sameSpace = await openSession(peer, SPACE);
      const otherSpace = await openSession(peer, OTHER_SPACE);
      await close(peer, SPACE, closing.sessionId);
      expect((await query(peer, SPACE, sameSpace.sessionId)).ok).toBeDefined();
      expect((await query(peer, OTHER_SPACE, otherSpace.sessionId)).ok)
        .toBeDefined();
    } finally {
      await server.close();
    }
  });

  it("responds with a `SessionError` for a session the connection does not hold", async () => {
    const server = createServer("unheld");
    try {
      const holder = await connectPeer(server);
      const other = await connectPeer(server);
      const { sessionId } = await openSession(holder, SPACE);
      expect((await close(other, SPACE, sessionId)).error?.name).toBe(
        "SessionError",
      );
      expect((await query(holder, SPACE, sessionId)).ok).toBeDefined();
    } finally {
      await server.close();
    }
  });

  it("sends the closed session no further sync", async () => {
    const server = createServer("fan-out");
    try {
      const watcher = await connectPeer(server);
      const writer = await connectPeer(server);
      const closing = await openSession(watcher, SPACE);
      const staying = await openSession(watcher, SPACE);
      const writing = await openSession(writer, SPACE);
      await watchDoc(watcher, closing.sessionId);
      await watchDoc(watcher, staying.sessionId);
      await close(watcher, SPACE, closing.sessionId);

      expect((await writeDoc(writer, writing.sessionId, 1)).ok).toBeDefined();
      await server.accessForTestingOnly.flushScheduledSessions();

      // The session that stayed is the control: the write reached this
      // connection, and only for that session.
      expect(
        watcher.messages.map((message) =>
          message.type === "session/effect" ? message.sessionId : message.type
        ),
      ).toEqual([staying.sessionId]);
    } finally {
      await server.close();
    }
  });

  it("responds with an empty result on a connection the server has closed", async () => {
    // A client over an in-process transport does not hear its connection
    // close with the server, and waits for this answer before closing it.

    const server = createServer("closed-server");
    const peer = await connectPeer(server);
    const { sessionId } = await openSession(peer, SPACE);
    await server.close();

    expect((await close(peer, SPACE, sessionId)).ok).toEqual({});
  });

  it("leaves the session resumable under its token", async () => {
    const server = createServer("resume");
    try {
      const peer = await connectPeer(server);
      const opened = await openSession(peer, SPACE);
      await close(peer, SPACE, opened.sessionId);
      const resumed = await openSession(peer, SPACE, {
        sessionId: opened.sessionId,
        sessionToken: opened.sessionToken,
      });
      expect(resumed.resumed).toBe(true);
      expect(resumed.sessionId).toBe(opened.sessionId);
    } finally {
      await server.close();
    }
  });

  it("ends the session's presence memberships", async () => {
    const server = createServer("presence");
    try {
      const leaving = await connectPeer(server);
      const staying = await connectPeer(server);
      const left = await openSession(leaving, SPACE);
      const stayed = await openSession(staying, SPACE);
      for (
        const [peer, sessionId] of [
          [leaving, left.sessionId],
          [staying, stayed.sessionId],
        ] as const
      ) {
        const joined = await request<PresenceJoinResult>(peer, {
          type: "presence.join",
          space: SPACE,
          sessionId,
          room: ROOM,
        });
        expect(joined.ok).toBeDefined();
      }
      await request(leaving, {
        type: "presence.publish",
        space: SPACE,
        sessionId: left.sessionId,
        room: ROOM,
        revision: 1,
        name: "Ada",
        facets: {},
      });
      expect(staying.messages.map((message) => message.type)).toEqual([
        "presence/upsert",
      ]);
      staying.messages.length = 0;

      await close(leaving, SPACE, left.sessionId);

      expect(staying.messages.map((message) => message.type)).toEqual([
        "presence/remove",
      ]);
    } finally {
      await server.close();
    }
  });

  describe("demand", () => {
    // `Date.now()` stands still in each case, so no detach grace runs out
    // unless the case moves the clock on: a session leaves the demand set for
    // the reason the case names, and for no other.

    it("leaves the session out of the space's demand and of its live client sessions as it answers", async () => {
      const now = Date.now();
      using _now = stub(Date, "now", () => now);
      const server = createServer("demand-closed");
      try {
        const peer = await connectPeer(server);
        const { sessionId } = await openSession(peer, SPACE);
        await watchDoc(peer, sessionId);
        expect(demanding(server)).toEqual([sessionId]);
        expect(hasClientSession(server)).toBe(true);

        await close(peer, SPACE, sessionId);

        expect(demanding(server)).toEqual([]);
        expect(hasClientSession(server)).toBe(false);
      } finally {
        await server.close();
      }
    });

    it("leaves the space's other sessions in its demand", async () => {
      const now = Date.now();
      using _now = stub(Date, "now", () => now);
      const server = createServer("demand-other-stays");
      try {
        const peer = await connectPeer(server);
        const closing = await openSession(peer, SPACE);
        const staying = await openSession(peer, SPACE);
        await watchDoc(peer, closing.sessionId);
        await watchDoc(peer, staying.sessionId);

        await close(peer, SPACE, closing.sessionId);

        expect(demanding(server)).toEqual([staying.sessionId]);
        expect(hasClientSession(server)).toBe(true);
      } finally {
        await server.close();
      }
    });

    it("counts the session as demand again once it resumes", async () => {
      const now = Date.now();
      using _now = stub(Date, "now", () => now);
      const server = createServer("demand-resumed");
      try {
        const peer = await connectPeer(server);
        const opened = await openSession(peer, SPACE);
        await watchDoc(peer, opened.sessionId);
        await close(peer, SPACE, opened.sessionId);

        const resumed = await openSession(peer, SPACE, {
          sessionId: opened.sessionId,
          sessionToken: opened.sessionToken,
        });

        expect(resumed.resumed).toBe(true);
        expect(demanding(server)).toEqual([opened.sessionId]);
        expect(hasClientSession(server)).toBe(true);
      } finally {
        await server.close();
      }
    });

    it("tells the serving host that the session detached because its client closed it", async () => {
      const now = Date.now();
      using _now = stub(Date, "now", () => now);
      const server = createServer("demand-told");
      try {
        const peer = await connectPeer(server);
        const { sessionId } = await openSession(peer, SPACE);
        const told: SessionLifecycleEvent[] = [];
        server.setServerExecutionObserver({
          sessionChanged: (event) => {
            if (event.kind !== "opened") told.push(event);
          },
        });

        await close(peer, SPACE, sessionId);

        expect(told).toEqual([{
          kind: "detached",
          space: SPACE,
          sessionId,
          expiresAt: now + 30_000,
          closed: true,
        }]);
      } finally {
        await server.close();
      }
    });

    describe("of a session whose connection closed with no `session.close`", () => {
      // A connection that drops reads the same as one whose client, of a
      // build that sends no `session.close`, closed it: the session may come
      // back, so the server keeps it as it was for the detach grace.

      it("keeps the session in the space's demand and its live client sessions until the detach grace runs out", async () => {
        let now = Date.now();
        using _now = stub(Date, "now", () => now);
        const server = createServer(
          "demand-dropped",
          new SessionRegistry({ ttlMs: 1_000 }),
        );
        try {
          const peer = await connectPeer(server);
          const { sessionId } = await openSession(peer, SPACE);
          await watchDoc(peer, sessionId);

          peer.connection.close();

          expect(demanding(server)).toEqual([sessionId]);
          expect(hasClientSession(server)).toBe(true);
          now += 999;
          expect(demanding(server)).toEqual([sessionId]);
          now += 1;
          expect(demanding(server)).toEqual([]);
          expect(hasClientSession(server)).toBe(false);
        } finally {
          await server.close();
        }
      });

      it("lets the session resume on another connection under its token, with its demand", async () => {
        const now = Date.now();
        using _now = stub(Date, "now", () => now);
        const server = createServer("demand-dropped-resumed");
        try {
          const peer = await connectPeer(server);
          const opened = await openSession(peer, SPACE);
          await watchDoc(peer, opened.sessionId);
          peer.connection.close();

          const resumed = await openSession(await connectPeer(server), SPACE, {
            sessionId: opened.sessionId,
            sessionToken: opened.sessionToken,
          });

          expect(resumed.resumed).toBe(true);
          expect(demanding(server)).toEqual([opened.sessionId]);
        } finally {
          await server.close();
        }
      });
    });
  });
});
