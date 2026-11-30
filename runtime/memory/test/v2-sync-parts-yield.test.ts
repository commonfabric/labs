/**
 * A response's sync sent in parts with the thread given up between them
 * (`Server`'s `watchWalkYield` option), through a connection whose `turn`
 * the cases supply: what a case does part way through a send, it does from
 * `whileWaiting`, which runs each time the send gives up the thread.
 */

import { expect } from "@std/expect";
import { dirname, fromFileUrl, toFileUrl } from "@std/path";
import { stub } from "@std/testing/mock";

import { yieldToEventLoop } from "@commonfabric/async/sleep";
import { Identity } from "@commonfabric/identity";

import type { MemorySpace } from "../interface.ts";

import {
  encodeMemoryBoundary,
  type EntitySnapshot,
  getMemoryProtocolFlags,
  type HelloOkMessage,
  MEMORY_PROTOCOL,
  resetServerExecutionConfig,
  type ResponseMessage,
  type ServerMessage,
  type SessionOpenResult,
  type SessionSync,
  setServerExecutionConfig,
  type WatchSetResult,
} from "../v2.ts";
import { connect, loopback } from "../v2/client.ts";
import { applyCommit, close, open } from "../v2/engine.ts";
import {
  encodeSyncPartsLazily,
  type PartLimits,
  serverMessageSync,
  SyncPartAssembler,
} from "../v2/message-parts.ts";
import { Server } from "../v2/server.ts";
import { resolveSpaceStoreUrl } from "../v2/storage-path.ts";
import {
  testSessionOpenAuthFactory,
  testSessionOpenServerOptions,
} from "./v2-auth-test-helpers.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const SPACE = "did:key:z6Mk-sync-parts-yield";
const PRINCIPAL = "did:key:z6Mk-sync-parts-yield-reader";
const DOCS = 60;
const PART_BYTES = 4096;
const TRANSPORT: PartLimits = { bytes: 1 << 20, values: null };

const docId = (index: number) => `of:doc-${index}`;

/** The ids a message's sync upserts, in order. */
const upsertsOf = (message: ServerMessage): string[] =>
  (serverMessageSync(message)?.upserts ?? []).map((entry) => entry.id);

describe("sync parts with the thread given up between them", () => {
  describe("encodeSyncPartsLazily()", () => {
    const session = { space: SPACE, sessionId: "session-1" };
    const sync = (count: number): SessionSync =>
      ({
        type: "sync",
        fromSeq: 0,
        toSeq: 9,
        upserts: Array.from({ length: count }, (_, index) => ({
          branch: "",
          id: docId(index),
          seq: index + 1,
          doc: { value: { index, text: "x".repeat(200 + 10 * index) } },
        })),
        removes: [{ branch: "", id: "of:removed" }],
      }) as SessionSync;
    const response = (count: number): ServerMessage =>
      ({
        type: "response",
        requestId: "request",
        ok: { serverSeq: 9, sync: sync(count) },
      }) as ServerMessage;
    const limits: PartLimits = { bytes: PART_BYTES, values: null };
    const identity = (message: ServerMessage) => message;

    it("yields parts that fit the bound and join to the sync", () => {
      const message = response(DOCS);

      const parts = [
        ...encodeSyncPartsLazily(message, session, limits, identity),
      ];

      expect(parts.length).toBeGreaterThan(3);
      for (const [prepared, payload] of parts) {
        expect(payload).toBe(encodeMemoryBoundary(prepared));
        expect(new TextEncoder().encode(payload).length).toBeLessThanOrEqual(
          PART_BYTES,
        );
      }
      const assembler = new SyncPartAssembler();
      let whole: ServerMessage | undefined;
      for (const [prepared] of parts) {
        expect(whole).toBeUndefined();
        whole = assembler.accept(prepared, session);
      }
      expect(whole).toEqual(message);
    });

    it("encodes a part when it is asked for and no sooner", () => {
      let encoded = 0;
      const parts = encodeSyncPartsLazily(
        response(DOCS),
        session,
        limits,
        identity,
        (message) => {
          encoded += upsertsOf(message).length;
          return encodeMemoryBoundary(message);
        },
      );

      expect(encoded).toBe(0);
      const first = parts.next();

      expect(encoded).toBeGreaterThan(0);
      expect(upsertsOf(first.value![0]).length).toBeLessThan(DOCS);
      const afterFirst = encoded;
      parts.next();
      expect(encoded).toBeGreaterThan(afterFirst);
    });

    it("yields each part as `prepare` returned it", () => {
      const prepared = new Set<ServerMessage>();
      const parts = [
        ...encodeSyncPartsLazily(
          response(DOCS),
          session,
          limits,
          (message) => {
            const copy = { ...message };
            prepared.add(copy);
            return copy;
          },
        ),
      ];

      expect(parts.length).toBeGreaterThan(3);
      expect(parts.every(([part]) => prepared.has(part))).toBe(true);
    });

    it("cuts each part of a sync of text outside ASCII once", () => {
      // Each character takes three bytes, so a part sized by its characters
      // would come out three times too large and be cut again.
      const message: ServerMessage = {
        type: "response",
        requestId: "request",
        ok: {
          serverSeq: 9,
          sync: {
            type: "sync",
            fromSeq: 0,
            toSeq: 9,
            upserts: Array.from({ length: 400 }, (_, index) => ({
              branch: "",
              id: docId(index),
              seq: index + 1,
              doc: { value: { text: "\u6587".repeat(100) } },
            })),
            removes: [],
          },
        },
      } as ServerMessage;
      let encodes = 0;

      const parts = [
        ...encodeSyncPartsLazily(
          message,
          session,
          { bytes: 32 * 1024, values: null },
          identity,
          (part) => {
            encodes++;
            return encodeMemoryBoundary(part);
          },
        ),
      ];

      expect(parts.length).toBeGreaterThan(3);
      expect(encodes).toBe(parts.length);
      for (const [, payload] of parts) {
        expect(new TextEncoder().encode(payload).length).toBeLessThanOrEqual(
          32 * 1024,
        );
      }
    });

    it("yields an entry larger than the bound alone", () => {
      const message = response(3);
      const upserts = serverMessageSync(message)!.upserts;
      (upserts[1].doc as { value: { text: string } }).value.text = "y".repeat(
        2 * PART_BYTES,
      );

      const parts = [
        ...encodeSyncPartsLazily(message, session, limits, identity),
      ];

      expect(parts.map(([prepared]) => upsertsOf(prepared))).toContainEqual([
        docId(1),
      ]);
      expect(parts.flatMap(([prepared]) => upsertsOf(prepared))).toEqual([
        docId(0),
        docId(1),
        docId(2),
      ]);
    });

    it("yields a sync of one entry whole", () => {
      const message: ServerMessage = {
        type: "response",
        requestId: "request",
        ok: {
          serverSeq: 9,
          sync: { ...sync(1), removes: [] },
        },
      } as ServerMessage;

      const parts = [
        ...encodeSyncPartsLazily(message, session, limits, identity),
      ];

      expect(parts).toHaveLength(1);
      expect(parts[0][0]).toEqual(message);
    });

    it("keeps `more` on the last part of a sync that is itself a part", () => {
      const message = response(DOCS);
      (serverMessageSync(message) as { more?: true }).more = true;

      const parts = [
        ...encodeSyncPartsLazily(message, session, limits, identity),
      ];

      expect(
        parts.every(([prepared]) => serverMessageSync(prepared)!.more === true),
      ).toBe(true);
    });
  });

  describe("a watch set's response", () => {
    let server: Server;
    let turns: number;
    let whileWaiting: ((turn: number) => Promise<void> | void) | undefined;

    /**
     * A server that sends in parts of `PART_BYTES` with turns between, or
     * not, and walks in slices of `sliceMs`.
     */
    const serverNamed = (name: string, yields: boolean, sliceMs = Infinity) =>
      new Server({
        store: new URL(`memory://sync-parts-yield-${name}`),
        subscriptionRefreshDelayMs: "manual",
        authorizeSessionOpen: (message) =>
          typeof message.invocation?.iss === "string"
            ? message.invocation.iss
            : undefined,
        sessionOpenAuth: { audience: "did:key:z6Mk-sync-parts-audience" },
        ...(yields
          ? {
            watchWalkYield: {
              // By default a walk that never gives up the thread, so that
              // every turn is the send's.
              sliceMs,
              syncPartBytes: PART_BYTES,
              turn: async () => {
                turns++;
                await whileWaiting?.(turns);
              },
            },
          }
          : {}),
      });

    /**
     * Opens a session over a connection of its own, which records what it
     * is sent and, once `failAfter` messages have gone, fails to send. With
     * `failOnce`, it fails to send the message handed to it at that ordinal
     * and no other.
     */
    const openSession = async (
      onServer: Server,
      options: {
        failAfter?: number;
        failOnce?: number;
        resume?: SessionOpenResult;
      } = {},
    ) => {
      const messages: ServerMessage[] = [];
      let handed = 0;
      const connection = onServer.connect((message) => {
        const ordinal = handed++;
        if (
          (options.failAfter !== undefined &&
            messages.length >= options.failAfter) ||
          ordinal === options.failOnce
        ) {
          throw new Error("socket gone");
        }
        messages.push(message);
      }, TRANSPORT);
      await connection.receive(encodeMemoryBoundary({
        type: "hello",
        protocol: MEMORY_PROTOCOL,
        flags: getMemoryProtocolFlags(),
      }));
      const hello = messages[0] as HelloOkMessage;
      await connection.receive(encodeMemoryBoundary({
        type: "session.open",
        requestId: "open",
        space: SPACE,
        session: options.resume === undefined ? {} : {
          sessionId: options.resume.sessionId,
          sessionToken: options.resume.sessionToken,
        },
        invocation: {
          iss: PRINCIPAL,
          aud: hello.sessionOpen!.audience,
          challenge: hello.sessionOpen!.challenge.value,
        },
      }));
      const opened = messages.find((message) =>
        message.type === "response" && message.requestId === "open"
      ) as ResponseMessage<SessionOpenResult>;
      expect(opened.error).toBeUndefined();
      return { connection, messages, opened: opened.ok! };
    };

    type Session = Awaited<ReturnType<typeof openSession>>;

    /** Writes documents `from` up to `to` as one transaction of `session`. */
    const write = (
      session: Session,
      from: number,
      to: number,
      text: string,
      localSeq: number,
    ) =>
      session.connection.receive(encodeMemoryBoundary({
        type: "transact",
        requestId: `write-${localSeq}`,
        space: SPACE,
        sessionId: session.opened.sessionId,
        commit: {
          localSeq,
          reads: { confirmed: [], pending: [] },
          operations: Array.from({ length: to - from }, (_, index) => ({
            op: "set",
            id: docId(from + index),
            value: { value: { text: `${text} ${from + index}`.repeat(20) } },
          })),
        },
      }));

    /** Has `session` watch the first `count` documents. */
    const watch = (session: Session, count = DOCS) =>
      session.connection.receive(encodeMemoryBoundary({
        type: "session.watch.set",
        requestId: "watch",
        space: SPACE,
        sessionId: session.opened.sessionId,
        watches: [{
          id: "all",
          kind: "graph",
          query: {
            roots: Array.from({ length: count }, (_, index) => ({
              id: docId(index),
              selector: { path: [], schema: false },
            })),
          },
        }],
      }));

    /** A server holding the documents, a writer and a watcher on it. */
    const seeded = async (
      name: string,
      yields: boolean,
      watcherOptions: { failAfter?: number; failOnce?: number } = {},
    ) => {
      const seededServer = serverNamed(name, yields);
      const writer = await openSession(seededServer);
      await write(writer, 0, DOCS, "first", 1);
      const watcher = await openSession(seededServer, watcherOptions);
      await seededServer.flushSessions([SPACE]);
      const from = watcher.messages.length;
      turns = 0;
      return { seededServer, writer, watcher, from };
    };

    /** The sync the messages from `from` on carry, assembled from its parts. */
    const assembled = (session: Session, from: number) => {
      const assembler = new SyncPartAssembler();
      const target = { space: SPACE, sessionId: session.opened.sessionId };
      const wholes: ServerMessage[] = [];
      for (const message of session.messages.slice(from)) {
        const whole = assembler.accept(message, target);
        if (whole !== undefined) wholes.push(whole);
      }
      expect(assembler.pending).toBe(false);
      return wholes;
    };

    beforeEach(() => {
      turns = 0;
      whileWaiting = undefined;
    });

    afterEach(async () => {
      await server.close();
      resetServerExecutionConfig();
    });

    it("goes in parts that join to the response a server that sends whole gives", async () => {
      const whole = await seeded("whole", false);
      await watch(whole.watcher);
      const expected = whole.watcher.messages.slice(whole.from);
      await whole.seededServer.close();
      const { seededServer, watcher, from } = await seeded("parts", true);
      server = seededServer;

      await watch(watcher);

      const sent = watcher.messages.slice(from);
      expect(expected).toHaveLength(1);
      expect(sent.length).toBeGreaterThan(3);
      expect(turns).toBe(sent.length - 1);
      for (const message of sent) {
        expect(
          new TextEncoder().encode(encodeMemoryBoundary(message)).length,
        ).toBeLessThanOrEqual(PART_BYTES);
      }
      const [joined] = assembled(watcher, from);
      const ok = (message: ServerMessage) =>
        (message as ResponseMessage<WatchSetResult>).ok!;
      expect(ok(joined).serverSeq).toBe(ok(expected[0]).serverSeq);
      expect(ok(joined).sync.upserts.map((entry) => [entry.id, entry.doc]))
        .toEqual(
          ok(expected[0]).sync.upserts.map((entry) => [entry.id, entry.doc]),
        );
    });

    it("sends the first part in the step that records the sync as delivered, before the thread is given up", async () => {
      const { seededServer, watcher, from } = await seeded("first", true);
      server = seededServer;
      let sentAtFirstTurn: number | undefined;
      whileWaiting = (turn) => {
        if (turn === 1) sentAtFirstTurn = watcher.messages.length - from;
      };

      await watch(watcher);

      expect(sentAtFirstTurn).toBe(1);
    });

    it("sends a sync that fits one part whole, without giving up the thread", async () => {
      const { seededServer, watcher, from } = await seeded("small", true);
      server = seededServer;

      await watch(watcher, 2);

      expect(turns).toBe(0);
      const sent = watcher.messages.slice(from);
      expect(sent).toHaveLength(1);
      expect(serverMessageSync(sent[0])?.more).toBeUndefined();
      expect(upsertsOf(sent[0]).toSorted()).toEqual([docId(0), docId(1)]);
    });

    it("holds an effect built while parts are still to go until the last part has gone", async () => {
      const { seededServer, writer, watcher, from } = await seeded(
        "effect",
        true,
      );
      server = seededServer;
      whileWaiting = async (turn) => {
        if (turn !== 2) return;
        await write(writer, 0, 1, "second", 2);
        await server.flushSessions([SPACE]);
      };

      await watch(watcher);

      const sent = watcher.messages.slice(from);
      // Every part, the last one alone without `more`, and then the effect.
      expect(sent.map((message) => serverMessageSync(message)?.more)).toEqual(
        [...sent.slice(2).map(() => true), undefined, undefined],
      );
      expect(sent.length).toBeGreaterThan(4);
      expect(upsertsOf(sent.at(-1)!)).toEqual([docId(0)]);
      const [response, effect] = assembled(watcher, from);
      expect(response.type).toBe("response");
      expect(effect.type).toBe("session/effect");
      expect(
        (serverMessageSync(effect)!.upserts[0].doc?.value as { text: string })
          .text,
      ).toContain("second 0");
    });

    /** Whether the server records the watcher as holding document `index`. */
    const recordedAsHeld = (watcher: Session, index: number) =>
      server.accessForTestingOnly.sessionsForSpace(SPACE).some((state) =>
        state.id === watcher.opened.sessionId &&
        [...state.entities.values()].some((entry) => entry.id === docId(index))
      );

    /**
     * Has the writer change the first document and the fan-out build the
     * watcher's effect for it, which a send still going out in parts holds.
     */
    const changeFirst = async (writer: Session) => {
      await write(writer, 0, 1, "second", 2);
      await server.flushSessions([SPACE]);
    };

    it("rolls back an effect it held when the connection closes before the last part", async () => {
      const { seededServer, writer, watcher, from } = await seeded(
        "effect-closed",
        true,
      );
      server = seededServer;
      whileWaiting = async (turn) => {
        if (turn === 2) await changeFirst(writer);
        if (turn === 3) watcher.connection.close();
      };

      await watch(watcher);

      expect(watcher.messages.length - from).toBe(3);
      expect(recordedAsHeld(watcher, 1)).toBe(true);
      expect(recordedAsHeld(watcher, 0)).toBe(false);
    });

    it("drops an effect it held when another connection takes the session over before the last part", async () => {
      const { seededServer, writer, watcher, from } = await seeded(
        "effect-taken",
        true,
      );
      server = seededServer;
      let resumed: Session | undefined;
      whileWaiting = async (turn) => {
        if (turn === 2) await changeFirst(writer);
        if (turn === 3) {
          resumed = await openSession(server, { resume: watcher.opened });
        }
      };

      await watch(watcher);

      expect(resumed).toBeDefined();
      const syncs = watcher.messages.slice(from).filter((message) =>
        serverMessageSync(message) !== undefined
      );
      expect(syncs).toHaveLength(3);
      expect(
        syncs.every((message) => serverMessageSync(message)!.more === true),
      ).toBe(true);
    });

    it("rolls back an effect it held that fails to send after the last part", async () => {
      const counted = await seeded("effect-counted", true);
      await watch(counted.watcher);
      const parts = counted.watcher.messages.length - counted.from;
      await counted.seededServer.close();
      const { seededServer, writer, watcher, from } = await seeded(
        "effect-fails",
        true,
        { failAfter: counted.from + parts },
      );
      server = seededServer;
      whileWaiting = async (turn) => {
        if (turn === 2) await changeFirst(writer);
      };

      await watch(watcher);

      expect(watcher.messages.length - from).toBe(parts);
      expect(recordedAsHeld(watcher, 1)).toBe(true);
      expect(recordedAsHeld(watcher, 0)).toBe(false);
    });

    it("rolls back an effect it held, and does not send it, when a later part fails to send", async () => {
      // The socket fails the one part and would take what follows, which a
      // client would read as that sync's next part.
      const { seededServer, writer, watcher, from } = await seeded(
        "effect-after-failed-part",
        true,
        { failOnce: 4 },
      );
      server = seededServer;
      whileWaiting = async (turn) => {
        if (turn === 1) await changeFirst(writer);
      };

      await expect(watch(watcher)).rejects.toThrow("socket gone");

      const sent = watcher.messages.slice(from);
      expect(sent).toHaveLength(2);
      expect(sent.every((message) => serverMessageSync(message)?.more === true))
        .toBe(true);
      expect(recordedAsHeld(watcher, 1)).toBe(true);
      expect(recordedAsHeld(watcher, 0)).toBe(false);
    });

    it("sends a response that carries no sync while parts are still to go", async () => {
      const { seededServer, watcher, from } = await seeded("passes", true);
      server = seededServer;
      let passedAt: number | undefined;
      whileWaiting = async (turn) => {
        if (turn !== 2) return;
        // A request naming no space is handled outside the space's turn.
        await watcher.connection.receive(encodeMemoryBoundary({
          type: "session.close",
          requestId: "close-unknown",
          space: "did:key:z6Mk-sync-parts-yield-elsewhere",
          sessionId: "no-such-session",
        }));
        passedAt = watcher.messages.length - from;
      };

      await watch(watcher);

      const sent = watcher.messages.slice(from);
      const passed = sent.findIndex((message) =>
        message.type === "response" && message.requestId === "close-unknown"
      );
      expect(passedAt).toBeDefined();
      expect(passed).toBe(passedAt! - 1);
      expect(passed).toBeLessThan(sent.length - 1);
      expect(assembled(watcher, from).map((message) => message.type)).toEqual(
        ["response", "response"],
      );
    });

    it("sends the response to a watch addition whose walk gave up the thread in parts, and an effect built mid-send after the last", async () => {
      // The walk holds the space's publication lock and the send does not:
      // the fan-out that builds the effect takes the lock while parts are
      // still to go.
      setServerExecutionConfig(true);
      server = serverNamed("after-sliced-walk", true, 0);
      const writer = await openSession(server);
      await write(writer, 0, DOCS, "first", 1);
      const watcher = await openSession(server);
      await watcher.connection.receive(encodeMemoryBoundary({
        type: "session.watch.set",
        requestId: "views",
        space: SPACE,
        sessionId: watcher.opened.sessionId,
        watches: [],
        views: [{
          id: "screen",
          revision: 0,
          query: {
            roots: [{ id: docId(0), selector: { path: [], schema: false } }],
          },
          mode: "speculate",
          componentContractVersion: "1",
        }],
      }));
      await server.flushSessions([SPACE]);
      const from = watcher.messages.length;
      turns = 0;
      let turnsAtFirstPart: number | undefined;
      let partsAtEffect: number | undefined;
      whileWaiting = async (turn) => {
        const sent = watcher.messages.length - from;
        if (sent === 0 || turnsAtFirstPart !== undefined) return;
        turnsAtFirstPart = turn - 1;
        await write(writer, DOCS - 1, DOCS, "second", 2);
        await server.flushSessions([SPACE]);
        partsAtEffect = watcher.messages.length - from;
      };

      await watcher.connection.receive(encodeMemoryBoundary({
        type: "session.watch.add",
        requestId: "add",
        space: SPACE,
        sessionId: watcher.opened.sessionId,
        watches: [{
          id: "rest",
          kind: "graph",
          query: {
            roots: Array.from({ length: DOCS - 1 }, (_, index) => ({
              id: docId(index + 1),
              selector: { path: [], schema: false },
            })),
          },
        }],
      }));

      const sent = watcher.messages.slice(from);
      // The walk of the added roots gave up the thread at each of them.
      expect(turnsAtFirstPart).toBeGreaterThanOrEqual(DOCS - 1);
      expect(partsAtEffect).toBe(1);
      expect(sent.length).toBeGreaterThan(4);
      expect(sent.map((message) => serverMessageSync(message)?.more)).toEqual(
        [...sent.slice(2).map(() => true), undefined, undefined],
      );
      expect(sent[0]).toMatchObject({ type: "response", requestId: "add" });
      expect(upsertsOf(sent.at(-1)!)).toEqual([docId(DOCS - 1)]);
      expect(
        sent.slice(0, -1).flatMap(upsertsOf).toSorted(),
      ).toEqual(
        Array.from({ length: DOCS - 1 }, (_, index) => docId(index + 1))
          .toSorted(),
      );
    });

    it("starts the session's next request once the last part has gone", async () => {
      const { seededServer, watcher, from } = await seeded("next", true);
      server = seededServer;
      const watchAdd = server.watchAdd.bind(server);
      let sentWhenStarted: number | undefined;
      using _started = stub(server, "watchAdd", (...args) => {
        sentWhenStarted = watcher.messages.length - from;
        return watchAdd(...args);
      });
      let adding: Promise<void> | undefined;
      const thirdTurn = Promise.withResolvers<void>();
      const goOn = Promise.withResolvers<void>();
      whileWaiting = async (turn) => {
        if (turn === 2) {
          // The request waits for the sync, so the send cannot wait for it.
          adding = watcher.connection.receive(encodeMemoryBoundary({
            type: "session.watch.add",
            requestId: "add",
            space: SPACE,
            sessionId: watcher.opened.sessionId,
            watches: [],
          }));
        }
        if (turn === 3) {
          thirdTurn.resolve();
          await goOn.promise;
        }
      };

      const watching = watch(watcher);
      await thirdTurn.promise;
      // The send waits on `goOn`, so one turn of the event loop runs
      // everything else that can run, the added request's handling among it
      // if nothing held it back.
      await yieldToEventLoop();
      const startedMidSend = sentWhenStarted !== undefined;
      goOn.resolve();
      await watching;
      const parts = watcher.messages.length - from;
      await adding;

      expect(parts).toBeGreaterThan(3);
      expect(startedMidSend).toBe(false);
      expect(sentWhenStarted).toBe(parts);
      const sent = watcher.messages.slice(from);
      expect(sent.at(-1)).toMatchObject({ type: "response", requestId: "add" });
      expect(
        sent.slice(0, parts - 1).every((message) =>
          serverMessageSync(message)?.more === true
        ),
      ).toBe(true);
    });

    it("rejects the request's handling when a later part fails to send, and sends no more", async () => {
      const failing = await seeded("fails", true, { failAfter: 4 });
      server = failing.seededServer;

      await expect(watch(failing.watcher)).rejects.toThrow("socket gone");

      expect(failing.watcher.messages).toHaveLength(4);
      expect(turns).toBe(4 - failing.from);
    });

    it("sends no more parts once the connection has closed", async () => {
      const { seededServer, watcher, from } = await seeded("closed", true);
      server = seededServer;
      whileWaiting = (turn) => {
        if (turn === 2) watcher.connection.close();
      };

      await watch(watcher);

      expect(watcher.messages.length - from).toBe(2);
      expect(turns).toBe(2);
    });

    it("sends no more parts once another connection has taken the session over", async () => {
      const { seededServer, watcher, from } = await seeded("taken", true);
      server = seededServer;
      let resumed: Session | undefined;
      whileWaiting = async (turn) => {
        if (turn !== 2) return;
        resumed = await openSession(server, { resume: watcher.opened });
      };

      await watch(watcher);

      const parts = watcher.messages.slice(from).filter((message) =>
        serverMessageSync(message) !== undefined
      );
      expect(resumed).toBeDefined();
      expect(parts).toHaveLength(2);
      expect(turns).toBe(2);
    });
  });

  describe("a routed connection", () => {
    it("sends a watch set's response in one pass, without giving up the thread", async () => {
      // A routed host closes its socket on any message between the parts of
      // a split sync, so a routed connection's parts never go across turns
      // (`routed-data.test.ts` has the case through a routed host).
      const owner = (await Identity.fromRaw(new Uint8Array(32).fill(51))).did();
      const audience = (await Identity.fromRaw(new Uint8Array(32).fill(52)))
        .did();
      const space = owner;
      const root = await Deno.makeTempDir({ prefix: "sync-parts-routed-" });
      const store = toFileUrl(`${root}/`);
      let turns = 0;
      const server = new Server({
        store,
        subscriptionRefreshDelayMs: "manual",
        // A routed open is not signed: its principal is one the router
        // admitted.
        authorizeSessionOpen: () => undefined,
        authorizeConnection: () => undefined,
        sessionOpenAuth: { audience },
        ownsSpace: () => true,
        requireExplicitAcl: true,
        acl: { mode: "enforce" },
        watchWalkYield: {
          sliceMs: Infinity,
          syncPartBytes: PART_BYTES,
          turn: () => {
            turns++;
            return Promise.resolve();
          },
        },
      });
      try {
        // The space's access list and documents, written to its store
        // directly.
        const url = resolveSpaceStoreUrl(store, space as MemorySpace);
        await Deno.mkdir(dirname(fromFileUrl(url)), { recursive: true });
        const engine = await open({ url });
        applyCommit(engine, {
          sessionId: "seed",
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [
              {
                op: "set",
                id: `of:${space}`,
                value: { value: { [owner]: "OWNER" } },
              },
              ...Array.from({ length: DOCS }, (_, index) => ({
                op: "set" as const,
                id: docId(index),
                value: { value: { text: `routed ${index}`.repeat(20) } },
              })),
            ],
          },
        });
        close(engine);
        const messages: ServerMessage[] = [];
        const connection = server.connectRouted(
          (message) => messages.push(message),
          () => true,
          TRANSPORT,
        );
        await connection.receive(encodeMemoryBoundary({
          type: "hello",
          protocol: MEMORY_PROTOCOL,
          flags: getMemoryProtocolFlags(),
        }));
        connection.admitRoutedPrincipal(
          owner,
          Math.floor(Date.now() / 1000) + 600,
        );
        await connection.receive(encodeMemoryBoundary({
          type: "session.open",
          requestId: "open",
          space,
          principal: owner,
          session: {},
        }));
        const opened = messages.find((message) =>
          message.type === "response" && message.requestId === "open"
        ) as ResponseMessage<SessionOpenResult>;
        expect(opened.error).toBeUndefined();
        const from = messages.length;

        await connection.receive(encodeMemoryBoundary({
          type: "session.watch.set",
          requestId: "watch",
          space,
          sessionId: opened.ok!.sessionId,
          watches: [{
            id: "all",
            kind: "graph",
            query: {
              roots: Array.from({ length: DOCS }, (_, index) => ({
                id: docId(index),
                selector: { path: [], schema: false },
              })),
            },
          }],
        }));

        const sent = messages.slice(from);
        expect(turns).toBe(0);
        expect(sent).toHaveLength(1);
        expect(serverMessageSync(sent[0])?.more).toBeUndefined();
        expect(upsertsOf(sent[0]).toSorted()).toEqual(
          Array.from({ length: DOCS }, (_, index) => docId(index)).toSorted(),
        );
      } finally {
        await server.close();
        await Deno.remove(root, { recursive: true });
      }
    });
  });

  describe("a client", () => {
    it("takes a watch set's sync sent in parts across turns as the one sync, and the effect that follows it", async () => {
      let turns = 0;
      const server = new Server({
        ...testSessionOpenServerOptions,
        store: new URL("memory://sync-parts-yield-client"),
        subscriptionRefreshDelayMs: 0,
        watchWalkYield: {
          sliceMs: Infinity,
          syncPartBytes: PART_BYTES,
          turn: () => {
            turns++;
            return Promise.resolve();
          },
        },
      });
      const writerClient = await connect({ transport: loopback(server) });
      const watcherClient = await connect({
        transport: loopback(server, { syncParts: TRANSPORT }),
      });
      const operations = (text: string, count: number) =>
        Array.from({ length: count }, (_, index) => ({
          op: "set" as const,
          id: docId(index),
          value: { value: { text: `${text} ${index}`.repeat(20) } },
        }));
      try {
        const writer = await writerClient.mount(
          SPACE,
          {},
          testSessionOpenAuthFactory,
        );
        await writer.transact({
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: operations("first", DOCS),
        });
        const watcher = await watcherClient.mount(
          SPACE,
          {},
          testSessionOpenAuthFactory,
        );

        const view = await watcher.watchSet([{
          id: "all",
          kind: "graph",
          query: {
            roots: Array.from({ length: DOCS }, (_, index) => ({
              id: docId(index),
              selector: { path: [], schema: false },
            })),
          },
        }]);

        expect(turns).toBeGreaterThan(3);
        expect(view.entities.map((entity) => entity.id).toSorted()).toEqual(
          Array.from({ length: DOCS }, (_, index) => docId(index)).toSorted(),
        );
        const updates = view.subscribe();
        await writer.transact({
          localSeq: 2,
          reads: { confirmed: [], pending: [] },
          operations: operations("second", 1),
        });
        const next = await updates.next();
        const changed = next.value?.entities.find((entity: EntitySnapshot) =>
          entity.id === docId(0)
        );
        expect(
          (changed?.document as { value: { text: string } } | null)?.value
            .text,
        ).toContain("second 0");
      } finally {
        await writerClient.close();
        await watcherClient.close();
        await server.close();
      }
    });
  });
});
