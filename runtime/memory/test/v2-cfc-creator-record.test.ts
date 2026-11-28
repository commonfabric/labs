import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import { taggedHashStringOf } from "@commonfabric/data-model";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  creatorPinRefusal,
  creatorRecordRefusal,
} from "../v2/cfc-creator-record.ts";
import {
  applyCommit,
  type ApplyCommitOptions,
  close,
  type Engine,
  open,
  read,
} from "../v2/engine.ts";
import { Server } from "../v2/server.ts";
import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  type HelloOkMessage,
  MEMORY_PROTOCOL,
  ProtocolError,
  type ResponseMessage,
  type ServerMessage,
  type SessionOpenAuthMetadata,
} from "../v2.ts";

const ALICE = "did:key:z6MkaliceAliceAliceAliceAliceAliceAliceAlice";
const BOB = "did:key:z6MkbobBobBobBobBobBobBobBobBobBobBobBobBobBo";
const SERVICE = "did:key:z6MkserviceServiceServiceServiceServiceSe";

describe("cfc-creator-record", () => {
  describe("creatorRecordRefusal()", () => {
    it("returns `undefined` for a new record naming the session's principal", () => {
      expect(creatorRecordRefusal(undefined, ALICE, [ALICE])).toBeUndefined();
    });

    it("returns `undefined` for a new record naming the root issuer the session acts under", () => {
      expect(creatorRecordRefusal(undefined, ALICE, [BOB, ALICE]))
        .toBeUndefined();
    });

    it("returns `undefined` where nothing is stored or proposed, or the stored record is kept", () => {
      expect(creatorRecordRefusal(undefined, undefined, [BOB])).toBeUndefined();
      expect(creatorRecordRefusal(ALICE, ALICE, [BOB])).toBeUndefined();
    });

    it("returns a reason for a new record naming anyone but the session's principal", () => {
      expect(creatorRecordRefusal(undefined, ALICE, [BOB])).toMatch(
        /only its own principal/,
      );
      expect(creatorRecordRefusal(undefined, ALICE, [])).toMatch(
        /only its own principal/,
      );
      expect(creatorRecordRefusal(undefined, { did: BOB }, [BOB])).toMatch(
        /only its own principal/,
      );
    });

    it("returns a reason for a stored record changed or removed, even by the principal it names", () => {
      expect(creatorRecordRefusal(ALICE, BOB, [BOB])).toMatch(/once/);
      expect(creatorRecordRefusal(ALICE, undefined, [ALICE])).toMatch(/once/);
    });
  });

  describe("a commit the engine applies", () => {
    let path: string;
    let engine: Engine;
    let localSeq: number;

    beforeEach(async () => {
      path = await Deno.makeTempFile({ suffix: ".sqlite" });
      engine = await open({ url: toFileUrl(path) });
      localSeq = 0;
    });

    afterEach(async () => {
      close(engine);
      await Deno.remove(path);
    });

    const commitAs = (
      principal: string,
      operations: unknown[],
      options: Partial<ApplyCommitOptions> = {},
    ) =>
      applyCommit(engine, {
        sessionId: "s:a",
        space: ALICE,
        principal,
        commit: {
          localSeq: ++localSeq,
          reads: { confirmed: [], pending: [] },
          operations,
        } as never,
        ...options,
      });

    const piece = "of:piece-result";
    const child = "of:child-result";
    const pointer = { identity: "pattern-a", symbol: "default" };

    const storedCreator = (id: string) =>
      (read(engine, { id }) as { creator?: unknown } | null)?.creator;

    const create = (id: string, creator: string) => ({
      op: "set",
      id,
      value: { value: {}, patternIdentity: pointer, creator },
    });

    it("commits a client's create of a piece recording its own principal", () => {
      commitAs(ALICE, [create(piece, ALICE)]);
      expect(storedCreator(piece)).toBe(ALICE);
    });

    it("commits a handler-placed child recording the creator of its producer, where that is the session's principal", () => {
      commitAs(ALICE, [create(piece, ALICE)]);
      commitAs(ALICE, [
        { op: "set", id: "of:receipt", value: { value: {} } },
        create(child, ALICE),
      ]);
      expect(storedCreator(child)).toBe(ALICE);
    });

    it("throws on a client's create of a piece recording another principal, by a set, a patch or a move", () => {
      expect(() => commitAs(BOB, [create(piece, ALICE)])).toThrow(
        ProtocolError,
      );
      commitAs(BOB, [{
        op: "set",
        id: piece,
        value: { value: { who: ALICE }, patternIdentity: pointer },
      }]);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{ op: "add", path: "/creator", value: ALICE }],
        }])
      ).toThrow(/only its own principal/);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{ op: "move", from: "/value/who", path: "/creator" }],
        }])
      ).toThrow(/only its own principal/);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{
            op: "replace",
            path: "",
            value: { value: {}, patternIdentity: pointer, creator: ALICE },
          }],
        }])
      ).toThrow(/only its own principal/);
      expect(storedCreator(piece)).toBeUndefined();
    });

    it("throws on a client's child recording another principal's creator", () => {
      commitAs(ALICE, [create(piece, ALICE)]);
      expect(() => commitAs(BOB, [create(child, ALICE)])).toThrow(
        /only its own principal/,
      );
      expect(storedCreator(child)).toBeUndefined();
    });

    it("throws on a record in a user-scoped instance or a content-addressed document", () => {
      expect(() => commitAs(BOB, [{ ...create(piece, ALICE), scope: "user" }]))
        .toThrow(/only its own principal/);
      const content = { forged: true };
      expect(() =>
        commitAs(BOB, [{
          op: "set",
          id: `cid:${taggedHashStringOf(content)}`,
          value: { value: content, creator: ALICE },
        }])
      ).toThrow(/never a piece/);
    });

    it("commits a record naming the root issuer of the session's proof chain", () => {
      commitAs(BOB, [create(piece, ALICE)], { capabilityPrincipal: ALICE });
      expect(storedCreator(piece)).toBe(ALICE);
    });

    it("throws on a change or a removal of a stored record, by a set or a patch", () => {
      commitAs(ALICE, [create(piece, ALICE)]);
      expect(() => commitAs(BOB, [create(piece, BOB)])).toThrow(/once/);
      expect(() =>
        commitAs(ALICE, [{
          op: "set",
          id: piece,
          value: { value: {}, patternIdentity: pointer },
        }])
      ).toThrow(/once/);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{ op: "replace", path: "/creator", value: BOB }],
        }])
      ).toThrow(/once/);
      expect(() =>
        commitAs(BOB, [{ op: "delete", id: piece }, create(piece, BOB)])
      ).toThrow(ProtocolError);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{ op: "move", from: "/creator", path: "/value/was" }],
        }])
      ).toThrow(/once/);
      expect(storedCreator(piece)).toBe(ALICE);
    });

    it("commits a write that keeps the stored record, and a delete of the document", () => {
      commitAs(ALICE, [create(piece, ALICE)]);
      commitAs(BOB, [{
        op: "set",
        id: piece,
        value: { value: { n: 1 }, patternIdentity: pointer, creator: ALICE },
      }]);
      commitAs(BOB, [{
        op: "patch",
        id: piece,
        patches: [{ op: "replace", path: "/value/n", value: 2 }],
      }]);
      expect(storedCreator(piece)).toBe(ALICE);
      commitAs(BOB, [{ op: "delete", id: piece }]);
      expect(read(engine, { id: piece })).toBeNull();
    });

    it("commits a record a `system` commit carries", () => {
      commitAs(SERVICE, [create(piece, BOB)], { commitClass: "system" });
      expect(storedCreator(piece)).toBe(BOB);
    });

    it("commits a record a delegated commit carries", () => {
      commitAs(SERVICE, [create(piece, BOB)], {
        delegated: { actingPrincipal: ALICE, capabilityRef: "grant:test" },
      });
      expect(storedCreator(piece)).toBe(BOB);
    });
  });

  describe("creatorPinRefusal()", () => {
    const pin = { patternIdentity: { identity: "pattern-a", symbol: "x" } };
    const piece = { value: {}, creator: ALICE };

    it("returns `undefined` for the creator's session writing, changing or removing the pin", () => {
      expect(creatorPinRefusal(piece, { ...piece, creatorPin: pin }, [ALICE]))
        .toBeUndefined();
      expect(
        creatorPinRefusal(
          { ...piece, creatorPin: pin },
          { ...piece, creatorPin: { patternIdentity: null } },
          [ALICE],
        ),
      ).toBeUndefined();
      expect(creatorPinRefusal({ ...piece, creatorPin: pin }, piece, [ALICE]))
        .toBeUndefined();
    });

    it("returns `undefined` for a pin the commit records with its creator", () => {
      expect(
        creatorPinRefusal(undefined, { ...piece, creatorPin: pin }, [ALICE]),
      ).toBeUndefined();
    });

    it("returns `undefined` for another session that leaves the pin as stored, and for a delete", () => {
      expect(
        creatorPinRefusal(
          { ...piece, creatorPin: pin },
          { ...piece, value: { n: 1 }, creatorPin: pin },
          [BOB],
        ),
      ).toBeUndefined();
      expect(creatorPinRefusal({ ...piece, creatorPin: pin }, undefined, [BOB]))
        .toBeUndefined();
    });

    it("names the refusal for another session's pin, change or removal", () => {
      const refusal = /only a session of a piece's creator pins/;
      expect(creatorPinRefusal(piece, { ...piece, creatorPin: pin }, [BOB]))
        .toMatch(refusal);
      expect(
        creatorPinRefusal(
          { ...piece, creatorPin: pin },
          { ...piece, creatorPin: {} },
          [BOB],
        ),
      ).toMatch(refusal);
      expect(creatorPinRefusal({ ...piece, creatorPin: pin }, piece, [BOB]))
        .toMatch(refusal);
      expect(
        creatorPinRefusal({ value: {} }, { value: {}, creatorPin: pin }, [BOB]),
      ).toMatch(refusal);
    });
  });

  describe("a piece's pin a commit writes", () => {
    let path: string;
    let engine: Engine;
    let localSeq: number;

    beforeEach(async () => {
      path = await Deno.makeTempFile({ suffix: ".sqlite" });
      engine = await open({ url: toFileUrl(path) });
      localSeq = 0;
    });

    afterEach(async () => {
      close(engine);
      await Deno.remove(path);
    });

    const commitAs = (
      principal: string,
      operations: unknown[],
      options: Partial<ApplyCommitOptions> = {},
    ) =>
      applyCommit(engine, {
        sessionId: "s:a",
        space: ALICE,
        principal,
        commit: {
          localSeq: ++localSeq,
          reads: { confirmed: [], pending: [] },
          operations,
        } as never,
        ...options,
      });

    const piece = "of:pinned-piece";
    const pointer = { identity: "pattern-a", symbol: "default" };
    const pin = { patternIdentity: pointer };
    const created = {
      value: {},
      patternIdentity: pointer,
      creator: ALICE,
      creatorPin: pin,
    };

    const storedPin = () =>
      (read(engine, { id: piece }) as { creatorPin?: unknown } | null)
        ?.creatorPin;

    it("commits the creator's session pinning the piece it creates, and changing the pin", () => {
      commitAs(ALICE, [{ op: "set", id: piece, value: created }]);
      expect(storedPin()).toEqual(pin);
      commitAs(ALICE, [{
        op: "patch",
        id: piece,
        patches: [{ op: "replace", path: "/creatorPin", value: {} }],
      }]);
      expect(storedPin()).toEqual({});
    });

    it("throws on another session's pin, change or removal, by a set, a patch or a move", () => {
      expect(() => commitAs(BOB, [{ op: "set", id: piece, value: created }]))
        .toThrow(ProtocolError);
      commitAs(ALICE, [{ op: "set", id: piece, value: created }]);
      const refusal = /only a session of a piece's creator pins/;
      expect(() =>
        commitAs(BOB, [{
          op: "set",
          id: piece,
          value: { ...created, creatorPin: {} },
        }])
      ).toThrow(refusal);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{
            op: "replace",
            path: "/creatorPin/patternIdentity",
            value: null,
          }],
        }])
      ).toThrow(refusal);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{ op: "remove", path: "/creatorPin" }],
        }])
      ).toThrow(refusal);
      expect(() =>
        commitAs(BOB, [{
          op: "patch",
          id: piece,
          patches: [{ op: "move", from: "/creatorPin", path: "/value/was" }],
        }])
      ).toThrow(refusal);
      expect(() =>
        commitAs(BOB, [{ op: "delete", id: piece }, {
          op: "set",
          id: piece,
          value: { ...created, creatorPin: {} },
        }])
      ).toThrow(refusal);
      expect(storedPin()).toEqual(pin);
    });

    it("commits another session's write that keeps the pin, and its delete of the piece", () => {
      commitAs(ALICE, [{ op: "set", id: piece, value: created }]);
      commitAs(BOB, [{
        op: "set",
        id: piece,
        value: { ...created, value: { n: 1 }, patternIdentity: null },
      }]);
      commitAs(BOB, [{
        op: "patch",
        id: piece,
        patches: [{ op: "add", path: "/value/n", value: 2 }],
      }]);
      expect(storedPin()).toEqual(pin);
      commitAs(BOB, [{ op: "delete", id: piece }]);
      expect(read(engine, { id: piece })).toBeNull();
    });

    it("commits a pin a `system` commit carries", () => {
      commitAs(SERVICE, [{ op: "set", id: piece, value: created }], {
        commitClass: "system",
      });
      expect(storedPin()).toEqual(pin);
    });
  });

  describe("a session's transact the server admits", () => {
    // A serving runtime's writes reach the store as `derived` commits, so
    // the server judges every session's records alike, a session of its own
    // delegating identity included.

    const SPACE = "did:key:z6Mk-creator-record-space";
    const AUDIENCE = "did:key:z6Mk-creator-record-audience";
    let requests = 0;

    const newServer = (): Server =>
      new Server({
        store: new URL(`memory://creator-record-${++requests}`),
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: (message) => {
          const iss = message.invocation?.iss;
          return typeof iss === "string" ? iss : undefined;
        },
        sessionOpenAuth: { audience: AUDIENCE },
        acl: { mode: "off", delegatingDids: [SERVICE] },
      });

    /** Opens a session of `principal` on a new connection to `server`. */
    const openSession = async (
      server: Server,
      principal: string,
    ): Promise<string> => {
      const messages: ServerMessage[] = [];
      const connection = server.connect((message) => messages.push(message));
      await connection.receive(encodeMemoryBoundary({
        type: "hello",
        protocol: MEMORY_PROTOCOL,
        flags: getMemoryProtocolFlags(),
      }));
      const hello = messages.shift() as HelloOkMessage;
      const sessionOpen = hello.sessionOpen as SessionOpenAuthMetadata;
      await connection.receive(encodeMemoryBoundary({
        type: "session.open",
        requestId: `open-${++requests}`,
        space: SPACE,
        session: {},
        invocation: {
          iss: principal,
          aud: sessionOpen.audience,
          challenge: sessionOpen.challenge.value,
        },
      }));
      const opened = messages.shift() as ResponseMessage<{ sessionId: string }>;
      expect(opened.error).toBeUndefined();
      return opened.ok!.sessionId;
    };

    const transact = (
      server: Server,
      sessionId: string,
      id: string,
      creator: string,
    ) =>
      server.transact({
        type: "transact",
        requestId: `write-${++requests}`,
        space: SPACE,
        sessionId,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id,
            value: {
              value: {},
              patternIdentity: { identity: "pattern-a", symbol: "default" },
              creator,
            },
          }],
        },
      });

    it("returns an error for a client session's record naming another principal", async () => {
      const server = newServer();
      try {
        const bob = await openSession(server, BOB);
        const result = await transact(server, bob, "of:forged", ALICE);
        expect(result.error?.message).toMatch(/only its own principal/);
      } finally {
        await server.close();
      }
    });

    it("returns an error for a delegating session's record naming another principal", async () => {
      const server = newServer();
      try {
        const service = await openSession(server, SERVICE);
        const result = await transact(server, service, "of:served", ALICE);
        expect(result.error?.message).toMatch(/only its own principal/);
      } finally {
        await server.close();
      }
    });

    it("commits a client session's record naming its own principal", async () => {
      const server = newServer();
      try {
        const alice = await openSession(server, ALICE);
        const result = await transact(server, alice, "of:own", ALICE);
        expect(result.error).toBeUndefined();
      } finally {
        await server.close();
      }
    });
  });
});
