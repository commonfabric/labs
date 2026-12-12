/**
 * The v2 `Server` admitting a `session.open` that presents a UCAN proof
 * chain, exercised over the session protocol: the capability such a session
 * acts under, what the server advertises, and what it refuses.
 */

import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";
import type { FabricValue } from "@commonfabric/api";

import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import {
  type Delegation,
  Identity,
  issueDelegation,
} from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import {
  createInviteCredentials,
  inviteCodeVerifier,
} from "../space-invites.ts";
import { spaceStorePath } from "../v2/dump.ts";
import { reapStore } from "../v2/reap.ts";
import { Server } from "../v2/server.ts";
import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  type HelloOkMessage,
  MEMORY_PROTOCOL,
  type Operation,
  type ResponseMessage,
  type ServerMessage,
  type SessionDescriptor,
  type SessionEffectMessage,
  type SessionOpenAuthMetadata,
  type SessionOpenResult,
  type SessionSync,
  type SpaceKeyStanding,
} from "../v2.ts";
import { alice, bob, mallory, space } from "./principal.ts";

const HELLO = {
  type: "hello",
  protocol: MEMORY_PROTOCOL,
  flags: getMemoryProtocolFlags(),
} as const;

const TEST_AUDIENCE = "did:key:z6Mk-proofs-test-audience";

function expectExists<T>(
  value: T,
  message?: string,
): asserts value is NonNullable<T> {
  expect(value, message).toBeDefined();
  expect(value, message).not.toBeNull();
}

const shiftMessage = (messages: ServerMessage[]): ServerMessage => {
  const message = messages.shift();
  expectExists(message, "expected a server message");
  return message;
};

// Marker-only catch-up frames ride the next batched frame after a transact
// verdict; this suite is not about them, so it shifts past them.
const nextResponse = <Result>(
  messages: ServerMessage[],
): ResponseMessage<Result> => {
  while (true) {
    const message = shiftMessage(messages);
    if (message.type !== "session/effect") {
      expect(message.type).toBe("response");
      return message as ResponseMessage<Result>;
    }
    const effect = (message as SessionEffectMessage)
      .effect as unknown as SessionSync;
    if (
      effect.upserts.length > 0 || effect.removes.length > 0 ||
      effect.caughtUpLocalSeq === undefined
    ) {
      throw new Error(
        "nextResponse skipped a non-marker-only sync frame; consume it explicitly",
      );
    }
  }
};

/** A server whose session principal is taken, untested-crypto and test-only,
 *  from `invocation.iss`, as the ACL suite's server does. Its clock is
 *  `clock.now`, which a test advances. */
const createServer = (
  store: string,
  acl: {
    mode: "off" | "observe" | "enforce";
    delegations?: boolean;
    delegatingDids?: readonly string[];
    isDelegatingPeer?: (principal: string) => boolean | "reads";
  },
  clock: { now: number } = { now: 1_000_000 },
) =>
  new Server({
    store: new URL(store),
    subscriptionRefreshDelayMs: 0,
    authorizeSessionOpen: (message) => {
      const iss = message.invocation?.iss;
      return typeof iss === "string" ? iss : undefined;
    },
    sessionOpenAuth: { audience: TEST_AUDIENCE, nowSeconds: () => clock.now },
    acl,
  });

type Harness = {
  messages: ServerMessage[];
  connection: ReturnType<Server["connect"]>;
  sessionOpen: SessionOpenAuthMetadata;
  hello: HelloOkMessage;
};

const connect = async (server: Server): Promise<Harness> => {
  const messages: ServerMessage[] = [];
  const connection = server.connect((message) => messages.push(message));
  await connection.receive(encodeMemoryBoundary(HELLO));
  const hello = shiftMessage(messages) as HelloOkMessage;
  expect(hello.type).toBe("hello.ok");
  expectExists(hello.sessionOpen);
  return { messages, connection, sessionOpen: hello.sessionOpen, hello };
};

let requestCounter = 0;
const nextRequestId = (label: string): string => `${label}-${++requestCounter}`;

/**
 * Opens `space` as `principal`, presenting `chain` when one is given. A
 * challenge admits one open, so the harness takes the next challenge from a
 * successful response; a refused open leaves the connection with none.
 */
const openSession = async (
  harness: Harness,
  principal: string,
  chain: Delegation[] = [],
  session: SessionDescriptor = {},
  target: string = space.did(),
): Promise<ResponseMessage<SessionOpenResult>> => {
  const { connection, messages, sessionOpen } = harness;
  await connection.receive(encodeMemoryBoundary({
    type: "session.open",
    requestId: nextRequestId("open"),
    space: target,
    session,
    invocation: {
      iss: principal,
      aud: sessionOpen.audience,
      challenge: sessionOpen.challenge.value,
      ...(chain.length === 0 ? {} : { prf: chain.map((d) => d.cid) }),
    },
    ...(chain.length === 0 ? {} : {
      authorization: {
        proofs: chain.map((d) => new FabricBytes(d.bytes)),
      },
    }),
  }));
  const response = nextResponse<SessionOpenResult>(messages);
  if (response.ok !== undefined) harness.sessionOpen = response.ok.sessionOpen;
  return response;
};

/** Commits a `set` of `id` to `value`, with `fields` beside it in the commit. */
const transactSet = async (
  { connection, messages }: Harness,
  sessionId: string,
  id: string,
  value: unknown,
  localSeq: number,
  fields: { spaceKind?: string; rootDelegation?: FabricValue } = {},
  target: string = space.did(),
): Promise<ResponseMessage<{ seq: number }>> => {
  await connection.receive(encodeMemoryBoundary({
    type: "transact",
    requestId: nextRequestId("tx"),
    space: target,
    sessionId,
    commit: {
      ...fields,
      localSeq,
      reads: { confirmed: [], pending: [] },
      operations: [{ op: "set", id, value: { value } } as unknown as Operation],
    },
  }));
  return nextResponse<{ seq: number }>(messages);
};

/** Makes the space its own owner, as a profile space is, and nobody else
 *  anything: the one write the space identity may make without a grant. */
const initializeSelfOwnedSpace = async (server: Server): Promise<void> => {
  const authority = await connect(server);
  const opened = await openSession(authority, space.did());
  expectExists(opened.ok, "the space identity should open its own space");
  const initialized = await transactSet(
    authority,
    opened.ok.sessionId,
    `of:${space.did()}`,
    { [space.did()]: "OWNER" },
    1,
  );
  expectExists(initialized.ok, "the space identity should initialize the ACL");
};

/**
 * Opens the space as its own key and commits its genesis, which makes the
 * space its own sole OWNER, declares `kind`, and carries `rootDelegation`,
 * the field as sent, when one is given. Returns the genesis commit's response.
 */
const commitKindedGenesis = async (
  server: Server,
  kind: string,
  rootDelegation?: FabricValue,
): Promise<ResponseMessage<{ seq: number }>> => {
  const authority = await connect(server);
  const opened = await openSession(authority, space.did(), [], {
    spaceKind: kind,
  });
  expectExists(opened.ok, opened.error?.message);
  return await transactSet(
    authority,
    opened.ok.sessionId,
    `of:${space.did()}`,
    { [space.did()]: "OWNER" },
    1,
    {
      spaceKind: kind,
      ...(rootDelegation === undefined ? {} : { rootDelegation }),
    },
  );
};

/** Makes the space its own sole OWNER, declaring `kind` at genesis. */
const initializeKindedSelfOwnedSpace = async (
  server: Server,
  kind: string,
  rootDelegation?: Delegation,
): Promise<void> => {
  const genesis = await commitKindedGenesis(
    server,
    kind,
    rootDelegation === undefined
      ? undefined
      : new FabricBytes(rootDelegation.bytes),
  );
  expectExists(genesis.ok, genesis.error?.message);
};

const spaceToAlice = () =>
  issueDelegation(space, {
    aud: alice.did(),
    sub: space.did(),
    cmd: "/memory",
    pol: [],
  });

const aliceToBob = () =>
  issueDelegation(alice, {
    aud: bob.did(),
    sub: space.did(),
    cmd: "/memory",
    pol: [],
  });

describe("v2-server-session-open-proofs", () => {
  it("advertises `sessionOpenProofs` exactly when its policy admits delegations", async () => {
    const admitting = createServer("memory://proofs-advertise-on", {
      mode: "enforce",
      delegations: true,
    });
    const refusing = createServer("memory://proofs-advertise-off", {
      mode: "enforce",
      delegations: false,
    });
    try {
      expect((await connect(admitting)).hello.flags.sessionOpenProofs).toBe(
        true,
      );
      expect((await connect(refusing)).hello.flags.sessionOpenProofs).toBe(
        false,
      );
    } finally {
      await admitting.close();
      await refusing.close();
    }
  });

  it("refuses a chain passing through a delegating peer that only reads, and admits it from a server where that principal is no peer", async () => {
    const reading = createServer("memory://proofs-through-reading-peer", {
      mode: "enforce",
      delegations: true,
      isDelegatingPeer: (principal) => principal === alice.did() && "reads",
    });
    const plain = createServer("memory://proofs-through-plain", {
      mode: "enforce",
      delegations: true,
    });
    try {
      const chain = [await spaceToAlice(), await aliceToBob()];
      await initializeSelfOwnedSpace(reading);
      await initializeSelfOwnedSpace(plain);

      const refused = await openSession(
        await connect(reading),
        bob.did(),
        chain,
      );
      const admitted = await openSession(
        await connect(plain),
        bob.did(),
        chain,
      );

      expect(refused.error?.name).toBe("AuthorizationError");
      expect(refused.error?.message).toContain(alice.did());
      expect(admitted.error).toBeUndefined();
    } finally {
      await reading.close();
      await plain.close();
    }
  });

  it("refuses the writes of a session opened through a chain once its principal becomes a delegating peer that only reads", async () => {
    let reads = false;
    const server = createServer("memory://proofs-peer-made-reading", {
      mode: "enforce",
      delegations: true,
      isDelegatingPeer: (principal) =>
        reads && principal === bob.did() && "reads",
    });
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const opened = await openSession(harness, bob.did(), [
        await spaceToAlice(),
        await aliceToBob(),
      ]);
      expectExists(opened.ok, opened.error?.message ?? "");
      const before = await transactSet(
        harness,
        opened.ok.sessionId,
        "of:doc:before",
        { n: 1 },
        1,
      );

      reads = true;
      const after = await transactSet(
        harness,
        opened.ok.sessionId,
        "of:doc:after",
        { n: 2 },
        2,
      );

      expect(before.error).toBeUndefined();
      expect(after.ok).toBeUndefined();
      expect(after.error?.message).toContain("only reads");
    } finally {
      await server.close();
    }
  });

  it("admits a principal the access list does not name through a chain from the owner, with the owner's capability", async () => {
    const server = createServer("memory://proofs-chain-of-one", {
      mode: "enforce",
      delegations: true,
    });
    try {
      await initializeSelfOwnedSpace(server);

      const bare = await openSession(await connect(server), alice.did());
      expect(bare.error?.name, "alice holds no grant of her own").toBe(
        "AuthorizationError",
      );

      const harness = await connect(server);
      const opened = await openSession(harness, alice.did(), [
        await spaceToAlice(),
      ]);
      expectExists(
        opened.ok,
        `the chain admits alice: ${opened.error?.message ?? ""}`,
      );
      const written = await transactSet(
        harness,
        opened.ok.sessionId,
        "of:doc:1",
        { hello: "world" },
        1,
      );
      expectExists(written.ok, "the chain carries the owner's WRITE");

      // OWNER through the chain: alice replaces the access list.
      const replaced = await transactSet(
        harness,
        opened.ok.sessionId,
        `of:${space.did()}`,
        { [space.did()]: "OWNER", [bob.did()]: "READ" },
        2,
      );
      expectExists(replaced.ok, "the chain carries the owner's OWNER");
    } finally {
      await server.close();
    }
  });

  it("admits the end of a chain of two with the root's capability", async () => {
    const server = createServer("memory://proofs-chain-of-two", {
      mode: "enforce",
      delegations: true,
    });
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const opened = await openSession(harness, bob.did(), [
        await spaceToAlice(),
        await aliceToBob(),
      ]);
      expectExists(opened.ok, "the chain admits bob");
      const written = await transactSet(
        harness,
        opened.ok.sessionId,
        "of:doc:2",
        { hello: "bob" },
        1,
      );
      expectExists(written.ok);
    } finally {
      await server.close();
    }
  });

  it("returns `AuthorizationError` for a chain whose last audience is not the opener", async () => {
    const server = createServer("memory://proofs-wrong-audience", {
      mode: "enforce",
      delegations: true,
    });
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const opened = await openSession(harness, mallory.did(), [
        await spaceToAlice(),
      ]);
      expect(opened.error?.name).toBe("AuthorizationError");
      expect(opened.error?.message).toContain("last audience");
    } finally {
      await server.close();
    }
  });

  it("returns `AuthorizationError` for a chain rooted at a principal the access list does not grant", async () => {
    const server = createServer("memory://proofs-ungranted-root", {
      mode: "enforce",
      delegations: true,
    });
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const opened = await openSession(harness, bob.did(), [
        await aliceToBob(),
      ]);
      expect(opened.error?.name).toBe("AuthorizationError");
      expect(opened.error?.message).toContain("lacks READ");
    } finally {
      await server.close();
    }
  });

  it("returns `AuthorizationError` for any chain when its policy admits no delegations", async () => {
    const server = createServer("memory://proofs-policy-off", {
      mode: "enforce",
      delegations: false,
    });
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const opened = await openSession(harness, alice.did(), [
        await spaceToAlice(),
      ]);
      expect(opened.error?.name).toBe("AuthorizationError");
      expect(opened.error?.message).toContain("admits no delegations");
    } finally {
      await server.close();
    }
  });

  it("returns `AuthorizationError` for a chain presented with an `actingAs` binding", async () => {
    const server = createServer("memory://proofs-with-acting-as", {
      mode: "enforce",
      delegations: true,
      delegatingDids: [alice.did()],
    });
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const opened = await openSession(
        harness,
        alice.did(),
        [await spaceToAlice()],
        { actingAs: "space-owner" },
      );
      expect(opened.error?.name).toBe("AuthorizationError");
      expect(opened.error?.message).toContain("cannot both be presented");
    } finally {
      await server.close();
    }
  });

  it("refuses and ends an open session once its chain's expiry has passed", async () => {
    const clock = { now: 1_000_000 };
    const server = createServer(
      "memory://proofs-expiry-after-open",
      { mode: "enforce", delegations: true },
      clock,
    );
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const expiring = await issueDelegation(space, {
        aud: alice.did(),
        sub: space.did(),
        cmd: "/memory",
        pol: [],
        exp: clock.now + 100,
      });
      const opened = await openSession(harness, alice.did(), [expiring]);
      expectExists(opened.ok, "the chain holds at open");
      const before = await transactSet(
        harness,
        opened.ok.sessionId,
        "of:doc:3",
        { at: "before" },
        1,
      );
      expectExists(before.ok, "the chain holds before its expiry");

      // One second past the expiry, on the same connection.
      // The session is ended before the refusal, so the client learns
      // rather than retries: `session/revoked` precedes the response.
      clock.now += 101;
      await harness.connection.receive(encodeMemoryBoundary({
        type: "transact",
        requestId: nextRequestId("tx"),
        space: space.did(),
        sessionId: opened.ok.sessionId,
        commit: {
          localSeq: 2,
          reads: { confirmed: [], pending: [] },
          operations: [
            {
              op: "set",
              id: "of:doc:3",
              value: { at: "after" },
            } as unknown as Operation,
          ],
        },
      }));
      const revoked = shiftMessage(harness.messages);
      expect(revoked.type).toBe("session/revoked");
      const after = nextResponse<{ seq: number }>(harness.messages);
      expect(after.error?.name).toBe("AuthorizationError");
      expect(after.error?.message).toContain("proof chain has expired");
      expect(after.error?.retriable).toBeUndefined();
    } finally {
      await server.close();
    }
  });

  it("sends an idle presence member nothing once its chain's expiry has passed", async () => {
    // The member makes no request after its expiry, so nothing ends its
    // session or its membership; delivery alone has to withhold the push.

    const clock = { now: 1_000_000 };
    const server = createServer(
      "memory://proofs-expiry-presence",
      { mode: "enforce", delegations: true },
      clock,
    );
    const room = "room-0123456789abcdefghijklmnop";
    const presence = async (
      { connection, messages }: Harness,
      sessionId: string,
      request: Record<string, unknown>,
    ) => {
      await connection.receive(encodeMemoryBoundary({
        requestId: nextRequestId("presence"),
        space: space.did(),
        sessionId,
        room,
        ...request,
      }));
      return nextResponse(messages);
    };
    try {
      await initializeSelfOwnedSpace(server);
      const owner = await connect(server);
      const ownerOpened = await openSession(owner, space.did());
      expectExists(ownerOpened.ok, "the space identity opens its own space");
      const member = await connect(server);
      const expiring = await issueDelegation(space, {
        aud: alice.did(),
        sub: space.did(),
        cmd: "/memory",
        pol: [],
        exp: clock.now + 100,
      });
      const memberOpened = await openSession(member, alice.did(), [expiring]);
      expectExists(memberOpened.ok, "the chain holds at open");
      const memberId = memberOpened.ok.sessionId;
      const ownerId = ownerOpened.ok.sessionId;

      expectExists(
        (await presence(member, memberId, { type: "presence.join" })).ok,
      );
      expectExists(
        (await presence(owner, ownerId, { type: "presence.join" })).ok,
      );
      const publish = (revision: number) =>
        presence(owner, ownerId, {
          type: "presence.publish",
          revision,
          name: "Owner",
          facets: { caret: { focused: true } },
        });

      expectExists((await publish(1)).ok);
      expect(member.messages.map((message) => message.type)).toEqual([
        "presence/upsert",
      ]);
      member.messages.length = 0;

      clock.now += 101;
      expectExists((await publish(2)).ok);
      expect(member.messages).toEqual([]);
    } finally {
      await server.close();
    }
  });

  it("takes the deadline of the chain a same-connection reopen presents, in both directions", async () => {
    const clock = { now: 1_000_000 };
    const server = createServer(
      "memory://proofs-reopen-deadline",
      { mode: "enforce", delegations: true },
      clock,
    );
    try {
      await initializeSelfOwnedSpace(server);
      const lasting = await spaceToAlice();
      const expiring = await issueDelegation(space, {
        aud: alice.did(),
        sub: space.did(),
        cmd: "/memory",
        pol: [],
        exp: clock.now + 100,
      });

      // Opened without a deadline, reopened with one: the reopen's deadline
      // holds, and the session ends once it passes.
      const first = await connect(server);
      const opened = await openSession(first, alice.did(), [lasting]);
      expectExists(opened.ok);
      const reopened = await openSession(first, alice.did(), [expiring], {
        sessionId: opened.ok.sessionId,
        sessionToken: opened.ok.sessionToken,
      });
      expectExists(reopened.ok, "the reopen is admitted");
      clock.now += 101;
      await first.connection.receive(encodeMemoryBoundary({
        type: "transact",
        requestId: nextRequestId("tx"),
        space: space.did(),
        sessionId: reopened.ok.sessionId,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [
            {
              op: "set",
              id: "of:doc:4",
              value: { at: "late" },
            } as unknown as Operation,
          ],
        },
      }));
      expect(shiftMessage(first.messages).type).toBe("session/revoked");
      const refused = nextResponse<{ seq: number }>(first.messages);
      expect(refused.error?.message).toContain("proof chain has expired");

      // Opened with a deadline, reopened without one: the deadline is
      // cleared, and the session outlives it.
      clock.now = 1_000_000;
      const second = await connect(server);
      const dated = await openSession(second, alice.did(), [expiring]);
      expectExists(dated.ok);
      const renewed = await openSession(second, alice.did(), [lasting], {
        sessionId: dated.ok.sessionId,
        sessionToken: dated.ok.sessionToken,
      });
      expectExists(renewed.ok, "the reopen is admitted");
      clock.now += 1_000;
      const written = await transactSet(
        second,
        renewed.ok.sessionId,
        "of:doc:5",
        { at: "late" },
        1,
      );
      expectExists(written.ok, "the lasting chain's reopen holds");
    } finally {
      await server.close();
    }
  });

  it("drops the chain on a resume that presents none, leaving the session to the opener's own grant", async () => {
    const server = createServer("memory://proofs-resume-without", {
      mode: "enforce",
      delegations: true,
    });
    try {
      await initializeSelfOwnedSpace(server);
      const harness = await connect(server);
      const opened = await openSession(harness, alice.did(), [
        await spaceToAlice(),
      ]);
      expectExists(opened.ok);
      const resumed = await openSession(harness, alice.did(), [], {
        sessionId: opened.ok.sessionId,
        sessionToken: opened.ok.sessionToken,
      });
      expect(resumed.error?.name, "alice's own grant admits nothing").toBe(
        "AuthorizationError",
      );
    } finally {
      await server.close();
    }
  });
  describe("the key of a space that is not a Home", () => {
    // A self-owned space that declares a kind is not a Home, so its key
    // signed its genesis commit and one root delegation and was discarded.

    const opensWith = async (
      server: Server,
      principal: string,
      chain: Delegation[],
    ): Promise<ResponseMessage<SessionOpenResult>> =>
      await openSession(await connect(server), principal, chain);

    it("admits the root delegation the genesis declares and refuses a second delegation the space's key issued", async () => {
      const server = createServer("memory://space-key-declared-root", {
        mode: "enforce",
        delegations: true,
      });
      try {
        const root = await spaceToAlice();
        await initializeKindedSelfOwnedSpace(server, "profile", root);

        const forged = await spaceToAlice();
        expect(forged.cid).not.toBe(root.cid);
        expect((await opensWith(server, alice.did(), [forged])).error)
          .toEqual({
            name: "AuthorizationError",
            message: "memory session.open proofs refused: proof 0 is issued " +
              "by the space's key and is not the space's root delegation",
          });
        const opened = await opensWith(server, alice.did(), [root]);
        expectExists(opened.ok, opened.error?.message);
        // The declared root still admits after the forgery was refused.
        expectExists((await opensWith(server, alice.did(), [root])).ok);
      } finally {
        await server.close();
      }
    });

    it("records the first delegation the space's key issued that an open presents where the genesis declares none, and refuses any other after it", async () => {
      const server = createServer("memory://space-key-first-root", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeKindedSelfOwnedSpace(server, "profile");
        const root = await spaceToAlice();
        expectExists((await opensWith(server, alice.did(), [root])).ok);

        const forgedToMallory = await issueDelegation(space, {
          aud: mallory.did(),
          sub: space.did(),
          cmd: "/memory",
          pol: [],
        });
        expect(
          (await opensWith(server, mallory.did(), [forgedToMallory])).error
            ?.name,
        ).toBe("AuthorizationError");
        // A forged root refuses the whole chain built on it, whoever issued
        // the links after it.
        expect(
          (await opensWith(server, bob.did(), [
            await spaceToAlice(),
            await aliceToBob(),
          ])).error?.message,
        ).toContain("proof 0 is issued by the space's key");
        expectExists(
          (await opensWith(server, bob.did(), [root, await aliceToBob()])).ok,
          "a chain through the recorded root admits its end",
        );
      } finally {
        await server.close();
      }
    });

    it("refuses, and records nothing for, a first delegation from the space's key that expires", async () => {
      const server = createServer("memory://space-key-expiring-first-root", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeKindedSelfOwnedSpace(server, "profile");
        const expiring = await issueDelegation(space, {
          aud: alice.did(),
          sub: space.did(),
          cmd: "/memory",
          pol: [],
          exp: Math.floor(Date.now() / 1000) + 3_600,
        });
        expect(
          (await opensWith(server, alice.did(), [expiring])).error?.message,
        ).toContain("proof 0 is issued by the space's key");
        const root = await spaceToAlice();
        expectExists(
          (await opensWith(server, alice.did(), [root])).ok,
          "a root that never expires is still the first recorded",
        );
      } finally {
        await server.close();
      }
    });

    it("refuses every delegation the space's key issued in a space that does not own itself, the first one included", async () => {
      const server = createServer("memory://space-key-not-self-owned", {
        mode: "enforce",
        delegations: true,
      });
      try {
        // A space whose access list names another owner and grants everyone
        // READ, as a service-initialized space's does.
        const authority = await connect(server);
        const genesisSession = await openSession(authority, space.did());
        expectExists(genesisSession.ok, genesisSession.error?.message);
        expectExists(
          (await transactSet(
            authority,
            genesisSession.ok.sessionId,
            `of:${space.did()}`,
            { [bob.did()]: "OWNER", "*": "READ" },
            1,
          )).ok,
        );

        expect(
          (await opensWith(server, alice.did(), [await spaceToAlice()])).error
            ?.message,
        ).toContain("proof 0 is issued by the space's key");
        // Alice's own grant, the wildcard READ, still admits her.
        expectExists((await opensWith(server, alice.did(), [])).ok);
      } finally {
        await server.close();
      }
    });

    it("treats a self-owned space that declares no kind but names a root delegation as no Home", async () => {
      const server = createServer("memory://space-key-kindless-root", {
        mode: "enforce",
        delegations: true,
      });
      try {
        const root = await spaceToAlice();
        const authority = await connect(server);
        const opened = await openSession(authority, space.did());
        expectExists(opened.ok, opened.error?.message);
        expectExists(
          (await transactSet(
            authority,
            opened.ok.sessionId,
            `of:${space.did()}`,
            { [space.did()]: "OWNER" },
            1,
            { rootDelegation: new FabricBytes(root.bytes) },
          )).ok,
        );
        expect((await opensWith(server, space.did(), [])).error?.name).toBe(
          "AuthorizationError",
        );
        expect(
          (await opensWith(server, alice.did(), [await spaceToAlice()])).error
            ?.message,
        ).toContain("proof 0 is issued by the space's key");
        expectExists((await opensWith(server, alice.did(), [root])).ok);
      } finally {
        await server.close();
      }
    });

    it("records nothing for an open refused for another reason after its chain verified", async () => {
      const server = createServer("memory://space-key-refused-records", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeKindedSelfOwnedSpace(server, "profile");
        const forged = await spaceToAlice();
        expect(
          (await openSession(await connect(server), alice.did(), [forged], {
            spaceKind: "notes",
          })).error?.name,
          "the kind differs from the one the genesis declared",
        ).toBe("ProtocolError");
        const root = await spaceToAlice();
        expectExists(
          (await opensWith(server, alice.did(), [root])).ok,
          "the refused open recorded no root",
        );
        expect((await opensWith(server, alice.did(), [forged])).error?.name)
          .toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    for (const mode of ["enforce", "observe"] as const) {
      it(`lets the session the space's key opened before genesis commit nothing after it, in \`${mode}\` mode`, async () => {
        const server = createServer(
          `memory://space-key-genesis-session-${mode}`,
          {
            mode,
            delegations: true,
          },
        );
        try {
          const authority = await connect(server);
          const opened = await openSession(authority, space.did(), [], {
            spaceKind: "profile",
          });
          expectExists(opened.ok, opened.error?.message);
          expectExists(
            (await transactSet(
              authority,
              opened.ok.sessionId,
              `of:${space.did()}`,
              { [space.did()]: "OWNER" },
              1,
              { spaceKind: "profile" },
            )).ok,
          );
          if (mode === "enforce") {
            // The access-list sweep after genesis ends the session.
            expect(authority.messages.map(({ type }) => type)).toContain(
              "session/revoked",
            );
          } else {
            // Under `observe` the session stays registered, and holds nothing.
            await authority.connection.receive(encodeMemoryBoundary({
              type: "graph.query",
              requestId: nextRequestId("query"),
              space: space.did(),
              sessionId: opened.ok.sessionId,
              query: {
                roots: [{
                  id: `of:${space.did()}`,
                  selector: { path: [], schema: false },
                }],
              },
            }));
            expect(nextResponse(authority.messages).error?.message).toBe(
              `The key of space ${space.did()} signs nothing after the ` +
                "space's genesis",
            );
          }
          authority.messages.splice(0);
          const takeover = await transactSet(
            authority,
            opened.ok.sessionId,
            `of:${space.did()}`,
            { [space.did()]: "OWNER", [mallory.did()]: "OWNER" },
            2,
          );
          expect(takeover.ok).toBeUndefined();
          expect(
            (await server.readDocument(space.did(), `of:${space.did()}`))
              ?.value,
          ).toEqual({ [space.did()]: "OWNER" });
        } finally {
          await server.close();
        }
      });
    }

    it("reports a space's key retired exactly where it is not a person's", async () => {
      const server = createServer("memory://space-key-retired", {
        mode: "enforce",
        delegations: true,
      });
      try {
        expect(await server.spaceKeyRetired(space.did()), "no store").toBe(
          false,
        );
        await initializeKindedSelfOwnedSpace(server, "profile");
        expect(await server.spaceKeyRetired(space.did()), "a profile").toBe(
          true,
        );
        const authority = await connect(server);
        const home = alice.did();
        const opened = await openSession(authority, home, [], {}, home);
        expectExists(opened.ok, opened.error?.message);
        expectExists(
          (await transactSet(
            authority,
            opened.ok.sessionId,
            `of:${home}`,
            { [home]: "OWNER" },
            1,
            {},
            home,
          )).ok,
        );
        expect(await server.spaceKeyRetired(home), "a Home").toBe(false);
      } finally {
        await server.close();
      }
      const off = createServer("memory://space-key-retired-off", {
        mode: "off",
      });
      try {
        await initializeKindedSelfOwnedSpace(off, "profile");
        expect(await off.spaceKeyRetired(space.did()), "under `off`").toBe(
          false,
        );
      } finally {
        await off.close();
      }
    });

    it("refuses the retired key as the signer of an open of another space, and as the issuer of a chain over one", async () => {
      const server = createServer("memory://space-key-other-space", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeKindedSelfOwnedSpace(server, "profile");
        // Another space, whose key is mallory's, that grants everyone WRITE.
        const other = mallory.did();
        const authority = await connect(server);
        const genesis = await openSession(authority, other, [], {}, other);
        expectExists(genesis.ok, genesis.error?.message);
        expectExists(
          (await transactSet(
            authority,
            genesis.ok.sessionId,
            `of:${other}`,
            { [bob.did()]: "OWNER", "*": "WRITE" },
            1,
            {},
            other,
          )).ok,
        );

        expect(
          (await openSession(await connect(server), space.did(), [], {}, other))
            .error,
        ).toEqual({
          name: "AuthorizationError",
          message: `The key of space ${space.did()} signs nothing after the ` +
            "space's genesis",
        });
        const overOther = await issueDelegation(space, {
          aud: alice.did(),
          sub: other,
          cmd: "/memory",
          pol: [],
        });
        expect(
          (await openSession(
            await connect(server),
            alice.did(),
            [overOther],
            {},
            other,
          )).error?.message,
        ).toContain(`The key of space ${space.did()} signs nothing`);
        // Alice's own grant, the wildcard WRITE, still admits her.
        expectExists(
          (await openSession(await connect(server), alice.did(), [], {}, other))
            .ok,
        );
      } finally {
        await server.close();
      }
    });

    it("refuses the retired key an invitation, which a Home's key may create", async () => {
      const server = createServer("memory://space-key-invite", {
        mode: "enforce",
        delegations: true,
      });
      try {
        const create = async (owner: string) => {
          const host = "https://invites.example";
          const { inviteId, code } = createInviteCredentials();
          return await server.invite({
            operation: "create",
            body: {
              inviteId,
              codeVerifier: inviteCodeVerifier({
                host,
                space: owner,
                inviteId,
                code,
              }),
              access: "OWNER",
              ttlSeconds: 60,
            },
            host,
            space: owner,
            principal: owner,
            now: Date.now(),
          });
        };
        await initializeKindedSelfOwnedSpace(server, "profile");
        await expect(create(space.did())).rejects.toThrow("not-owner");

        // A Home, whose key is its user's.
        const authority = await connect(server);
        const home = alice.did();
        const opened = await openSession(authority, home, [], {}, home);
        expectExists(opened.ok, opened.error?.message);
        expectExists(
          (await transactSet(
            authority,
            opened.ok.sessionId,
            `of:${home}`,
            { [home]: "OWNER" },
            1,
            {},
            home,
          )).ok,
        );
        expect(await create(home)).toMatchObject({ access: "OWNER" });
      } finally {
        await server.close();
      }
    });

    it("keeps a Home's key its user's after the user hands ownership to someone else", async () => {
      const server = createServer("memory://space-key-demoted-home", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeSelfOwnedSpace(server);
        const harness = await connect(server);
        const opened = await openSession(harness, space.did());
        expectExists(opened.ok, opened.error?.message);
        expectExists(
          (await transactSet(
            harness,
            opened.ok.sessionId,
            `of:${space.did()}`,
            { [bob.did()]: "OWNER", [space.did()]: "WRITE" },
            1,
          )).ok,
        );
        expectExists((await opensWith(server, space.did(), [])).ok);
      } finally {
        await server.close();
      }
    });

    it("refuses a link the space's key issued anywhere but first in a chain", async () => {
      const server = createServer("memory://space-key-mid-chain", {
        mode: "enforce",
        delegations: true,
      });
      try {
        const root = await spaceToAlice();
        await initializeKindedSelfOwnedSpace(server, "profile", root);
        const aliceToSpace = await issueDelegation(alice, {
          aud: space.did(),
          sub: space.did(),
          cmd: "/memory",
          pol: [],
        });
        const spaceToBob = await issueDelegation(space, {
          aud: bob.did(),
          sub: space.did(),
          cmd: "/memory",
          pol: [],
        });
        expect(
          (await opensWith(server, bob.did(), [root, aliceToSpace, spaceToBob]))
            .error?.message,
        ).toContain("is issued by the space's key");
      } finally {
        await server.close();
      }
    });

    it("records no root delegation for an open the session registry refuses", async () => {
      const server = createServer("memory://space-key-registry-refusal", {
        mode: "enforce",
        delegations: true,
      });
      try {
        // A profile whose genesis names no root, readable by everyone.
        const authority = await connect(server);
        const genesis = await openSession(authority, space.did(), [], {
          spaceKind: "profile",
        });
        expectExists(genesis.ok, genesis.error?.message);
        expectExists(
          (await transactSet(
            authority,
            genesis.ok.sessionId,
            `of:${space.did()}`,
            { [space.did()]: "OWNER", "*": "READ" },
            1,
            { spaceKind: "profile" },
          )).ok,
        );
        const bobs = await openSession(await connect(server), bob.did());
        expectExists(bobs.ok, bobs.error?.message);

        // Mallory presents a chain the space's key signed, on bob's session.
        const forged = await issueDelegation(space, {
          aud: mallory.did(),
          sub: space.did(),
          cmd: "/memory",
          pol: [],
        });
        expect(
          (await openSession(await connect(server), mallory.did(), [forged], {
            sessionId: bobs.ok.sessionId,
            sessionToken: bobs.ok.sessionToken,
          })).error?.name,
        ).toBe("AuthorizationError");
        expectExists(
          (await opensWith(server, alice.did(), [await spaceToAlice()])).ok,
          "the refused open recorded no root",
        );
      } finally {
        await server.close();
      }
    });

    it("refuses a chain holding a delegation the space's key issued before the space has any history", async () => {
      const server = createServer("memory://space-key-before-genesis", {
        mode: "enforce",
        delegations: true,
      });
      try {
        expect(
          (await opensWith(server, alice.did(), [await spaceToAlice()])).error
            ?.message,
        ).toContain("proof 0 is issued by the space's key");
        // The space's genesis, and its declared root, are still to come.
        const root = await spaceToAlice();
        await initializeKindedSelfOwnedSpace(server, "profile", root);
        expectExists((await opensWith(server, alice.did(), [root])).ok);
      } finally {
        await server.close();
      }
    });

    it("tells a delegating principal what it knows of the space's key, admitted or refused, and tells no one else", async () => {
      const server = createServer("memory://space-key-told", {
        mode: "enforce",
        delegations: true,
        delegatingDids: [bob.did()],
      });
      try {
        // A profile no one but its root delegation's holder may read.
        const root = await spaceToAlice();
        await initializeKindedSelfOwnedSpace(server, "profile", root);
        expect((await opensWith(server, bob.did(), [])).error).toMatchObject({
          name: "AuthorizationError",
          spaceKey: "retired",
        });
        const stranger = await opensWith(server, mallory.did(), []);
        expect(stranger.error?.name).toBe("AuthorizationError");
        expect(stranger.error?.spaceKey).toBeUndefined();
        const holder = await opensWith(server, alice.did(), [root]);
        expectExists(holder.ok, holder.error?.message);
        expect(holder.ok.spaceKey).toBeUndefined();
      } finally {
        await server.close();
      }
      const homes = createServer("memory://space-key-told-home", {
        mode: "enforce",
        delegations: true,
        delegatingDids: [bob.did()],
      });
      try {
        // A Home open to everyone, whose key is its user's for good.
        const authority = await connect(homes);
        const opened = await openSession(authority, space.did());
        expectExists(opened.ok, opened.error?.message);
        expectExists(
          (await transactSet(
            authority,
            opened.ok.sessionId,
            `of:${space.did()}`,
            { [space.did()]: "OWNER", "*": "READ" },
            1,
          )).ok,
        );
        expect((await opensWith(homes, bob.did(), [])).ok?.spaceKey).toBe(
          "person",
        );
      } finally {
        await homes.close();
      }
    });

    it("tells a delegating principal that the key of a space with no history is active, where a space with no store is refused, and tells no one else", async () => {
      const server = new Server({
        store: new URL("memory://space-key-told-unborn"),
        authorizeSessionOpen: (message) => {
          const iss = message.invocation?.iss;
          return typeof iss === "string" ? iss : undefined;
        },
        sessionOpenAuth: { audience: TEST_AUDIENCE },
        acl: { mode: "enforce", delegatingDids: [bob.did()] },
        requireExplicitAcl: true,
      });
      try {
        const asked = await opensWith(server, bob.did(), []);
        expect(asked.error).toEqual({
          name: "AuthorizationError",
          message: "Routed memory request denied",
          spaceKey: "active",
        });
        expect((await opensWith(server, mallory.did(), [])).error).toEqual({
          name: "AuthorizationError",
          message: "Routed memory request denied",
        });
      } finally {
        await server.close();
      }
    });

    it("keeps the key of a person who deleted their Home, before and after its store is reaped, and tells of it in the deletion's refusal", async () => {
      const directory = await Deno.makeTempDir({ prefix: "space-key-reaped-" });
      const store = `${toFileUrl(directory)}/`;
      const acl = {
        mode: "enforce",
        delegations: true,
        delegatingDids: [bob.did()],
      } as const;
      const standing = async (server: Server) => ({
        retired: await server.spaceKeyRetired(space.did()),
        told: (await opensWith(server, bob.did(), [])).error?.spaceKey,
        stranger: (await opensWith(server, mallory.did(), [])).error?.spaceKey,
      });
      try {
        const first = createServer(store, acl);
        try {
          await initializeSelfOwnedSpace(first);
          const home = await connect(first);
          const opened = await openSession(home, space.did());
          expectExists(opened.ok, opened.error?.message);
          expectExists(
            (await transactSet(
              home,
              opened.ok.sessionId,
              `of:${space.did()}`,
              { deleted: { by: space.did() } },
              1,
            )).ok,
          );
          expect(await standing(first)).toEqual({
            retired: false,
            told: "person",
            stranger: undefined,
          });
        } finally {
          await first.close();
        }
        const path = spaceStorePath(new URL(store), space.did());
        expectExists(path);
        const out = `${directory}/reaped.sqlite`;
        await reapStore({ store: path, out });
        for (const log of ["-wal", "-shm"]) {
          await Deno.remove(`${path}${log}`).catch((error) => {
            if (!(error instanceof Deno.errors.NotFound)) throw error;
          });
        }
        await Deno.rename(out, path);

        const second = createServer(store, acl);
        try {
          // The genesis that made the key a person's for good is gone.
          expect(await standing(second)).toEqual({
            retired: false,
            told: "active",
            stranger: undefined,
          });
        } finally {
          await second.close();
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("asks the server holding a named principal's space what its key is, refusing a retired one and remembering a person's", async () => {
      const carol = await Identity.fromPassphrase("space-key-carol");
      const asked: string[] = [];
      const standings = new Map<string, SpaceKeyStanding>([
        [alice.did(), "person"],
        [mallory.did(), "retired"],
      ]);
      const server = new Server({
        store: new URL("memory://space-key-elsewhere"),
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: (message) => {
          const iss = message.invocation?.iss;
          return typeof iss === "string" ? iss : undefined;
        },
        sessionOpenAuth: {
          audience: TEST_AUDIENCE,
          nowSeconds: () => 1_000_000,
        },
        acl: { mode: "enforce", delegations: true },
        ownsSpace: (did) => did === space.did(),
        spaceKeyStandingElsewhere: (did) => {
          asked.push(did);
          if (did === carol.did()) {
            return Promise.reject(new Error("its server is unreachable"));
          }
          return Promise.resolve(standings.get(did) ?? "active");
        },
      });
      try {
        // A space this server holds, naming three principals and open to
        // everyone to read.
        const authority = await connect(server);
        const genesis = await openSession(authority, space.did());
        expectExists(genesis.ok, genesis.error?.message);
        expectExists(
          (await transactSet(
            authority,
            genesis.ok.sessionId,
            `of:${space.did()}`,
            {
              [space.did()]: "OWNER",
              [alice.did()]: "WRITE",
              [mallory.did()]: "WRITE",
              [carol.did()]: "WRITE",
              "*": "READ",
            },
            1,
          )).ok,
        );
        expect((await opensWith(server, mallory.did(), [])).error?.message)
          .toBe(
            `The key of space ${mallory.did()} signs nothing after the ` +
              "space's genesis",
          );
        expect((await opensWith(server, mallory.did(), [])).error?.name).toBe(
          "AuthorizationError",
        );
        expectExists((await opensWith(server, alice.did(), [])).ok);
        expectExists((await opensWith(server, alice.did(), [])).ok);
        // A principal the list does not name holds what everyone holds, so
        // no one is asked about it.
        expectExists((await opensWith(server, bob.did(), [])).ok);
        // A principal that cannot be asked about is not admitted.
        expect((await opensWith(server, carol.did(), [])).ok).toBeUndefined();
        expect(asked.filter((did) => did === alice.did())).toHaveLength(1);
        expect(asked.filter((did) => did === mallory.did())).toHaveLength(2);
        expect(asked).not.toContain(bob.did());
      } finally {
        await server.close();
      }
    });

    it("revokes a session the space's key opened in another space once the space's genesis retires it, and keeps a person's", async () => {
      const server = createServer("memory://space-key-elsewhere", {
        mode: "enforce",
        delegations: true,
      });
      try {
        // Alice's space admits the space's key, and bob's, as readers.
        const owner = await connect(server);
        expectExists(
          (await openSession(owner, alice.did(), [], {}, alice.did())).ok,
        );
        expectExists(
          (await transactSet(
            owner,
            (await openSession(owner, alice.did(), [], {}, alice.did())).ok!
              .sessionId,
            `of:${alice.did()}`,
            {
              [alice.did()]: "OWNER",
              [space.did()]: "READ",
              [bob.did()]: "READ",
            },
            1,
            {},
            alice.did(),
          )).ok,
        );
        const keyThere = await connect(server);
        expectExists(
          (await openSession(keyThere, space.did(), [], {}, alice.did())).ok,
        );
        const bobThere = await connect(server);
        expectExists(
          (await openSession(bobThere, bob.did(), [], {}, alice.did())).ok,
        );

        await initializeKindedSelfOwnedSpace(server, "profile");

        expect(shiftMessage(keyThere.messages).type).toBe("session/revoked");
        expect(bobThere.messages).toEqual([]);
      } finally {
        await server.close();
      }
    });

    it("refuses an open the space's key signs itself once the space has history", async () => {
      const server = createServer("memory://space-key-signs-open", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeKindedSelfOwnedSpace(server, "profile");
        expect((await opensWith(server, space.did(), [])).error).toEqual({
          name: "AuthorizationError",
          message: `The key of space ${space.did()} signs nothing after the ` +
            "space's genesis",
        });
      } finally {
        await server.close();
      }
    });

    it("admits every delegation and open the key of a Home space signs, since that key is its person's", async () => {
      const server = createServer("memory://space-key-home", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeSelfOwnedSpace(server);
        expectExists(
          (await opensWith(server, alice.did(), [
            await spaceToAlice(),
          ])).ok,
        );
        expectExists(
          (await opensWith(server, alice.did(), [
            await spaceToAlice(),
          ])).ok,
        );
        expectExists((await opensWith(server, space.did(), [])).ok);
      } finally {
        await server.close();
      }
    });

    it("leaves the key unchecked under the `off` mode, which controls no access", async () => {
      const server = createServer("memory://space-key-off", { mode: "off" });
      try {
        await initializeKindedSelfOwnedSpace(server, "profile");
        expectExists((await opensWith(server, space.did(), [])).ok);
      } finally {
        await server.close();
      }
    });

    describe("a genesis root delegation", () => {
      /** The error a genesis carrying `rootDelegation` gets. */
      const genesisError = async (rootDelegation: FabricValue) => {
        const server = createServer("memory://space-key-invalid-root", {
          mode: "enforce",
          delegations: true,
        });
        try {
          return (await commitKindedGenesis(server, "profile", rootDelegation))
            .error;
        } finally {
          await server.close();
        }
      };
      const invalid = {
        name: "ProtocolError",
        message: "Invalid root delegation",
      };

      it("returns `ProtocolError` for a value that is not bytes", async () => {
        expect(await genesisError((await spaceToAlice()).cid)).toEqual(invalid);
      });

      it("returns `ProtocolError` for bytes that are not a delegation", async () => {
        expect(await genesisError(new FabricBytes(new Uint8Array([1, 2, 3]))))
          .toEqual(invalid);
      });

      it("returns `ProtocolError` for a delegation whose signature does not verify", async () => {
        const bytes = (await spaceToAlice()).bytes.slice();
        // The envelope opens with its 64-byte signature, after three bytes
        // of header.
        bytes[10] ^= 0xff;
        expect(await genesisError(new FabricBytes(bytes))).toEqual(invalid);
      });

      it("returns `ProtocolError` for a delegation another key issued over itself", async () => {
        const other = await issueDelegation(mallory, {
          aud: alice.did(),
          sub: mallory.did(),
          cmd: "/memory",
          pol: [],
        });
        expect(await genesisError(new FabricBytes(other.bytes))).toEqual(
          invalid,
        );
      });

      it("returns `ProtocolError` for a delegation from the space's key over another space", async () => {
        const elsewhere = await issueDelegation(space, {
          aud: alice.did(),
          sub: mallory.did(),
          cmd: "/memory",
          pol: [],
        });
        expect(await genesisError(new FabricBytes(elsewhere.bytes))).toEqual(
          invalid,
        );
      });

      it("returns `ProtocolError` for a delegation from the space's key that does not cover a session open", async () => {
        const narrow = await issueDelegation(space, {
          aud: alice.did(),
          sub: space.did(),
          cmd: "/blob",
          pol: [],
        });
        expect(await genesisError(new FabricBytes(narrow.bytes))).toEqual(
          invalid,
        );
      });

      it("returns `ProtocolError` for a delegation from the space's key that holds only from a later time", async () => {
        const later = await issueDelegation(space, {
          aud: alice.did(),
          sub: space.did(),
          cmd: "/memory",
          pol: [],
          nbf: Math.floor(Date.now() / 1000) + 3_600,
        });
        expect(await genesisError(new FabricBytes(later.bytes))).toEqual(
          invalid,
        );
      });

      it("returns `ProtocolError` for a delegation from the space's key that expires", async () => {
        const expiring = await issueDelegation(space, {
          aud: alice.did(),
          sub: space.did(),
          cmd: "/memory",
          pol: [],
          exp: Math.floor(Date.now() / 1000) + 3_600,
        });
        expect(await genesisError(new FabricBytes(expiring.bytes))).toEqual(
          invalid,
        );
      });
    });

    it("returns `AuthorizationError` for a root delegation declared after genesis", async () => {
      const server = createServer("memory://space-key-late-root", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeKindedSelfOwnedSpace(server, "profile");
        const harness = await connect(server);
        const root = await spaceToAlice();
        const opened = await openSession(harness, alice.did(), [root]);
        expectExists(opened.ok, opened.error?.message);
        expect(
          (await transactSet(
            harness,
            opened.ok.sessionId,
            "of:doc:late",
            {},
            1,
            { rootDelegation: new FabricBytes(root.bytes) },
          )).error,
        ).toEqual({
          name: "AuthorizationError",
          message: "A root delegation requires space-key ACL genesis",
        });
      } finally {
        await server.close();
      }
    });
  });

  describe("deleting a self-owned space through a chain", () => {
    it("admits the deletion of a space that declares a kind by the principal its chain makes OWNER, `by` naming the committer", async () => {
      const server = createServer("memory://proofs-delete-kinded", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeKindedSelfOwnedSpace(server, "notes");
        const harness = await connect(server);
        const opened = await openSession(harness, alice.did(), [
          await spaceToAlice(),
        ]);
        expectExists(opened.ok, opened.error?.message);
        const deleted = await transactSet(
          harness,
          opened.ok.sessionId,
          `of:${space.did()}`,
          { deleted: { by: alice.did() } },
          1,
        );
        expectExists(deleted.ok, deleted.error?.message);
        expect(
          (await server.readDocument(space.did(), `of:${space.did()}`))
            ?.value,
        ).toEqual({ deleted: { by: alice.did() } });
      } finally {
        await server.close();
      }
    });

    it("admits the deletion through its root delegation of a self-owned space that declares no kind but names one", async () => {
      const server = createServer("memory://proofs-delete-kindless-root", {
        mode: "enforce",
        delegations: true,
      });
      try {
        const root = await spaceToAlice();
        const authority = await connect(server);
        const opened = await openSession(authority, space.did());
        expectExists(opened.ok, opened.error?.message);
        expectExists(
          (await transactSet(
            authority,
            opened.ok.sessionId,
            `of:${space.did()}`,
            { [space.did()]: "OWNER" },
            1,
            { rootDelegation: new FabricBytes(root.bytes) },
          )).ok,
        );
        const harness = await connect(server);
        const holder = await openSession(harness, alice.did(), [root]);
        expectExists(holder.ok, holder.error?.message);
        expectExists(
          (await transactSet(
            harness,
            holder.ok.sessionId,
            `of:${space.did()}`,
            { deleted: { by: alice.did() } },
            1,
          )).ok,
        );
      } finally {
        await server.close();
      }
    });

    it("refuses the deletion through a chain of a self-owned space that declares no kind, a Home, which only its own identity deletes", async () => {
      const server = createServer("memory://proofs-delete-home", {
        mode: "enforce",
        delegations: true,
      });
      try {
        await initializeSelfOwnedSpace(server);
        const harness = await connect(server);
        const opened = await openSession(harness, alice.did(), [
          await spaceToAlice(),
        ]);
        expectExists(opened.ok, opened.error?.message);
        expect(
          (await transactSet(
            harness,
            opened.ok.sessionId,
            `of:${space.did()}`,
            { deleted: { by: alice.did() } },
            1,
          )).error,
        ).toEqual({
          name: "AuthorizationError",
          message: "A Home space is deleted only by its own identity",
        });
        expect(
          (await server.readDocument(space.did(), `of:${space.did()}`))
            ?.value,
        ).toEqual({ [space.did()]: "OWNER" });
      } finally {
        await server.close();
      }
    });
  });
});
