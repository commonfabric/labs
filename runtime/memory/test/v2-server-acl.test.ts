/**
 * The v2 `Server`'s space access control, exercised over the session
 * protocol: what each `acl` mode admits and refuses, how a session is
 * revoked when its grant goes away, the genesis and shape rules an ACL
 * document is held to, the delegated READ binding a delegating principal
 * opens with `actingAs: "space-owner"`, the serving plane's
 * `foreignWriteAuthorityFor()` and its access-list changes, the capability
 * cache's coherence with ACL writes made through another connection to the
 * same store file, and `sameAcl()`.
 */

import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import { Database } from "@db/sqlite";

import * as Engine from "../v2/engine.ts";
import { readGenesisRoot, readSpaceKind } from "../v2/genesis-root.ts";
import { getSlowQueries, Server, SessionRegistry } from "../v2/server.ts";
import { resolveSpaceStoreUrl } from "../v2/storage-path.ts";
import { sameAcl } from "../acl.ts";
import {
  createInviteCredentials,
  inviteCodeVerifier,
  SPACE_INVITES_REVISION_DOC_ID,
  SpaceInviteError,
} from "../space-invites.ts";
import { executeInvite } from "../v2/invites.ts";
import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  type GraphQueryResult,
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
} from "../v2.ts";
import { describe, it } from "@commonfabric/test-support/test";

const HELLO_FLAGS = getMemoryProtocolFlags();
const HELLO = {
  type: "hello",
  protocol: MEMORY_PROTOCOL,
  flags: HELLO_FLAGS,
} as const;

const ALICE = "did:key:z6Mk-acl-alice";
const BOB = "did:key:z6Mk-acl-bob";
const CAROL = "did:key:z6Mk-acl-carol";
const SERVICE = "did:key:z6Mk-acl-service";
const PEER = "did:key:z6Mk-acl-peer";
const TEST_AUDIENCE = "did:key:z6Mk-acl-test-audience";

/**
 * Asserts that `value` is neither `undefined` nor `null`, and narrows it to
 * say so.
 */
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

const assertResponse = <Result>(
  message: ServerMessage,
): ResponseMessage<Result> => {
  expect(message.type).toBe("response");
  return message as ResponseMessage<Result>;
};

// CT-1927: every transact verdict stages a catch-up marker that rides the
// next batched frame — a marker-only empty frame when nothing watched is
// dirty. Tests whose subject is not verdict ordering shift past those
// frames here; the ordering contract itself is pinned by
// v2-verdict-catchup.test.ts.
const nextResponse = <Result>(
  messages: ServerMessage[],
): ResponseMessage<Result> => {
  while (true) {
    const message = shiftMessage(messages);
    if (message.type !== "session/effect") {
      return assertResponse<Result>(message);
    }
    // Only MARKER-ONLY frames may be skipped implicitly: no upserts, no
    // removes, and carrying the caughtUpLocalSeq marker that is such a
    // frame's reason to exist. Anything else is content a test must consume
    // explicitly, or an erroneous self-echo or markerless empty frame would
    // be silently swallowed here.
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

/** Server whose session principal is taken (untested-crypto, test-only) from
 *  `invocation.iss`, mirroring the toolshed hook's result. */
const createAclServer = (
  store: string | URL,
  acl?: {
    mode: "off" | "observe" | "enforce";
    serviceDids?: readonly string[];
    delegatingDids?: readonly string[];
    isDelegatingPeer?: (principal: string) => boolean;
  },
) =>
  new Server({
    store: typeof store === "string" ? new URL(store) : store,
    subscriptionRefreshDelayMs: 0,
    authorizeSessionOpen: (message) => {
      const iss = message.invocation?.iss;
      return typeof iss === "string" ? iss : undefined;
    },
    sessionOpenAuth: {
      audience: TEST_AUDIENCE,
    },
    acl,
  });

type Harness = {
  messages: ServerMessage[];
  connection: ReturnType<Server["connect"]>;
  sessionOpen: SessionOpenAuthMetadata;
};

const connect = async (server: Server): Promise<Harness> => {
  const messages: ServerMessage[] = [];
  const connection = server.connect((message) => messages.push(message));
  await connection.receive(encodeMemoryBoundary(HELLO));
  const hello = shiftMessage(messages) as HelloOkMessage;
  expect(hello.type).toBe("hello.ok");
  expectExists(hello.sessionOpen);
  return { messages, connection, sessionOpen: hello.sessionOpen };
};

let requestCounter = 0;
const nextRequestId = (label: string): string => `${label}-${++requestCounter}`;

const openSession = async (
  { connection, messages, sessionOpen }: Harness,
  space: string,
  principal: string,
  session: SessionDescriptor = {},
): Promise<ResponseMessage<SessionOpenResult>> => {
  await connection.receive(encodeMemoryBoundary({
    type: "session.open",
    requestId: nextRequestId("open"),
    space,
    session,
    invocation: {
      iss: principal,
      aud: sessionOpen.audience,
      challenge: sessionOpen.challenge.value,
    },
  }));
  return nextResponse<SessionOpenResult>(messages);
};

const transactOperation = async (
  { connection, messages }: Pick<Harness, "connection" | "messages">,
  space: string,
  sessionId: string,
  operation: Record<string, unknown>,
  localSeq: number,
): Promise<ResponseMessage<{ seq: number }>> => {
  await connection.receive(encodeMemoryBoundary({
    type: "transact",
    requestId: nextRequestId("tx"),
    space,
    sessionId,
    commit: {
      localSeq,
      reads: { confirmed: [], pending: [] },
      // Deliberately malformed: this suite feeds the server operations it
      // must reject, so the payload is not an `Operation`.
      operations: [operation as unknown as Operation],
    },
  }));
  return nextResponse<{ seq: number }>(messages);
};

const transactSet = async (
  { connection, messages }: Harness,
  space: string,
  sessionId: string,
  id: string,
  value: unknown,
  localSeq: number,
): Promise<ResponseMessage<{ seq: number }>> => {
  return await transactOperation(
    { connection, messages },
    space,
    sessionId,
    { op: "set", id, value: { value } },
    localSeq,
  );
};

const graphQuery = async (
  { connection, messages }: Harness,
  space: string,
  sessionId: string,
  id: string,
): Promise<ResponseMessage<GraphQueryResult>> => {
  await connection.receive(encodeMemoryBoundary({
    type: "graph.query",
    requestId: nextRequestId("query"),
    space,
    sessionId,
    query: { roots: [{ id, selector: { path: [], schema: false } }] },
  }));
  return nextResponse<GraphQueryResult>(messages);
};

/** Write a fresh space's genesis ACL as the space identity, the one write
 *  that identity may make without a grant, as creating a space does. */
const initializeSpaceAcl = async (
  server: Server,
  space: string,
  acl: Record<string, "READ" | "WRITE" | "OWNER">,
): Promise<void> => {
  const authority = await connect(server);
  const opened = await openSession(authority, space, space);
  expectExists(opened.ok, "space identity should open its own space");
  const initialized = await transactSet(
    authority,
    space,
    opened.ok.sessionId,
    `of:${space}`,
    acl,
    1,
  );
  expectExists(initialized.ok, "space identity should initialize the ACL");
};

/**
 * Writes `space`'s deletion tombstone, naming `by`, through a second
 * connection to its store, and returns the `seq` it is stored at. With
 * `value`, writes that as the ACL document's value instead.
 */
const deleteElsewhere = async (
  store: URL,
  space: string,
  by: string,
  value: unknown = { deleted: { by } },
): Promise<number> => {
  const other = await Engine.open({
    url: resolveSpaceStoreUrl(store, space as `did:${string}:${string}`),
  });
  try {
    return Engine.applyCommit(other, {
      sessionId: "deletion-stand-in",
      space,
      commitClass: "system",
      commit: {
        localSeq: Engine.serverSeq(other) + 1,
        reads: { confirmed: [], pending: [] },
        operations: [{
          op: "set",
          id: `of:${space}`,
          value: { value },
        } as Operation],
      },
    }).seq;
  } finally {
    Engine.close(other);
  }
};

/**
 * Makes an invitation to `space` as `issuer`, an owner of it, in `engine`'s
 * store. It is never redeemed, so its verifier need only be one: these tests'
 * spaces are not DIDs a verifier can be made for.
 */
const inviteAs = (
  engine: Engine.Engine,
  space: string,
  issuer: string,
): void => {
  const host = "https://acl-invites.test";
  const credentials = createInviteCredentials();
  executeInvite(engine, {
    host,
    space,
    principal: issuer,
    now: Date.now(),
    operation: "create",
    body: {
      inviteId: credentials.inviteId,
      codeVerifier: inviteCodeVerifier({
        host,
        space: "did:key:z6MkiTBz1ymuepAQ4HEHYSF1H8MuKWGmRfDCwAZDGBnSpXXX",
        ...credentials,
      }),
      access: "READ",
      ttlSeconds: 60,
    },
  });
};

describe("v2-server-acl", () => {
  describe("the `accessListsEnforced` session-open field", () => {
    for (
      const [mode, enforced] of [
        ["enforce", true],
        ["observe", undefined],
        ["off", undefined],
        [undefined, undefined],
      ] as const
    ) {
      it(
        `is ${
          enforced ?? "absent"
        } in a \`session.open\` result from a server ${
          mode === undefined ? "given no access-list policy" : `in ${mode} mode`
        }`,
        async () => {
          const server = createAclServer(
            `memory://acl-reported-${mode ?? "none"}`,
            mode === undefined ? undefined : { mode },
          );
          try {
            const harness = await connect(server);
            const opened = await openSession(
              harness,
              "did:key:z6Mk-acl-reported",
              ALICE,
            );
            expectExists(opened.ok);

            expect(opened.ok.accessListsEnforced).toBe(enforced);
          } finally {
            await server.close();
          }
        },
      );
    }
  });

  describe("`enforce` mode", () => {
    it("leaves a new space unclaimed by an ordinary opener and returns `AuthorizationError` for their write", async () => {
      const server = createAclServer("memory://acl-enforce-stranger", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-1";
      const alice = await connect(server);
      try {
        const opened = await openSession(alice, space, ALICE);
        expectExists(
          opened.ok,
          "an authenticated principal may inspect a new space",
        );
        expect(opened.ok.serverSeq, "an ordinary open must not claim it").toBe(
          0,
        );

        const acl = await graphQuery(
          alice,
          space,
          opened.ok.sessionId,
          `of:${space}`,
        );
        expectExists(acl.ok);
        expect(
          acl.ok.entities[0]?.document ?? null,
          "ordinary open must not seed an ACL",
        ).toBeNull();

        const write = await transactSet(
          alice,
          space,
          opened.ok.sessionId,
          "of:doc:1",
          { hello: "world" },
          1,
        );
        expect(write.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("seals a custom root reservation at genesis and refuses changing it afterward", async () => {
      const server = createAclServer("memory://custom-root-genesis", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-custom-root-space";
      const root = {
        source: "system:system/loom/main.tsx",
        cause: "publication-seed",
      };
      try {
        const authority = await connect(server);
        const opened = await openSession(authority, space, space, {
          genesisRoot: root,
        });
        expectExists(opened.ok);
        const commit = {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          genesisRoot: root,
          operations: [{
            op: "set" as const,
            id: `of:${space}`,
            value: { value: { [ALICE]: "OWNER" } },
          }],
        };
        await authority.connection.receive(
          encodeMemoryBoundary({
            type: "transact",
            requestId: nextRequestId("root"),
            space,
            sessionId: opened.ok.sessionId,
            commit,
          }),
        );
        expect(nextResponse(authority.messages).error).toBeUndefined();
        expect(readGenesisRoot(await server.engineForSpace(space))).toEqual(
          root,
        );
        const owner = await connect(server);
        const ownerSession = await openSession(owner, space, ALICE);
        expectExists(ownerSession.ok);
        await owner.connection.receive(
          encodeMemoryBoundary({
            type: "transact",
            requestId: nextRequestId("root-replace"),
            space,
            sessionId: ownerSession.ok.sessionId,
            commit: {
              ...commit,
              genesisRoot: { ...root, cause: "replacement" },
            },
          }),
        );
        expect(nextResponse(owner.messages).error?.name).toBe(
          "AuthorizationError",
        );
        expect(readGenesisRoot(await server.engineForSpace(space))).toEqual(
          root,
        );
      } finally {
        await server.close();
      }
    });

    it("seals a creator-placed root reservation, which names no source, at genesis", async () => {
      const server = createAclServer("memory://creator-root-genesis", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-creator-root-space";
      const root = { cause: "in-space-root" };
      try {
        const authority = await connect(server);
        const opened = await openSession(authority, space, space, {
          genesisRoot: root,
        });
        expectExists(opened.ok);
        await authority.connection.receive(
          encodeMemoryBoundary({
            type: "transact",
            requestId: nextRequestId("creator-root"),
            space,
            sessionId: opened.ok.sessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              genesisRoot: root,
              operations: [{
                op: "set" as const,
                id: `of:${space}`,
                value: { value: { [ALICE]: "OWNER" } },
              }],
            },
          }),
        );
        expect(nextResponse(authority.messages).error).toBeUndefined();
        expect(readGenesisRoot(await server.engineForSpace(space))).toEqual(
          root,
        );
      } finally {
        await server.close();
      }
    });

    it("refuses a genesis transaction that differs from its authenticated root intent", async () => {
      const root = {
        source: "system:system/loom/main.tsx",
        cause: "signed-intent",
      };
      for (const variant of ["undeclared", "changed", "omitted"] as const) {
        const server = createAclServer(`memory://root-intent-${variant}`, {
          mode: "enforce",
        });
        const space = `did:key:z6Mk-root-intent-${variant}`;
        try {
          const authority = await connect(server);
          const opened = await openSession(
            authority,
            space,
            space,
            variant === "undeclared" ? {} : { genesisRoot: root },
          );
          expectExists(opened.ok);
          await authority.connection.receive(encodeMemoryBoundary({
            type: "transact",
            requestId: nextRequestId("intent"),
            space,
            sessionId: opened.ok.sessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              ...(variant === "omitted" ? {} : {
                genesisRoot: variant === "changed"
                  ? { ...root, cause: "changed" }
                  : root,
              }),
              operations: [{
                op: "set",
                id: `of:${space}`,
                value: { value: { [ALICE]: "OWNER" } },
              }],
            },
          }));
          expect(nextResponse(authority.messages).error?.name, variant).toBe(
            "AuthorizationError",
          );
          expect(readGenesisRoot(await server.engineForSpace(space)))
            .toBeUndefined();
          const acl = await graphQuery(
            authority,
            space,
            opened.ok.sessionId,
            `of:${space}`,
          );
          expectExists(acl.ok);
          expect(acl.ok.entities[0]?.document ?? null).toBeNull();
        } finally {
          await server.close();
        }
      }
    });

    it("refuses a custom root source outside the deployment's system sources", async () => {
      const server = createAclServer("memory://custom-root-invalid-source", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-invalid-custom-root-space";
      try {
        const authority = await connect(server);
        const opened = await openSession(authority, space, space);
        expectExists(opened.ok);
        await authority.connection.receive(encodeMemoryBoundary({
          type: "transact",
          requestId: nextRequestId("invalid-root"),
          space,
          sessionId: opened.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            genesisRoot: {
              source: "https://example.com/untrusted.tsx",
              cause: "seed",
            },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: { [ALICE]: "OWNER" } },
            }],
          },
        }));
        expect(nextResponse(authority.messages).error?.name).toBe(
          "ProtocolError",
        );
        expect(readGenesisRoot(await server.engineForSpace(space)))
          .toBeUndefined();
      } finally {
        await server.close();
      }
    });

    describe("a declared space kind", () => {
      const kind = "fabrichat-room";

      /** The genesis commit of `space`, granting ALICE OWNER and BOB WRITE. */
      const genesisOf = (space: string, spaceKind?: string) => ({
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        ...(spaceKind === undefined ? {} : { spaceKind }),
        operations: [{
          op: "set" as const,
          id: `of:${space}`,
          value: { value: { [ALICE]: "OWNER", [BOB]: "WRITE" } },
        }],
      });

      /**
       * Opens a session on `space` as its own key declaring {@link kind},
       * which the open reports no kind for, and commits the space's genesis
       * declaring the same kind.
       */
      const createKindedSpace = async (server: Server, space: string) => {
        const authority = await connect(server);
        const opened = await openSession(authority, space, space, {
          spaceKind: kind,
        });
        expectExists(opened.ok);
        expect(opened.ok.spaceKind).toBeUndefined();
        await authority.connection.receive(encodeMemoryBoundary({
          type: "transact",
          requestId: nextRequestId("kind-genesis"),
          space,
          sessionId: opened.ok.sessionId,
          commit: genesisOf(space, kind),
        }));
        expect(nextResponse(authority.messages).error).toBeUndefined();
      };

      it("seals the kind at genesis and reports it to a later `session.open`", async () => {
        const server = createAclServer("memory://space-kind-genesis", {
          mode: "enforce",
        });
        const space = "did:key:z6Mk-space-kind-space";
        try {
          await createKindedSpace(server, space);
          expect(readSpaceKind(await server.engineForSpace(space))).toBe(kind);
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          expect(opened.ok.spaceKind).toBe(kind);
        } finally {
          await server.close();
        }
      });

      it("reports no kind to a `session.open` of a space whose genesis declares none", async () => {
        const server = createAclServer("memory://space-kind-none", {
          mode: "enforce",
        });
        const space = "did:key:z6Mk-space-kind-none";
        try {
          const authority = await connect(server);
          const created = await openSession(authority, space, space);
          expectExists(created.ok);
          await authority.connection.receive(encodeMemoryBoundary({
            type: "transact",
            requestId: nextRequestId("kindless-genesis"),
            space,
            sessionId: created.ok.sessionId,
            commit: genesisOf(space),
          }));
          expect(nextResponse(authority.messages).error).toBeUndefined();
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          expect(opened.ok.serverSeq).toBe(1);
          expect(Object.hasOwn(opened.ok, "spaceKind")).toBe(false);
        } finally {
          await server.close();
        }
      });

      it("opens a space whose first commit's receipt holds no commit, and reports no kind", async () => {
        const server = createAclServer("memory://space-kind-no-commit", {
          mode: "enforce",
        });
        const space = "did:key:z6Mk-space-kind-no-commit";
        try {
          await createKindedSpace(server, space);
          (await server.engineForSpace(space)).database.prepare(
            'UPDATE "commit" SET original = ? WHERE seq = 1',
          ).run(encodeMemoryBoundary({ localSeq: 1, spaceKind: kind }));
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          expect(opened.ok.serverSeq).toBe(1);
          expect(Object.hasOwn(opened.ok, "spaceKind")).toBe(false);
        } finally {
          await server.close();
        }
      });

      it("returns an error for a `session.open` whose kind intent differs from the sealed kind, and opens one whose intent matches", async () => {
        const server = createAclServer("memory://space-kind-open-intent", {
          mode: "enforce",
        });
        const space = "did:key:z6Mk-space-kind-open-intent";
        try {
          await createKindedSpace(server, space);
          const differing = await openSession(
            await connect(server),
            space,
            BOB,
            { spaceKind: "notebook" },
          );
          expect(differing.error?.name).toBe("ProtocolError");
          expect(differing.error?.message).toBe(
            "The requested space kind differs from the space's immutable genesis",
          );
          const matching = await openSession(
            await connect(server),
            space,
            BOB,
            { spaceKind: kind },
          );
          expectExists(matching.ok);
          expect(matching.ok.spaceKind).toBe(kind);
        } finally {
          await server.close();
        }
      });

      it("returns an `AuthorizationError` for a kind on any commit but the space-key genesis, and writes nothing", async () => {
        const server = createAclServer("memory://space-kind-later", {
          mode: "enforce",
        });
        const space = "did:key:z6Mk-space-kind-later";
        try {
          await createKindedSpace(server, space);
          const bob = await connect(server);
          const bobSession = await openSession(bob, space, BOB);
          expectExists(bobSession.ok);
          const alice = await connect(server);
          const aliceSession = await openSession(alice, space, ALICE);
          expectExists(aliceSession.ok);
          const attempts = [
            {
              who: "a WRITE member's ordinary write",
              harness: bob,
              sessionId: bobSession.ok.sessionId,
              operation: {
                op: "set" as const,
                id: "of:doc:bob",
                value: { value: { from: "bob" } },
              },
            },
            {
              who: "an OWNER's access-list change",
              harness: alice,
              sessionId: aliceSession.ok.sessionId,
              operation: {
                op: "set" as const,
                id: `of:${space}`,
                value: { value: { [ALICE]: "OWNER" } },
              },
            },
          ];
          for (const attempt of attempts) {
            await attempt.harness.connection.receive(encodeMemoryBoundary({
              type: "transact",
              requestId: nextRequestId("kind-later"),
              space,
              sessionId: attempt.sessionId,
              commit: {
                localSeq: 2,
                reads: { confirmed: [], pending: [] },
                spaceKind: "notebook",
                operations: [attempt.operation],
              },
            }));
            const response = nextResponse(attempt.harness.messages);
            expect(response.error?.name, attempt.who).toBe(
              "AuthorizationError",
            );
            expect(response.error?.message, attempt.who).toBe(
              "A space kind requires space-key ACL genesis",
            );
          }
          expect(readSpaceKind(await server.engineForSpace(space))).toBe(kind);
          expect(await server.readDocument(space, "of:doc:bob")).toBeNull();
          expect((await server.readDocument(space, `of:${space}`))?.value)
            .toEqual({ [ALICE]: "OWNER", [BOB]: "WRITE" });
        } finally {
          await server.close();
        }
      });

      it("returns an `AuthorizationError` for a genesis commit that differs from its authenticated kind intent", async () => {
        for (const variant of ["undeclared", "changed", "omitted"] as const) {
          const server = createAclServer(`memory://kind-intent-${variant}`, {
            mode: "enforce",
          });
          const space = `did:key:z6Mk-kind-intent-${variant}`;
          try {
            const authority = await connect(server);
            const opened = await openSession(
              authority,
              space,
              space,
              variant === "undeclared" ? {} : { spaceKind: kind },
            );
            expectExists(opened.ok);
            await authority.connection.receive(encodeMemoryBoundary({
              type: "transact",
              requestId: nextRequestId("kind-intent"),
              space,
              sessionId: opened.ok.sessionId,
              commit: genesisOf(
                space,
                variant === "omitted"
                  ? undefined
                  : variant === "changed"
                  ? "notebook"
                  : kind,
              ),
            }));
            expect(nextResponse(authority.messages).error?.name, variant)
              .toBe("AuthorizationError");
            expect(readSpaceKind(await server.engineForSpace(space)), variant)
              .toBeUndefined();
            expect(await server.readDocument(space, `of:${space}`), variant)
              .toBeNull();
          } finally {
            await server.close();
          }
        }
      });

      it("returns a `ProtocolError` for a genesis commit declaring a kind that is not well formed", async () => {
        const server = createAclServer("memory://space-kind-malformed", {
          mode: "enforce",
        });
        const space = "did:key:z6Mk-space-kind-malformed";
        try {
          const authority = await connect(server);
          const opened = await openSession(authority, space, space);
          expectExists(opened.ok);
          await authority.connection.receive(encodeMemoryBoundary({
            type: "transact",
            requestId: nextRequestId("kind-malformed"),
            space,
            sessionId: opened.ok.sessionId,
            commit: genesisOf(space, "Fabrichat Room"),
          }));
          const response = nextResponse(authority.messages);
          expect(response.error?.name).toBe("ProtocolError");
          expect(response.error?.message).toBe("Invalid space kind");
          expect(await server.readDocument(space, `of:${space}`)).toBeNull();
        } finally {
          await server.close();
        }
      });
    });

    it("accepts the space identity's genesis ACL, then admits the granted owner and refuses everyone else", async () => {
      const server = createAclServer("memory://acl-enforce-space-genesis", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-genesis";
      const authority = await connect(server);
      const alice = await connect(server);
      try {
        const authoritySession = await openSession(authority, space, space);
        expectExists(
          authoritySession.ok,
          "space identity should open its space",
        );
        expect(authoritySession.ok.serverSeq).toBe(0);

        const genesis = await transactSet(
          authority,
          space,
          authoritySession.ok.sessionId,
          `of:${space}`,
          { [ALICE]: "OWNER" },
          1,
        );
        expectExists(genesis.ok, "space identity should write the genesis ACL");

        const opened = await openSession(alice, space, ALICE);
        expectExists(opened.ok, "the initialized owner should open the space");

        const acl = await graphQuery(
          alice,
          space,
          opened.ok.sessionId,
          `of:${space}`,
        );
        expectExists(acl.ok);
        const aclDoc = JSON.stringify(acl.ok);
        expect(aclDoc, "genesis should grant the user OWNER").toContain(ALICE);
        expect(aclDoc, "genesis should grant the user OWNER").toContain(
          "OWNER",
        );

        const write = await transactSet(
          alice,
          space,
          opened.ok.sessionId,
          "of:doc:1",
          { hello: "world" },
          1,
        );
        expectExists(write.ok, "initialized owner should be able to write");

        const bob = await connect(server);
        const denied = await openSession(bob, space, BOB);
        expect(denied.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("accepts a transact under a `WRITE` grant and returns `AuthorizationError` for its ACL-document write", async () => {
      const server = createAclServer("memory://acl-enforce-write-grant", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-2";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "WRITE",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);

        const bobSession = await openSession(bob, space, BOB);
        expectExists(bobSession.ok, "WRITE grant should allow session open");

        const write = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { from: "bob" },
          1,
        );
        expectExists(write.ok, "WRITE grant should allow transact");

        // ...but Bob cannot self-promote: ACL-doc writes need OWNER.
        const escalate = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          `of:${space}`,
          { [BOB]: "OWNER" },
          2,
        );
        expect(escalate.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("accepts a graph query under a `READ` grant and returns `AuthorizationError` for its write", async () => {
      const server = createAclServer("memory://acl-enforce-read-grant", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-3";
      const alice = await connect(server);
      const carol = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [CAROL]: "READ",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);
        await transactSet(
          alice,
          space,
          aliceSession.ok.sessionId,
          "of:doc:shared",
          { shared: true },
          1,
        );

        const carolSession = await openSession(carol, space, CAROL);
        expectExists(carolSession.ok, "READ grant should allow session open");

        const query = await graphQuery(
          carol,
          space,
          carolSession.ok.sessionId,
          "of:doc:shared",
        );
        expectExists(query.ok, "READ grant should allow graph queries");

        const write = await transactSet(
          carol,
          space,
          carolSession.ok.sessionId,
          "of:doc:carol",
          { from: "carol" },
          1,
        );
        expect(write.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it('opens the space to any principal read-only under a `"*"` `READ` grant', async () => {
      const server = createAclServer("memory://acl-enforce-anyone", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-4";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          "*": "READ",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);

        const bobSession = await openSession(bob, space, BOB);
        expectExists(
          bobSession.ok,
          "'*' READ should allow any principal to open",
        );
        const write = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { from: "bob" },
          1,
        );
        expect(write.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("gives a service DID implicit `OWNER` without claiming the space for it", async () => {
      const server = createAclServer("memory://acl-enforce-service", {
        mode: "enforce",
        serviceDids: [SERVICE],
      });
      const space = "did:key:z6Mk-acl-space-5";
      const service = await connect(server);
      const alice = await connect(server);
      try {
        const serviceSession = await openSession(service, space, SERVICE);
        expectExists(serviceSession.ok, "service DID should open any space");
        const ordinaryWrite = await transactSet(
          service,
          space,
          serviceSession.ok.sessionId,
          "of:doc:svc",
          { from: "service" },
          1,
        );
        expect(
          ordinaryWrite.error?.name,
          "even the service must initialize a new space with an ACL",
        ).toBe("AuthorizationError");

        const initialize = await transactSet(
          service,
          space,
          serviceSession.ok.sessionId,
          `of:${space}`,
          { [ALICE]: "OWNER" },
          2,
        );
        expectExists(
          initialize.ok,
          "service DID should initialize a valid ACL",
        );

        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);
        const write = await transactSet(
          alice,
          space,
          aliceSession.ok.sessionId,
          "of:doc:alice",
          { from: "alice" },
          1,
        );
        expectExists(write.ok);
      } finally {
        await server.close();
      }
    });

    it("accepts a private claim from the principal equal to the space DID", async () => {
      const server = createAclServer("memory://acl-enforce-space-key", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-6";
      const holder = await connect(server);
      try {
        const session = await openSession(holder, space, space);
        expectExists(
          session.ok,
          "space-key principal should open its own space",
        );
        const claim = await transactSet(
          holder,
          space,
          session.ok.sessionId,
          `of:${space}`,
          { [space]: "OWNER" },
          1,
        );
        expectExists(claim.ok, "space-key principal should initialize its ACL");
        const write = await transactSet(
          holder,
          space,
          session.ok.sessionId,
          "of:doc:self",
          { self: true },
          2,
        );
        expectExists(write.ok);
      } finally {
        await server.close();
      }
    });

    it("refuses the space DID whatever its space's ACL does not grant it once genesis lands", async () => {
      const server = createAclServer(
        "memory://acl-enforce-space-after-genesis",
        {
          mode: "enforce",
        },
      );
      const space = "did:key:z6Mk-acl-space-after-genesis";
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const refused = await openSession(await connect(server), space, space);
        expect(refused.error?.name).toBe("AuthorizationError");

        const alice = await connect(server);
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);
        expectExists(
          (await transactSet(
            alice,
            space,
            aliceSession.ok.sessionId,
            `of:${space}`,
            { [ALICE]: "OWNER", [space]: "READ" },
            1,
          )).ok,
        );

        const holder = await connect(server);
        const opened = await openSession(holder, space, space);
        expectExists(opened.ok, "a `READ` grant admits the space DID's open");
        expectExists(
          (await graphQuery(holder, space, opened.ok.sessionId, `of:${space}`))
            .ok,
        );
        const write = await transactSet(
          holder,
          space,
          opened.ok.sessionId,
          "of:doc:holder",
          { holder: true },
          1,
        );
        expect(write.error?.name).toBe("AuthorizationError");
        const claim = await transactSet(
          holder,
          space,
          opened.ok.sessionId,
          `of:${space}`,
          { [space]: "OWNER" },
          2,
        );
        expect(claim.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("grants a Home space's user, whose DID is the space, full access through the `OWNER` entry its genesis ACL names", async () => {
      const server = createAclServer("memory://acl-enforce-home", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-home";
      try {
        await initializeSpaceAcl(server, space, { [space]: "OWNER" });
        const user = await connect(server);
        const opened = await openSession(user, space, space);
        expectExists(opened.ok);
        expectExists(
          (await transactSet(
            user,
            space,
            opened.ok.sessionId,
            "of:doc:home",
            { home: true },
            1,
          )).ok,
        );
        const read = await graphQuery(
          user,
          space,
          opened.ok.sessionId,
          "of:doc:home",
        );
        expect(read.ok?.entities[0]?.document?.value).toEqual({ home: true });
        expectExists(
          (await transactSet(
            user,
            space,
            opened.ok.sessionId,
            `of:${space}`,
            { [space]: "OWNER", [BOB]: "READ" },
            2,
          )).ok,
        );

        const bob = await connect(server);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(bobSession.ok);
        const bobWrite = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { from: "bob" },
          1,
        );
        expect(bobWrite.error?.name).toBe("AuthorizationError");
        const carol = await openSession(await connect(server), space, CAROL);
        expect(carol.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("rechecks an established session's write capability after its grant is downgraded", async () => {
      const server = createAclServer("memory://acl-enforce-warm-downgrade", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-warm-downgrade";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "WRITE",
        });
        const owner = await openSession(alice, space, ALICE);
        const writer = await openSession(bob, space, BOB);
        expectExists(owner.ok);
        expectExists(writer.ok);
        for (let seq = 1; seq <= 3; seq++) {
          expectExists(
            (await transactSet(
              bob,
              space,
              writer.ok.sessionId,
              "of:counter",
              seq,
              seq,
            )).ok,
          );
        }
        expectExists(
          (await transactSet(
            alice,
            space,
            owner.ok.sessionId,
            `of:${space}`,
            { [ALICE]: "OWNER", [BOB]: "READ" },
            1,
          )).ok,
        );
        const denied = await transactSet(
          bob,
          space,
          writer.ok.sessionId,
          "of:counter",
          4,
          4,
        );
        expect(denied.error?.name).toBe("AuthorizationError");
        expectExists(
          (await graphQuery(bob, space, writer.ok.sessionId, "of:counter")).ok,
        );
        expect((await server.readDocument(space, "of:counter"))?.value).toBe(3);
      } finally {
        await server.close();
      }
    });

    it("revokes the session of a principal whose grant is removed and refuses its later messages", async () => {
      const server = createAclServer("memory://acl-enforce-revoke", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-7";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "WRITE",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);

        const bobSession = await openSession(bob, space, BOB);
        expectExists(bobSession.ok);
        const first = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { n: 1 },
          1,
        );
        expectExists(first.ok, "grant should allow Bob's first write");

        // Owner revokes Bob. Bob's live session is torn down (gating alone
        // would still let his existing subscriptions receive pushes).
        const revoke = await transactSet(
          alice,
          space,
          aliceSession.ok.sessionId,
          `of:${space}`,
          { [ALICE]: "OWNER" },
          1,
        );
        expectExists(revoke.ok);

        const revoked = shiftMessage(bob.messages);
        expect(revoked).toEqual({
          type: "session/revoked",
          space,
          sessionId: bobSession.ok.sessionId,
          reason: "unauthorized",
        });

        const second = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { n: 2 },
          2,
        );
        expect(second.error?.name, "the revoked session must be gone").toBe(
          "SessionError",
        );

        // And Bob cannot just open a new one.
        const reopen = await openSession(bob, space, BOB);
        expect(reopen.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("fails a resumed open with `SessionRevokedError` when revocation lands during its catch-up", async () => {
      const server = createAclServer(
        "memory://acl-enforce-resume-revoke-race",
        {
          mode: "enforce",
        },
      );
      const space = "did:key:z6Mk-acl-space-resume-revoke-race";
      const alice = await connect(server);
      const bob = await connect(server);
      const catchupStarted = Promise.withResolvers<void>();
      const releaseCatchup = Promise.withResolvers<void>();
      const originalSync = server.syncSessionForConnection.bind(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(aliceSession.ok);
        expectExists(bobSession.ok);

        bob.connection.close();
        await server.idle();
        const resumed = await connect(server);

        const blockedSync: Server["syncSessionForConnection"] = async (
          ...args
        ) => {
          catchupStarted.resolve();
          await releaseCatchup.promise;
          return await originalSync(...args);
        };
        server.syncSessionForConnection = blockedSync;

        const reopening = server.openSession({
          type: "session.open",
          requestId: nextRequestId("resume-revoke-race"),
          space,
          session: {
            sessionId: bobSession.ok.sessionId,
            sessionToken: bobSession.ok.sessionToken,
          },
          invocation: {
            iss: BOB,
            aud: resumed.sessionOpen.audience,
            challenge: resumed.sessionOpen.challenge.value,
          },
        }, resumed.connection);
        await catchupStarted.promise;

        const revoke = await server.transact({
          type: "transact",
          requestId: nextRequestId("resume-revoke-race-revoke"),
          space,
          sessionId: aliceSession.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: { [ALICE]: "OWNER" } },
            }],
          },
        });
        expectExists(revoke.ok);
        releaseCatchup.resolve();

        const reopened = await reopening;
        expect(reopened.ok).toBeUndefined();
        expect(reopened.error?.name).toBe("SessionRevokedError");
        expect(server.isSessionAttached(
          space,
          bobSession.ok.sessionId,
          resumed.connection.id,
        )).toBe(false);
      } finally {
        releaseCatchup.resolve();
        server.syncSessionForConnection = originalSync;
        await server.close();
      }
    });

    it("rejects a taken-over session's in-flight transaction with `SessionError`", async () => {
      const server = createAclServer("memory://acl-enforce-transact-takeover", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-transact-takeover";
      const first = await connect(server);
      const second = await connect(server);
      const openEngineStarted = Promise.withResolvers<void>();
      const releaseOpenEngine = Promise.withResolvers<void>();
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const opened = await openSession(first, space, ALICE);
        expectExists(opened.ok);

        let pauseNextOpen = true;
        server.accessForTestingOnly.engineOpener = async (
          requestedSpace,
          open,
        ) => {
          if (pauseNextOpen) {
            pauseNextOpen = false;
            openEngineStarted.resolve();
            await releaseOpenEngine.promise;
          }
          return await open(requestedSpace);
        };

        const staleWrite = server.transact({
          type: "transact",
          requestId: nextRequestId("transact-takeover-stale"),
          space,
          sessionId: opened.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: "of:doc:stale-takeover",
              value: { value: { stale: true } },
            }],
          },
        });
        await openEngineStarted.promise;

        const replacement = await openSession(second, space, ALICE, {
          sessionId: opened.ok.sessionId,
          sessionToken: opened.ok.sessionToken,
        });
        expectExists(replacement.ok);
        expect(shiftMessage(first.messages)).toEqual({
          type: "session/revoked",
          space,
          sessionId: opened.ok.sessionId,
          reason: "taken-over",
        });

        releaseOpenEngine.resolve();
        const rejected = await staleWrite;
        expect(rejected.error?.name).toBe("SessionError");
        expect(await server.readDocument(space, "of:doc:stale-takeover"))
          .toBeNull();
      } finally {
        releaseOpenEngine.resolve();
        await server.close();
      }
    });

    it("rejects a write queued behind the revocation of its session", async () => {
      const server = createAclServer("memory://acl-enforce-revoke-race", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-revoke-race";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "OWNER",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(aliceSession.ok);
        expectExists(bobSession.ok);

        // Starting the revoke first deterministically queues both transactions
        // at the old ACL. Session validity and authorization are checked beside
        // apply: once Alice's ACL commit lands and revokes Bob, Bob's
        // already-started request is denied before it can commit.
        const [revoke, write] = await Promise.all([
          server.transact({
            type: "transact",
            requestId: nextRequestId("revoke-race"),
            space,
            sessionId: aliceSession.ok.sessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              operations: [{
                op: "set",
                id: `of:${space}`,
                value: { value: { [ALICE]: "OWNER" } },
              }],
            },
          }),
          server.transact({
            type: "transact",
            requestId: nextRequestId("write-race"),
            space,
            sessionId: bobSession.ok.sessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              operations: [{
                op: "set",
                id: "of:doc:bob-race",
                value: { value: { shouldNotLand: true } },
              }],
            },
          }),
        ]);
        expectExists(revoke.ok);
        expect(write.error?.name).toBe("SessionError");
        expect(await server.readDocument(space, "of:doc:bob-race")).toBeNull();
      } finally {
        await server.close();
      }
    });

    it("evaluates a graph query queued ahead of a revocation against the old ACL", async () => {
      const server = createAclServer("memory://acl-enforce-query-race", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-query-race";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(aliceSession.ok);
        expectExists(bobSession.ok);

        // Starting the query first deterministically queues both operations at
        // the old ACL. Authorization and graph evaluation must share one engine
        // turn: Bob may receive the old ACL, but must never read the
        // post-revoke ACL.
        const [query, revoke] = await Promise.all([
          server.graphQuery({
            type: "graph.query",
            requestId: nextRequestId("query-race"),
            space,
            sessionId: bobSession.ok.sessionId,
            query: {
              roots: [{
                id: `of:${space}`,
                selector: { path: [], schema: false },
              }],
            },
          }),
          server.transact({
            type: "transact",
            requestId: nextRequestId("query-race-revoke"),
            space,
            sessionId: aliceSession.ok.sessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              operations: [{
                op: "set",
                id: `of:${space}`,
                value: { value: { [ALICE]: "OWNER" } },
              }],
            },
          }),
        ]);

        expectExists(revoke.ok);
        expect(query.ok?.entities[0]?.document?.value).toEqual({
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
      } finally {
        await server.close();
      }
    });

    it("settles an in-flight query with `SessionRevokedError` after the revocation", async () => {
      const server = createAclServer("memory://acl-enforce-query-send-race", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-query-send-race";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(aliceSession.ok);
        expectExists(bobSession.ok);

        const queryRequestId = nextRequestId("query-send-race");
        const query = bob.connection.receive(encodeMemoryBoundary({
          type: "graph.query",
          requestId: queryRequestId,
          space,
          sessionId: bobSession.ok.sessionId,
          query: {
            roots: [{
              id: `of:${space}`,
              selector: { path: [], schema: false },
            }],
          },
        }));
        // Let the connection enter graphQuery and block on its engine turn
        // before the competing ACL commit runs.
        await Promise.resolve();
        const revoke = server.transact({
          type: "transact",
          requestId: nextRequestId("query-send-race-revoke"),
          space,
          sessionId: aliceSession.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: { [ALICE]: "OWNER" } },
            }],
          },
        });
        expectExists((await revoke).ok);
        await query;

        expect(bob.messages).toEqual([
          {
            type: "session/revoked",
            space,
            sessionId: bobSession.ok.sessionId,
            reason: "unauthorized",
          },
          {
            type: "response",
            requestId: queryRequestId,
            error: {
              name: "SessionRevokedError",
              message: "Session was revoked while the request was in flight",
            },
          },
        ]);
      } finally {
        await server.close();
      }
    });

    it("evaluates a watch set queued ahead of a revocation against the old ACL", async () => {
      const server = createAclServer("memory://acl-enforce-watch-race", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-watch-race";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(aliceSession.ok);
        expectExists(bobSession.ok);

        const [watch, revoke] = await Promise.all([
          server.watchSet({
            type: "session.watch.set",
            requestId: nextRequestId("watch-race"),
            space,
            sessionId: bobSession.ok.sessionId,
            watches: [{
              id: "acl",
              kind: "graph",
              query: {
                roots: [{
                  id: `of:${space}`,
                  selector: { path: [], schema: false },
                }],
              },
            }],
          }),
          server.transact({
            type: "transact",
            requestId: nextRequestId("watch-race-revoke"),
            space,
            sessionId: aliceSession.ok.sessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              operations: [{
                op: "set",
                id: `of:${space}`,
                value: { value: { [ALICE]: "OWNER" } },
              }],
            },
          }),
        ]);

        expectExists(revoke.ok);
        expect(watch.ok?.sync.upserts[0]?.doc?.value).toEqual({
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
      } finally {
        await server.close();
      }
    });

    it("emits nothing from an in-flight refresh once the session is revoked", async () => {
      const server = createAclServer("memory://acl-enforce-refresh-race", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-refresh-race";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(aliceSession.ok);
        expectExists(bobSession.ok);

        const watchedId = "of:doc:refresh-race";
        await bob.connection.receive(encodeMemoryBoundary({
          type: "session.watch.set",
          requestId: nextRequestId("watch-refresh-race"),
          space,
          sessionId: bobSession.ok.sessionId,
          watches: [{
            id: "acl",
            kind: "graph",
            query: {
              roots: [{
                id: watchedId,
                selector: { path: [], schema: false },
              }],
            },
          }],
        }));
        expectExists(assertResponse(shiftMessage(bob.messages)).ok);

        // Make the watched graph differ from Bob's cached snapshot.
        // writeDocument schedules its normal timer refresh, but the manual
        // refresh below starts in this turn before that timer can run.
        await server.writeDocument(space, watchedId, { changed: true });

        // refreshDirty yields while re-evaluating the watch. The revoke then
        // drops Bob's session before the refresh result is ready to send.
        const refresh = bob.connection.refreshDirty(space);
        const revoke = server.transact({
          type: "transact",
          requestId: nextRequestId("refresh-race-revoke"),
          space,
          sessionId: aliceSession.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: { [ALICE]: "OWNER" } },
            }],
          },
        });
        expectExists((await revoke).ok);
        await refresh;

        expect(bob.messages).toEqual([{
          type: "session/revoked",
          space,
          sessionId: bobSession.ok.sessionId,
          reason: "unauthorized",
        }]);
      } finally {
        await server.close();
      }
    });

    it("returns the commit response to an owner who removes their own access before revoking them", async () => {
      // The writing session must receive its transact response before any
      // revocation — otherwise the client treats session/revoked as terminal
      // and reports the successful self-removal as a failure. The access change
      // still takes effect on the owner's next message.
      const server = createAclServer("memory://acl-enforce-self-remove", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-space-self";
      const alice = await connect(server);
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);

        // Alice rewrites the ACL to drop herself entirely (someone else owns
        // now).
        const selfRemove = await transactSet(
          alice,
          space,
          aliceSession.ok.sessionId,
          `of:${space}`,
          { [BOB]: "OWNER" },
          1,
        );
        expectExists(
          selfRemove.ok,
          "self-removal commit must succeed and report ok, not a revocation",
        );
        // The terminal session/revoked ARRIVES — but only AFTER the verdict
        // (transactSet consumed the response above, so it ordered first). The
        // detached session can never be delivered a catch-up marker, and the
        // revocation is what tells the client its sync channel is gone so a
        // parked accept applies immediately (CT-1927).
        expect(
          alice.messages.map((message) => (message as { type?: string }).type),
          "the writer is revoked only after its own response",
        ).toEqual(["session/revoked"]);
        alice.messages.length = 0;

        // The writer's session was still dropped from the registry (so it
        // receives no further pushes without READ): its next message fails
        // closed as an unknown session.
        const after = await transactSet(
          alice,
          space,
          aliceSession.ok.sessionId,
          "of:doc:after",
          { n: 1 },
          2,
        );
        expect(after.error?.name).toBe("SessionError");
      } finally {
        await server.close();
      }
    });

    describe("a principal without `OWNER` removing its own entry", () => {
      /**
       * Initializes `space` on `server` with `acl`, opens a session on it as
       * `principal`, and has that session send `value` as the whole access-list
       * document. Returns the response, and closes nothing.
       */
      async function sendAclAs(
        server: Server,
        space: string,
        acl: Record<string, "READ" | "WRITE" | "OWNER">,
        principal: string,
        value: Record<string, unknown>,
      ): Promise<ResponseMessage<{ seq: number }>> {
        await initializeSpaceAcl(server, space, acl);
        const harness = await connect(server);
        const opened = await openSession(harness, space, principal);
        expectExists(opened.ok);
        return await transactOperation(
          harness,
          space,
          opened.ok.sessionId,
          { op: "set", id: `of:${space}`, value },
          1,
        );
      }

      for (const level of ["READ", "WRITE"] as const) {
        it(`admits a \`${level}\` member's list less its own entry, after which the member cannot open the space`, async () => {
          const server = createAclServer(`memory://acl-leave-${level}`, {
            mode: "enforce",
          });
          const space = `did:key:z6Mk-acl-leave-${level}`;
          try {
            const response = await sendAclAs(
              server,
              space,
              { [ALICE]: "OWNER", [BOB]: level, [CAROL]: "WRITE" },
              BOB,
              { value: { [ALICE]: "OWNER", [CAROL]: "WRITE" } },
            );

            expectExists(response.ok);
            expect(await server.readDocument(space, `of:${space}`)).toEqual({
              value: { [ALICE]: "OWNER", [CAROL]: "WRITE" },
            });
            const reopen = await openSession(await connect(server), space, BOB);
            expect(reopen.error?.name).toBe("AuthorizationError");
          } finally {
            await server.close();
          }
        });
      }

      it("admits the removal in `observe` mode, which refuses any other access-list write without `OWNER`", async () => {
        const server = createAclServer("memory://acl-leave-observe", {
          mode: "observe",
        });
        const space = "did:key:z6Mk-acl-leave-observe";
        try {
          const response = await sendAclAs(
            server,
            space,
            { [ALICE]: "OWNER", [BOB]: "WRITE" },
            BOB,
            { value: { [ALICE]: "OWNER" } },
          );

          expectExists(response.ok);
          expect(await server.readDocument(space, `of:${space}`)).toEqual({
            value: { [ALICE]: "OWNER" },
          });
        } finally {
          await server.close();
        }
      });

      it('returns `AuthorizationError` and keeps the list for a session with no principal, opened under a `"*"` entry', async () => {
        // Such a session has no entry of its own to remove; the `"*"` entry is
        // what lets it open the space at all.

        const server = createAclServer("memory://acl-leave-anonymous", {
          mode: "enforce",
        });
        const space = "did:key:z6Mk-acl-leave-anonymous";
        const acl = { [ALICE]: "OWNER", "*": "WRITE" } as const;
        try {
          await initializeSpaceAcl(server, space, acl);
          const harness = await connect(server);
          const opened = await openSession(
            harness,
            space,
            undefined as unknown as string,
          );
          expectExists(opened.ok);
          const response = await transactOperation(
            harness,
            space,
            opened.ok.sessionId,
            {
              op: "set",
              id: `of:${space}`,
              value: { value: { [ALICE]: "OWNER" } },
            },
            1,
          );

          expect(response.error?.name).toBe("AuthorizationError");
          expect(await server.readDocument(space, `of:${space}`)).toEqual({
            value: acl,
          });
        } finally {
          await server.close();
        }
      });

      for (
        const [description, acl, value] of [
          [
            "also removes another entry",
            { [ALICE]: "OWNER", [BOB]: "WRITE", [CAROL]: "WRITE" },
            { value: { [ALICE]: "OWNER" } },
          ],
          [
            "also changes another entry's level",
            { [ALICE]: "OWNER", [BOB]: "WRITE", [CAROL]: "WRITE" },
            { value: { [ALICE]: "OWNER", [CAROL]: "OWNER" } },
          ],
          [
            "also adds an entry",
            { [ALICE]: "OWNER", [BOB]: "WRITE" },
            { value: { [ALICE]: "OWNER", [CAROL]: "READ" } },
          ],
          [
            "also adds a field to the document",
            { [ALICE]: "OWNER", [BOB]: "WRITE" },
            { value: { [ALICE]: "OWNER" }, source: { "/": "of:elsewhere" } },
          ],
          [
            "keeps its own entry, at another level",
            { [ALICE]: "OWNER", [BOB]: "WRITE" },
            { value: { [ALICE]: "OWNER", [BOB]: "READ" } },
          ],
          [
            'is sent under a `"*"` entry',
            { [ALICE]: "OWNER", [BOB]: "WRITE", "*": "READ" },
            { value: { [ALICE]: "OWNER", "*": "READ" } },
          ],
          [
            "removes someone else's entry instead",
            { [ALICE]: "OWNER", [BOB]: "WRITE", [CAROL]: "WRITE" },
            { value: { [ALICE]: "OWNER", [BOB]: "WRITE" } },
          ],
        ] as const
      ) {
        it(`returns \`AuthorizationError\` and keeps the list for a write that ${description}`, async () => {
          const server = createAclServer("memory://acl-leave-refused", {
            mode: "enforce",
          });
          const space = "did:key:z6Mk-acl-leave-refused";
          try {
            const response = await sendAclAs(server, space, acl, BOB, value);

            expect(response.error?.name).toBe("AuthorizationError");
            expect(await server.readDocument(space, `of:${space}`)).toEqual({
              value: acl,
            });
          } finally {
            await server.close();
          }
        });
      }
    });

    it("grants authenticated `READ` and `WRITE` but never `OWNER` on a legacy space without an ACL", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-public-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-legacy-public";
      try {
        const seedServer = createAclServer(store, { mode: "off" });
        try {
          const seed = await connect(seedServer);
          const opened = await openSession(seed, space, ALICE);
          expectExists(opened.ok);
          const write = await transactSet(
            seed,
            space,
            opened.ok.sessionId,
            "of:doc:legacy",
            { legacy: true },
            1,
          );
          expectExists(write.ok);
        } finally {
          await seedServer.close();
        }

        const server = createAclServer(store, { mode: "enforce" });
        try {
          const bob = await connect(server);
          const opened = await openSession(bob, space, BOB);
          expectExists(opened.ok, "legacy ACL-less space should be public");

          const read = await graphQuery(
            bob,
            space,
            opened.ok.sessionId,
            "of:doc:legacy",
          );
          expectExists(read.ok);
          expect(read.ok.entities[0]?.document?.value).toEqual({
            legacy: true,
          });

          const write = await transactSet(
            bob,
            space,
            opened.ok.sessionId,
            "of:doc:bob",
            { public: true },
            1,
          );
          expectExists(write.ok, "public compatibility includes WRITE");

          const claim = await transactSet(
            bob,
            space,
            opened.ok.sessionId,
            `of:${space}`,
            { [BOB]: "OWNER" },
            2,
          );
          expect(
            claim.error?.name,
            "public compatibility must never grant OWNER",
          ).toBe("AuthorizationError");
        } finally {
          await server.close();
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("returns `AuthorizationError` for the space identity's claim on a populated space without an ACL, and revokes its public readers once a service DID claims it", async () => {
      const directory = await Deno.makeTempDir({ prefix: "memory-acl-home-" });
      const store = toFileUrl(`${directory}/`);
      const space = ALICE;
      try {
        const seedServer = createAclServer(store, { mode: "off" });
        try {
          const bob = await connect(seedServer);
          const opened = await openSession(bob, space, BOB);
          expectExists(opened.ok);
          expectExists(
            (await transactSet(
              bob,
              space,
              opened.ok.sessionId,
              "of:doc:legacy-home",
              { legacy: true },
              1,
            )).ok,
          );
        } finally {
          await seedServer.close();
        }

        const server = createAclServer(store, {
          mode: "enforce",
          serviceDids: [SERVICE],
        });
        try {
          const legacyReader = await connect(server);
          const legacySession = await openSession(legacyReader, space, BOB);
          expectExists(legacySession.ok, "legacy home starts public");

          const holder = await connect(server);
          const opened = await openSession(holder, space, space);
          expectExists(opened.ok);
          const claim = await transactSet(
            holder,
            space,
            opened.ok.sessionId,
            `of:${space}`,
            { [space]: "OWNER" },
            1,
          );
          expect(
            claim.error?.name,
            "the space identity holds no more than any authenticated principal",
          ).toBe("AuthorizationError");
          const write = await transactSet(
            holder,
            space,
            opened.ok.sessionId,
            "of:doc:holder",
            { holder: true },
            2,
          );
          expectExists(write.ok, "public compatibility includes WRITE");
          const acl = await graphQuery(
            holder,
            space,
            opened.ok.sessionId,
            `of:${space}`,
          );
          expectExists(acl.ok);
          expect(acl.ok.entities[0]?.document ?? null).toBeNull();
          expect(legacyReader.messages).toEqual([]);

          const service = await connect(server);
          const serviceSession = await openSession(service, space, SERVICE);
          expectExists(serviceSession.ok);
          const serviceClaim = await transactSet(
            service,
            space,
            serviceSession.ok.sessionId,
            `of:${space}`,
            { [space]: "OWNER" },
            1,
          );
          expectExists(serviceClaim.ok);

          expect(shiftMessage(legacyReader.messages)).toEqual({
            type: "session/revoked",
            space,
            sessionId: legacySession.ok.sessionId,
            reason: "unauthorized",
          });

          const bob = await connect(server);
          const denied = await openSession(bob, space, BOB);
          expect(denied.error?.name).toBe("AuthorizationError");
          const owner = await connect(server);
          expectExists((await openSession(owner, space, space)).ok);
        } finally {
          await server.close();
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("returns `ProtocolError` for an ACL mutation that leaves no concrete owner", async () => {
      const server = createAclServer("memory://acl-validate-owner", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-validate-owner";
      const alice = await connect(server);
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const opened = await openSession(alice, space, ALICE);
        expectExists(opened.ok);

        const invalidOperations: Record<string, unknown>[] = [
          { op: "set", id: `of:${space}`, value: { value: {} } },
          {
            op: "set",
            id: `of:${space}`,
            value: { value: { "*": "OWNER" } },
          },
          {
            op: "set",
            id: `of:${space}`,
            value: { value: { [ALICE]: "READ" } },
          },
          {
            op: "set",
            id: `of:${space}`,
            value: { value: { [ALICE]: "ADMIN" } },
          },
          { op: "delete", id: `of:${space}` },
          {
            op: "patch",
            id: `of:${space}`,
            patches: [{ op: "remove", path: `/${ALICE}` }],
          },
          {
            op: "set",
            id: `of:${space}`,
            scope: "user",
            value: { value: { [ALICE]: "OWNER" } },
          },
        ];

        let localSeq = 1;
        for (const operation of invalidOperations) {
          const response = await transactOperation(
            alice,
            space,
            opened.ok.sessionId,
            operation,
            localSeq++,
          );
          expect(response.error?.name).toBe("ProtocolError");
        }

        const acl = await graphQuery(
          alice,
          space,
          opened.ok.sessionId,
          `of:${space}`,
        );
        expect(acl.ok?.entities[0]?.document?.value).toEqual({
          [ALICE]: "OWNER",
        });
      } finally {
        await server.close();
      }
    });

    it("returns `ProtocolError` for a genesis ACL without a concrete `OWNER` and leaves the space uninitialized", async () => {
      // The runner's genesis-supplied ACL option hands the caller's document to
      // this same admission check (no client-side validation): a space identity
      // that tries to mint an unowned or malformed space is refused at genesis
      // with the existing shape error, and genesis stays owed. This pins
      // behavior the server already had — no server code changed — rather than
      // driving new behavior; it reddens when `hasConcreteOwner` is dropped
      // from `#validateAclCommit` (mutation witnessed).
      const server = createAclServer("memory://acl-genesis-unowned", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-genesis-unowned";
      const authority = await connect(server);
      try {
        const opened = await openSession(authority, space, space);
        expectExists(opened.ok, "space identity should open its own space");
        const unowned: Record<string, unknown>[] = [
          {},
          { "*": "OWNER" },
          { "*": "OWNER", [ALICE]: "WRITE" },
          { [ALICE]: "WRITE", [BOB]: "READ" },
          { [ALICE]: "ADMIN" },
        ];
        let localSeq = 1;
        for (const acl of unowned) {
          const response = await transactSet(
            authority,
            space,
            opened.ok.sessionId,
            `of:${space}`,
            acl,
            localSeq++,
          );
          expect(response.error?.name).toBe("ProtocolError");
          expect(response.error?.message).toBe(
            "ACL must be valid and retain at least one concrete OWNER",
          );
        }
        // Still fresh: an ordinary write is refused for want of genesis, and
        // there is no ACL document.
        const ordinary = await transactSet(
          authority,
          space,
          opened.ok.sessionId,
          "of:after-refused-genesis",
          { value: 1 },
          localSeq++,
        );
        expect(ordinary.error?.name).toBe("AuthorizationError");
        expect(ordinary.error?.message).toBe(
          `Space ${space} requires an ACL genesis commit before ordinary writes`,
        );
        expect(await server.readDocument(space, `of:${space}`)).toBeNull();

        // A concrete OWNER then initializes it — the check refused the
        // document, not the identity.
        const sealed = await transactSet(
          authority,
          space,
          opened.ok.sessionId,
          `of:${space}`,
          { [space]: "OWNER", [ALICE]: "WRITE" },
          localSeq++,
        );
        expectExists(sealed.ok);
        expect(sealed.ok.seq, "the genesis ACL is the first commit").toBe(1);
      } finally {
        await server.close();
      }
    });

    it("returns `ProtocolError` for an ACL mutation on a non-default branch or mixed with ordinary writes", async () => {
      const server = createAclServer("memory://acl-validate-commit-shape", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-validate-commit-shape";
      const alice = await connect(server);
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const opened = await openSession(alice, space, ALICE);
        expectExists(opened.ok);

        const nonDefaultBranch = await server.transact({
          type: "transact",
          requestId: nextRequestId("acl-non-default-branch"),
          space,
          sessionId: opened.ok.sessionId,
          commit: {
            branch: "feature",
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: { [ALICE]: "OWNER", [BOB]: "READ" } },
            }],
          },
        });
        expect(nonDefaultBranch.error?.name).toBe("ProtocolError");

        const mixed = await server.transact({
          type: "transact",
          requestId: nextRequestId("acl-mixed-commit"),
          space,
          sessionId: opened.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [
              {
                op: "set",
                id: `of:${space}`,
                value: { value: { [ALICE]: "OWNER", [BOB]: "READ" } },
              },
              {
                op: "set",
                id: "of:ordinary",
                value: { value: { mixed: true } },
              },
            ],
          },
        });
        expect(mixed.error?.name).toBe("ProtocolError");
        expect(await server.readDocument(space, "of:ordinary")).toBeNull();
      } finally {
        await server.close();
      }
    });

    it("authorizes carried SQLite readers and refuses reader impersonation", async () => {
      const diskPath = Deno.makeTempFileSync({ suffix: ".sqlite" });
      const database = new Database(diskPath);
      database.exec("CREATE TABLE lookup (value TEXT)");
      database.exec("INSERT INTO lookup VALUES ('visible')");
      database.close();
      const server = createAclServer("memory://acl-sqlite-carried-reader", {
        mode: "enforce",
        delegatingDids: [SERVICE],
      });
      const space = "did:key:z6Mk-acl-sqlite-reader";
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        const ownerHarness = await connect(server);
        const owner = await openSession(ownerHarness, space, ALICE);
        const service = await openSession(
          await connect(server),
          space,
          SERVICE,
          {
            actingAs: "space-owner",
          },
        );
        expectExists(owner.ok);
        expectExists(service.ok);
        const registered = await server.sqliteRegisterDiskSource({
          type: "sqlite.register-disk-source",
          requestId: nextRequestId("register"),
          space,
          sessionId: owner.ok.sessionId,
          id: "of:carried-reader-db",
          path: diskPath,
        });
        expectExists(registered.ok);
        const query = (sessionId: string, principal: string) =>
          server.sqliteQuery({
            type: "sqlite.query",
            requestId: nextRequestId("query"),
            space,
            sessionId,
            db: { id: "of:carried-reader-db" },
            sql: "SELECT value FROM lookup",
            reader: { principal },
          });
        expect((await query(service.ok.sessionId, BOB)).ok?.rows).toEqual([{
          value: "visible",
        }]);
        expect((await query(service.ok.sessionId, CAROL)).error?.name).toBe(
          "AuthorizationError",
        );
        expect((await query(owner.ok.sessionId, BOB)).error?.name).toBe(
          "AuthorizationError",
        );
        const readStarted = Promise.withResolvers<void>();
        const resumeRead = Promise.withResolvers<void>();
        // The held read also counts as slow: the clock moves 250 ms while it
        // waits, so its slow-query entry says what the caller was told.
        const realNow = performance.now.bind(performance);
        let nowOffsetMs = 0;
        performance.now = () => realNow() + nowOffsetMs;
        server.accessForTestingOnly.engineOpener = async (
          requestedSpace,
          open,
          purpose,
        ) => {
          // Hold the cell read between admission and the final access check.
          if (purpose === "sqlite-read") {
            nowOffsetMs += 250;
            readStarted.resolve();
            await resumeRead.promise;
          }
          return await open(requestedSpace);
        };
        const reading = server.sqliteQuery({
          type: "sqlite.query",
          requestId: nextRequestId("in-flight"),
          space,
          sessionId: service.ok.sessionId,
          db: { id: "of:carried-reader-cell-db", tables: {} },
          sql: "SELECT 1",
          reader: { principal: BOB },
        });
        // A publication turn opens the engine while it holds the space's
        // publication lock. The hook lets that open through, so the
        // revocation below, which waits for the same lock, can proceed.
        const publishing = server.accessForTestingOnly.withSpacePublicationLock(
          space,
          () => server.engineForSpace(space),
        );
        await readStarted.promise;
        let revoked;
        try {
          try {
            revoked = await transactSet(
              ownerHarness,
              space,
              owner.ok.sessionId,
              `of:${space}`,
              { [ALICE]: "OWNER" },
              1,
            );
          } finally {
            resumeRead.resolve();
            server.accessForTestingOnly.engineOpener = undefined;
          }
          expect((await reading).error?.name).toBe("AuthorizationError");
        } finally {
          performance.now = realNow;
        }
        await publishing;
        const slowRead = getSlowQueries().find((slow) =>
          slow.space === space && slow.operation === "sqlite.query"
        );
        expect(slowRead?.outcome).toBe("AuthorizationError");
        expect(slowRead?.rows).toBeUndefined();
        expectExists(revoked.ok);
        expect((await query(service.ok.sessionId, BOB)).error?.name).toBe(
          "AuthorizationError",
        );
      } finally {
        await server.close();
        Deno.removeSync(diskPath);
      }
    });

    it("gates the auxiliary read and operator surfaces by capability", async () => {
      const diskPath = Deno.makeTempFileSync({ suffix: ".sqlite" });
      const database = new Database(diskPath);
      database.exec("CREATE TABLE lookup (value TEXT)");
      database.exec("INSERT INTO lookup (value) VALUES ('visible')");
      database.close();

      const server = createAclServer("memory://acl-auxiliary-surfaces", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-auxiliary-surfaces";
      const alice = await connect(server);
      const bob = await connect(server);
      const carol = await connect(server);
      const diskId = "of:acl-disk-source";
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
          [CAROL]: "WRITE",
        });
        const aliceSession = await openSession(alice, space, ALICE);
        const bobSession = await openSession(bob, space, BOB);
        const carolSession = await openSession(carol, space, CAROL);
        expectExists(aliceSession.ok);
        expectExists(bobSession.ok);
        expectExists(carolSession.ok);

        const deniedRegistration = await server.sqliteRegisterDiskSource({
          type: "sqlite.register-disk-source",
          requestId: nextRequestId("acl-disk-register-denied"),
          space,
          sessionId: carolSession.ok.sessionId,
          id: diskId,
          path: diskPath,
        });
        expect(deniedRegistration.error?.name).toBe("AuthorizationError");

        const registered = await server.sqliteRegisterDiskSource({
          type: "sqlite.register-disk-source",
          requestId: nextRequestId("acl-disk-register"),
          space,
          sessionId: aliceSession.ok.sessionId,
          id: diskId,
          path: diskPath,
        });
        expectExists(registered.ok);

        const sqliteRead = await server.sqliteQuery({
          type: "sqlite.query",
          requestId: nextRequestId("acl-sqlite-read"),
          space,
          sessionId: bobSession.ok.sessionId,
          db: { id: diskId },
          sql: "SELECT value FROM lookup",
        });
        expect(sqliteRead.ok?.rows).toEqual([{ value: "visible" }]);

        const entityIds = await server.listEntityIds({
          type: "entity-id.list",
          requestId: nextRequestId("acl-entity-identifiers"),
          space,
          sessionId: bobSession.ok.sessionId,
        });
        expect(entityIds.ok?.ids).toEqual([`of:${space}`]);

        const entityExists = await server.entityIdExists({
          type: "entity-id.exists",
          requestId: nextRequestId("acl-entity-exists"),
          space,
          sessionId: bobSession.ok.sessionId,
          id: `of:${space}`,
        });
        expect(entityExists.ok?.exists).toBe(true);

        const watch = await server.watchAdd({
          type: "session.watch.add",
          requestId: nextRequestId("acl-watch-add"),
          space,
          sessionId: bobSession.ok.sessionId,
          watches: [],
        });
        expectExists(watch.ok);
      } finally {
        await server.close();
        await Deno.remove(diskPath);
      }
    });

    it("returns `AuthorizationError` for entity identifier reads without `READ`", async () => {
      const sessions = new SessionRegistry();
      const server = new Server({
        sessions,
        store: new URL("memory://acl-entity-identifiers-denied"),
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: (message) => {
          const iss = message.invocation?.iss;
          return typeof iss === "string" ? iss : undefined;
        },
        sessionOpenAuth: { audience: TEST_AUDIENCE },
        acl: { mode: "enforce" },
      });
      const space = "did:key:z6Mk-acl-entity-identifiers-denied";

      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        sessions.open(
          space,
          { sessionId: "session:entity-identifiers-denied" },
          1,
          "entity-identifiers-denied",
          BOB,
        );

        const list = await server.listEntityIds({
          type: "entity-id.list",
          requestId: nextRequestId("acl-entity-identifiers-denied"),
          space,
          sessionId: "session:entity-identifiers-denied",
        });
        expect(list.error?.name).toBe("AuthorizationError");

        const lookup = await server.entityIdExists({
          type: "entity-id.exists",
          requestId: nextRequestId("acl-entity-exists-denied"),
          space,
          sessionId: "session:entity-identifiers-denied",
          id: `of:${space}`,
        });
        expect(lookup.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("rejects a direct write that would create or mutate ACL state", async () => {
      const server = createAclServer("memory://acl-direct-write", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-direct-write";
      try {
        await expect(
          server.writeDocument(space, "of:doc:direct", { direct: true }),
        ).rejects.toThrow("ACL");

        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        await expect(
          server.writeDocument(space, `of:${space}`, { [BOB]: "OWNER" }),
        ).rejects.toThrow("ACL");

        // Blob authorization is explicitly postponed: the direct path may still
        // update an ordinary document once the space has real ACL state.
        await server.writeDocument(space, "of:doc:existing", { direct: true });
      } finally {
        await server.close();
      }
    });

    it("rejects a direct write when the stored ACL state is malformed", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-direct-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-direct-invalid";
      try {
        const seedServer = createAclServer(store, { mode: "off" });
        try {
          await seedServer.writeDocument(space, `of:${space}`, {
            [ALICE]: "READ",
          });
        } finally {
          await seedServer.close();
        }

        const server = createAclServer(store, { mode: "enforce" });
        try {
          await expect(
            server.writeDocument(space, "of:ordinary", { blocked: true }),
          ).rejects.toThrow("invalid ACL state");
        } finally {
          await server.close();
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("fails closed on a malformed or ownerless stored ACL, in `observe` mode as well", async () => {
      for (
        const [label, value] of [
          ["malformed", { [ALICE]: "ADMIN" }],
          ["ownerless", { [ALICE]: "WRITE" }],
        ] as const
      ) {
        const directory = await Deno.makeTempDir({
          prefix: `memory-acl-${label}-`,
        });
        const store = toFileUrl(`${directory}/`);
        const space = `did:key:z6Mk-acl-${label}`;
        try {
          const seedServer = createAclServer(store, { mode: "off" });
          try {
            await seedServer.writeDocument(space, `of:${space}`, value);
          } finally {
            await seedServer.close();
          }

          for (const mode of ["observe", "enforce"] as const) {
            const server = createAclServer(store, { mode });
            try {
              const alice = await connect(server);
              const denied = await openSession(alice, space, ALICE);
              expect(denied.error?.name).toBe("AuthorizationError");
            } finally {
              await server.close();
            }
          }
        } finally {
          await Deno.remove(directory, { recursive: true });
        }
      }
    });

    it("fails closed on a retracted ACL instead of making the space public", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-deleted-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-deleted";
      try {
        const seedServer = createAclServer(store, { mode: "off" });
        try {
          await seedServer.writeDocument(space, `of:${space}`, {
            [ALICE]: "OWNER",
          });
          const alice = await connect(seedServer);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          const deleted = await transactOperation(
            alice,
            space,
            opened.ok.sessionId,
            { op: "delete", id: `of:${space}` },
            1,
          );
          expectExists(deleted.ok);
        } finally {
          await seedServer.close();
        }

        const server = createAclServer(store, { mode: "enforce" });
        try {
          const alice = await connect(server);
          const denied = await openSession(alice, space, ALICE);
          expect(denied.error?.name).toBe("AuthorizationError");
        } finally {
          await server.close();
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("refuses the space DID on a malformed or retracted ACL, which a service DID repairs, in `observe` mode as well", async () => {
      for (const label of ["malformed", "retracted"] as const) {
        for (const mode of ["observe", "enforce"] as const) {
          const directory = await Deno.makeTempDir({
            prefix: `memory-acl-repair-${label}-${mode}-`,
          });
          const store = toFileUrl(`${directory}/`);
          const space = `did:key:z6Mk-acl-repair-${label}`;
          try {
            const seedServer = createAclServer(store, { mode: "off" });
            try {
              if (label === "malformed") {
                await seedServer.writeDocument(space, `of:${space}`, {
                  [space]: "ADMIN",
                });
              } else {
                await seedServer.writeDocument(space, `of:${space}`, {
                  [space]: "OWNER",
                });
                const holder = await connect(seedServer);
                const opened = await openSession(holder, space, space);
                expectExists(opened.ok);
                expectExists(
                  (await transactOperation(
                    holder,
                    space,
                    opened.ok.sessionId,
                    { op: "delete", id: `of:${space}` },
                    1,
                  )).ok,
                );
              }
            } finally {
              await seedServer.close();
            }

            const server = createAclServer(store, {
              mode,
              serviceDids: [SERVICE],
            });
            try {
              const refused = await openSession(
                await connect(server),
                space,
                space,
              );
              expect(refused.error?.name, `${label} ${mode}`).toBe(
                "AuthorizationError",
              );

              const service = await connect(server);
              const serviceSession = await openSession(
                service,
                space,
                SERVICE,
              );
              expectExists(serviceSession.ok, `${label} ${mode}`);
              expectExists(
                (await transactSet(
                  service,
                  space,
                  serviceSession.ok.sessionId,
                  `of:${space}`,
                  { [space]: "OWNER" },
                  1,
                )).ok,
                `${label} ${mode}`,
              );
              expectExists(
                (await openSession(await connect(server), space, space)).ok,
                `${label} ${mode}`,
              );
            } finally {
              await server.close();
            }
          } finally {
            await Deno.remove(directory, { recursive: true });
          }
        }
      }
    });
  });

  describe("`observe` mode", () => {
    it("admits a stranger and counts the would-deny", async () => {
      const server = createAclServer("memory://acl-observe", {
        mode: "observe",
      });
      const space = "did:key:z6Mk-acl-space-8";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);

        const bobSession = await openSession(bob, space, BOB);
        expectExists(bobSession.ok, "observe mode must not deny");
        const write = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { from: "bob" },
          1,
        );
        expectExists(write.ok, "observe mode must not deny writes");
        expect(server.aclStats.wouldDeny).toBeGreaterThan(0);
      } finally {
        await server.close();
      }
    });

    it("returns `AuthorizationError` for an ordinary write to a fresh space until its genesis ACL lands", async () => {
      const server = createAclServer("memory://acl-observe-seed", {
        mode: "observe",
      });
      const space = "did:key:z6Mk-acl-space-9";
      const alice = await connect(server);
      try {
        const opened = await openSession(alice, space, ALICE);
        expectExists(opened.ok);
        const denied = await transactSet(
          alice,
          space,
          opened.ok.sessionId,
          "of:doc:alice",
          { value: true },
          1,
        );
        expect(denied.error?.name).toBe("AuthorizationError");

        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const reopened = await openSession(await connect(server), space, ALICE);
        expectExists(reopened.ok);
      } finally {
        await server.close();
      }
    });

    it("returns `AuthorizationError` for an ACL write by a principal lacking `OWNER`, a stranger or a space's own DID", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-observe-owner-",
      });
      const store = toFileUrl(`${directory}/`);
      const owned = "did:key:z6Mk-acl-observe-owned";
      const unclaimed = "did:key:z6Mk-acl-observe-unclaimed";
      try {
        const seedServer = createAclServer(store, { mode: "off" });
        try {
          const seeder = await connect(seedServer);
          const opened = await openSession(seeder, unclaimed, BOB);
          expectExists(opened.ok);
          expectExists(
            (await transactSet(
              seeder,
              unclaimed,
              opened.ok.sessionId,
              "of:doc:legacy",
              { legacy: true },
              1,
            )).ok,
          );
        } finally {
          await seedServer.close();
        }

        const server = createAclServer(store, { mode: "observe" });
        try {
          await initializeSpaceAcl(server, owned, { [ALICE]: "OWNER" });
          const bob = await connect(server);
          const bobSession = await openSession(bob, owned, BOB);
          expectExists(bobSession.ok, "observe mode admits the open");
          const takeover = await transactSet(
            bob,
            owned,
            bobSession.ok.sessionId,
            `of:${owned}`,
            { [BOB]: "OWNER" },
            1,
          );
          expect(takeover.error?.name).toBe("AuthorizationError");

          const holder = await connect(server);
          const holderSession = await openSession(holder, unclaimed, unclaimed);
          expectExists(holderSession.ok);
          const claim = await transactSet(
            holder,
            unclaimed,
            holderSession.ok.sessionId,
            `of:${unclaimed}`,
            { [unclaimed]: "OWNER" },
            1,
          );
          expect(claim.error?.name).toBe("AuthorizationError");
          expect(await server.readDocument(owned, `of:${owned}`)).toEqual({
            value: { [ALICE]: "OWNER" },
          });
          expect(await server.readDocument(unclaimed, `of:${unclaimed}`))
            .toBeNull();
        } finally {
          await server.close();
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("admits the space DID's access beyond its space's ACL once genesis lands, and counts each would-deny", async () => {
      const server = createAclServer(
        "memory://acl-observe-space-after-genesis",
        {
          mode: "observe",
        },
      );
      const space = "did:key:z6Mk-acl-observe-space-after-genesis";
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        expect(server.aclStats.wouldDeny, "genesis is within its grant").toBe(
          0,
        );

        const holder = await connect(server);
        const opened = await openSession(holder, space, space);
        expectExists(opened.ok);
        const afterOpen = server.aclStats.wouldDeny;
        expect(afterOpen).toBeGreaterThan(0);

        const write = await transactSet(
          holder,
          space,
          opened.ok.sessionId,
          "of:doc:holder",
          { holder: true },
          1,
        );
        expectExists(write.ok);
        expect(server.aclStats.wouldDeny).toBeGreaterThan(afterOpen);
        expect(server.aclStats.denied).toBe(0);
      } finally {
        await server.close();
      }
    });
  });

  describe("`off` mode", () => {
    it("seeds no commit and gates nothing", async () => {
      const server = createAclServer("memory://acl-off", { mode: "off" });
      const space = "did:key:z6Mk-acl-space-10";
      const alice = await connect(server);
      const bob = await connect(server);
      try {
        const opened = await openSession(alice, space, ALICE);
        expectExists(opened.ok);
        expect(opened.ok.serverSeq, "off mode must not seed a commit").toBe(0);

        const bobSession = await openSession(bob, space, BOB);
        expectExists(bobSession.ok);
        const write = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { from: "bob" },
          1,
        );
        expectExists(write.ok);
      } finally {
        await server.close();
      }
    });
  });

  describe("`off` mode, for a declared space kind", () => {
    it("returns an `AuthorizationError` for a kind on a first commit not made by the space's own key", async () => {
      const server = createAclServer("memory://space-kind-off", {
        mode: "off",
      });
      const space = "did:key:z6Mk-space-kind-off";
      try {
        const bob = await connect(server);
        const opened = await openSession(bob, space, BOB, {
          spaceKind: "fabrichat-room",
        });
        expectExists(opened.ok);
        await bob.connection.receive(encodeMemoryBoundary({
          type: "transact",
          requestId: nextRequestId("kind-off"),
          space,
          sessionId: opened.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            spaceKind: "fabrichat-room",
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: { [BOB]: "OWNER" } },
            }],
          },
        }));
        expect(nextResponse(bob.messages).error?.message).toBe(
          "A space kind requires space-key ACL genesis",
        );
        expect(readSpaceKind(await server.engineForSpace(space)))
          .toBeUndefined();
      } finally {
        await server.close();
      }
    });
  });

  describe("no `acl` option", () => {
    it("opens a new space without seeding a commit, as `off` mode does", async () => {
      const server = createAclServer("memory://acl-default");
      const space = "did:key:z6Mk-acl-space-11";
      const bob = await connect(server);
      try {
        const opened = await openSession(bob, space, BOB);
        expectExists(opened.ok);
        expect(opened.ok.serverSeq).toBe(0);
      } finally {
        await server.close();
      }
    });
  });

  describe("the delegated READ binding (OW31)", () => {
    // OW31 (WRITE ruled 2026-08-18, READ ruled 2026-08-19): the delegated READ
    // binding. A session opened `actingAs: "space-owner"` by a DELEGATING-class
    // principal has its READ-class decisions resolved as the space's ACL OWNER
    // (the server dereferences the ACL — the ruled service-identity ACL read);
    // WRITE/OWNER requirements keep resolving against the ENVELOPE, so the
    // binding grants no write path; a delegating principal is NOT a service
    // principal and cannot initialize a genesis.

    describe("`enforce` mode", () => {
      it("resolves no acting user for a self-owned space declaring a kind, and the space itself for one declaring none", async () => {
        const server = createAclServer("memory://acl-ow31-self-owned-kind", {
          mode: "enforce",
          delegatingDids: [SERVICE],
        });
        // A self-owned space: its own DID is its one owner, as a profile
        // space's is (docs/specs/profile-delegation.md), or a home space's.
        const createSelfOwned = async (space: string, spaceKind?: string) => {
          const authority = await connect(server);
          const opened = await openSession(
            authority,
            space,
            space,
            spaceKind === undefined ? {} : { spaceKind },
          );
          expectExists(opened.ok);
          await authority.connection.receive(encodeMemoryBoundary({
            type: "transact",
            requestId: nextRequestId("self-owned-genesis"),
            space,
            sessionId: opened.ok.sessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              ...(spaceKind === undefined ? {} : { spaceKind }),
              operations: [{
                op: "set" as const,
                id: `of:${space}`,
                value: { value: { [space]: "OWNER" } },
              }],
            },
          }));
          expect(nextResponse(authority.messages).error).toBeUndefined();
        };
        const profile = "did:key:z6Mk-acl-ow31-profile-space";
        const home = "did:key:z6Mk-acl-ow31-home-space";
        try {
          await createSelfOwned(profile, "profile");
          await createSelfOwned(home);
          // The binding resolves nothing for the kinded space: its DID is no
          // user to act as, so the envelope's own capability applies, and
          // the serving identity holds none.
          const kinded = await openSession(
            await connect(server),
            profile,
            SERVICE,
            {
              actingAs: "space-owner",
            },
          );
          expect(kinded.error?.name).toBe("AuthorizationError");
          // The unkinded self-owned space is a home: the binding resolves
          // its DID, and the open is admitted.
          const unkinded = await openSession(
            await connect(server),
            home,
            SERVICE,
            {
              actingAs: "space-owner",
            },
          );
          expectExists(unkinded.ok, unkinded.error?.message);
        } finally {
          await server.close();
        }
      });

      it("admits a delegating principal acting as space-owner to read an owner-only space, and refuses its writes and ACL-document writes", async () => {
        const server = createAclServer("memory://acl-ow31-binding", {
          mode: "enforce",
          delegatingDids: [SERVICE],
        });
        const space = "did:key:z6Mk-acl-ow31-space-1";
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const plainHarness = await connect(server);
        const service = await connect(server);
        try {
          // WITHOUT the binding: the blanket is gone — the serving identity
          // lacks READ on an owner-only space. (Fresh connection: a denied
          // open still consumes the connection's one challenge.)
          const plain = await openSession(plainHarness, space, SERVICE);
          expectExists(plain.error, "envelope-only open must be denied");
          expect(plain.error?.name).toBe("AuthorizationError");

          // WITH the binding: session.open runs under the acting user (the
          // owner) and is admitted; queries read as the owner.
          const bound = await openSession(service, space, SERVICE, {
            actingAs: "space-owner",
          });
          expectExists(bound.ok, bound.error?.message);
          const read = await graphQuery(
            service,
            space,
            bound.ok.sessionId,
            "of:x",
          );
          expectExists(read.ok, read.error?.message);

          // WRITE-class requirements resolve against the ENVELOPE: the
          // serving identity cannot write into a user's space over the
          // session plane (the ruled write posture — served writes ride the
          // wave's delegated carriage instead).
          const write = await transactSet(
            service,
            space,
            bound.ok.sessionId,
            "of:ow31-session-write",
            { denied: true },
            1,
          );
          expectExists(write.error, "session-plane write must be refused");
          expect(write.error?.name).toBe("AuthorizationError");

          // ACL-doc writes need OWNER — envelope again: refused.
          const aclWrite = await transactSet(
            service,
            space,
            bound.ok.sessionId,
            `of:${space}`,
            { [SERVICE]: "OWNER" },
            2,
          );
          expectExists(aclWrite.error, "ACL mutation must be refused");
        } finally {
          await server.close();
        }
      });

      it("returns `AuthorizationError` naming the delegating class for an `actingAs` marker from a non-delegating principal", async () => {
        const server = createAclServer("memory://acl-ow31-nondelegating", {
          mode: "enforce",
          delegatingDids: [SERVICE],
        });
        const space = "did:key:z6Mk-acl-ow31-space-2";
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          "*": "WRITE",
        });
        const bob = await connect(server);
        try {
          // Even on a space where BOB holds "*" WRITE on his own: the MARKER
          // is an admission-validity claim only a delegating principal may
          // make.
          const refused = await openSession(bob, space, BOB, {
            actingAs: "space-owner",
          });
          expectExists(
            refused.error,
            "non-delegating actingAs must be refused",
          );
          expect(refused.error.name).toBe("AuthorizationError");
          expect(refused.error.message).toContain("delegating");
        } finally {
          await server.close();
        }
      });

      it("refuses a fresh space's genesis ACL from a delegating principal that is not a service DID", async () => {
        const server = createAclServer("memory://acl-ow31-genesis", {
          mode: "enforce",
          delegatingDids: [SERVICE],
        });
        const space = "did:key:z6Mk-acl-ow31-space-3";
        const service = await connect(server);
        try {
          // Fresh space, actingAs resolves NO binding (no ACL): the envelope's
          // own fresh-space READ floor admits the open.
          const opened = await openSession(service, space, SERVICE, {
            actingAs: "space-owner",
          });
          expectExists(opened.ok, opened.error?.message);
          expect(opened.ok.serverSeq).toBe(0);
          // The genesis ACL write is refused: only the space identity or an
          // OWNER-class service DID may initialize (the delegating class is
          // deliberately NOT one — verification-coverage.md OW31's guard
          // against creep).
          const genesis = await transactSet(
            service,
            space,
            opened.ok.sessionId,
            `of:${space}`,
            { [SERVICE]: "OWNER" },
            1,
          );
          expectExists(genesis.error, "delegating genesis must be refused");
          expect(genesis.error.message).toContain("initialize");
        } finally {
          await server.close();
        }
      });

      it("revokes the delegating session when an ACL change removes the bound owner", async () => {
        const server = createAclServer("memory://acl-ow31-revoke", {
          mode: "enforce",
          delegatingDids: [SERVICE],
        });
        const space = "did:key:z6Mk-acl-ow31-space-4";
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const service = await connect(server);
        const alice = await connect(server);
        try {
          const bound = await openSession(service, space, SERVICE, {
            actingAs: "space-owner",
          });
          expectExists(bound.ok, bound.error?.message);

          // ALICE transfers ownership wholly to BOB: the session bound to
          // acting-as-ALICE loses READ and is revoked; the serving plane's
          // next mount re-resolves the new owner.
          const aliceSession = await openSession(alice, space, ALICE);
          expectExists(aliceSession.ok);
          const transferred = await transactSet(
            alice,
            space,
            aliceSession.ok.sessionId,
            `of:${space}`,
            { [BOB]: "OWNER" },
            1,
          );
          expectExists(transferred.ok, transferred.error?.message);

          // The bound session was revoked in place: the service connection
          // received the terminal session/revoked for it (the registry entry
          // is gone; the serving plane's next mount re-resolves the owner).
          const revoked = service.messages.find((message) =>
            message.type === "session/revoked"
          );
          expectExists(revoked, "the bound session must be revoked");
        } finally {
          await server.close();
        }
      });

      it("revokes the bound session on an ownership transfer even when the stale acting principal retains `READ`", async () => {
        const server = createAclServer("memory://acl-ow31-rebind", {
          mode: "enforce",
          delegatingDids: [SERVICE],
        });
        // A SELF-OWNED (home-shaped) space: the binding resolves the space
        // DID itself, and the transfer below leaves that DID a `READ` grant —
        // the stale-binding hazard's worst case (Codex P1 review finding on
        // #6156).
        const space = "did:key:z6Mk-acl-ow31-space-7";
        await initializeSpaceAcl(server, space, { [space]: "OWNER" });
        const service = await connect(server);
        const authority = await connect(server);
        try {
          const bound = await openSession(service, space, SERVICE, {
            actingAs: "space-owner",
          });
          expectExists(bound.ok, bound.error?.message);

          // The space identity transfers ownership to BOB and keeps `READ`.
          // The bound session's stored acting principal (the space DID) can
          // still read, but it is no longer what the binding WOULD resolve,
          // so the session must be revoked and the next mount re-binds the
          // new owner.
          const spaceSession = await openSession(authority, space, space);
          expectExists(spaceSession.ok);
          const transferred = await transactSet(
            authority,
            space,
            spaceSession.ok.sessionId,
            `of:${space}`,
            { [BOB]: "OWNER", [space]: "READ" },
            1,
          );
          expectExists(transferred.ok, transferred.error?.message);

          const revoked = service.messages.find((message) =>
            message.type === "session/revoked"
          );
          expectExists(
            revoked,
            "an ownership transfer must revoke the stale binding",
          );
        } finally {
          await server.close();
        }
      });

      it("returns `ProtocolError` for an unknown `actingAs` value, and binds a multi-owner ACL to its lexicographically first concrete owner", async () => {
        const server = createAclServer("memory://acl-ow31-marker-shape", {
          mode: "enforce",
          delegatingDids: [SERVICE],
        });
        const space = "did:key:z6Mk-acl-ow31-space-8";
        // TWO concrete owners, no self-entry, no wildcard: the binding must
        // resolve deterministically (sorted-first — ALICE before CAROL) for
        // the session to read at all.
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [CAROL]: "OWNER",
        });
        const unknown = await connect(server);
        const bound = await connect(server);
        try {
          const refused = await openSession(unknown, space, SERVICE, {
            actingAs: "space-emperor" as never,
          });
          expectExists(refused.error, "unknown actingAs value must be refused");
          expect(refused.error?.name).toBe("ProtocolError");

          const opened = await openSession(bound, space, SERVICE, {
            actingAs: "space-owner",
          });
          expectExists(opened.ok, opened.error?.message);
          const read = await graphQuery(
            bound,
            space,
            opened.ok.sessionId,
            "of:x",
          );
          expectExists(read.ok, read.error?.message);

          // The DISCRIMINATING half (delta review D4 on #6156): remove ALICE
          // — the lexicographically FIRST owner — from the ACL. If the
          // binding had resolved CAROL, the new resolution (CAROL) would
          // still match and the session would survive; because it resolved
          // ALICE, the owner-resolution revocation branch fires.
          const carol = await connect(server);
          const carolSession = await openSession(carol, space, CAROL);
          expectExists(carolSession.ok);
          const rewritten = await transactSet(
            carol,
            space,
            carolSession.ok.sessionId,
            `of:${space}`,
            { [CAROL]: "OWNER" },
            1,
          );
          expectExists(rewritten.ok, rewritten.error?.message);
          const revoked = bound.messages.find((message) =>
            message.type === "session/revoked"
          );
          expectExists(
            revoked,
            "removing the first-sorted owner must revoke the binding — the " +
              "binding was ALICE, not CAROL",
          );
        } finally {
          await server.close();
        }
      });

      it("stores no binding for an `OWNER`-class service envelope, so an ownership transfer does not revoke it", async () => {
        // The F1 operator combination: the process identity in BOTH
        // MEMORY_SERVICE_DIDS (OWNER-class, verbatim) and the delegating
        // list. The marker is admitted, but no binding is stored — the
        // session's authority is the explicit operator grant, so the
        // owner-resolution revocation branch (and its writerSessionId
        // carve-out skip) never applies to it.
        const server = createAclServer("memory://acl-ow31-ownerclass", {
          mode: "enforce",
          serviceDids: [SERVICE],
          delegatingDids: [SERVICE],
        });
        const space = "did:key:z6Mk-acl-ow31-space-9";
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const service = await connect(server);
        const alice = await connect(server);
        try {
          const opened = await openSession(service, space, SERVICE, {
            actingAs: "space-owner",
          });
          expectExists(opened.ok, opened.error?.message);

          const aliceSession = await openSession(alice, space, ALICE);
          expectExists(aliceSession.ok);
          const transferred = await transactSet(
            alice,
            space,
            aliceSession.ok.sessionId,
            `of:${space}`,
            { [BOB]: "OWNER" },
            1,
          );
          expectExists(transferred.ok, transferred.error?.message);

          // No binding was stored, so the ownership transfer revokes nothing:
          // the OWNER-class grant still reads.
          const revoked = service.messages.find((message) =>
            message.type === "session/revoked"
          );
          expect(revoked, "OWNER-class session must survive").toBeUndefined();
          const read = await graphQuery(
            service,
            space,
            opened.ok.sessionId,
            "of:x",
          );
          expectExists(read.ok, read.error?.message);
        } finally {
          await server.close();
        }
      });

      describe("for a principal `isDelegatingPeer` names", () => {
        it("refuses the bound session's reads with `SessionRevokedError` once `isDelegatingPeer` stops naming its principal", async () => {
          const peers = new Set([PEER]);
          const server = createAclServer("memory://acl-ow31-peer-read", {
            mode: "enforce",
            isDelegatingPeer: (principal) => peers.has(principal),
          });
          const space = "did:key:z6Mk-acl-ow31-peer-space-1";
          await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
          const peer = await connect(server);
          try {
            const bound = await openSession(peer, space, PEER, {
              actingAs: "space-owner",
            });
            expectExists(bound.ok, bound.error?.message);
            const listed = await graphQuery(
              peer,
              space,
              bound.ok.sessionId,
              "of:x",
            );
            expectExists(listed.ok, listed.error?.message);

            peers.delete(PEER);
            const unlisted = await graphQuery(
              peer,
              space,
              bound.ok.sessionId,
              "of:x",
            );

            expect(unlisted.ok).toBeUndefined();
            expect(unlisted.error?.name).toBe("SessionRevokedError");
          } finally {
            await server.close();
          }
        });

        it("revokes the bound session instead of sending its watch's next frame once `isDelegatingPeer` stops naming its principal", async () => {
          const peers = new Set([PEER]);
          const server = createAclServer("memory://acl-ow31-peer-watch", {
            mode: "enforce",
            isDelegatingPeer: (principal) => peers.has(principal),
          });
          const space = "did:key:z6Mk-acl-ow31-peer-space-2";
          await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
          const peer = await connect(server);
          try {
            const bound = await openSession(peer, space, PEER, {
              actingAs: "space-owner",
            });
            expectExists(bound.ok, bound.error?.message);
            const watchedId = "of:doc:peer-watch";
            await peer.connection.receive(encodeMemoryBoundary({
              type: "session.watch.set",
              requestId: nextRequestId("peer-watch"),
              space,
              sessionId: bound.ok.sessionId,
              watches: [{
                id: "doc",
                kind: "graph",
                query: {
                  roots: [{
                    id: watchedId,
                    selector: { path: [], schema: false },
                  }],
                },
              }],
            }));
            expectExists(assertResponse(shiftMessage(peer.messages)).ok);

            peers.delete(PEER);
            await server.writeDocument(space, watchedId, { changed: true });
            await peer.connection.refreshDirty(space);

            expect(peer.messages).toEqual([{
              type: "session/revoked",
              space,
              sessionId: bound.ok.sessionId,
              reason: "unauthorized",
            }]);
          } finally {
            await server.close();
          }
        });
      });
    });

    describe("`observe` mode", () => {
      it("admits a bound session's envelope write and counts it as a would-deny", async () => {
        const server = createAclServer("memory://acl-ow31-observe", {
          mode: "observe",
          delegatingDids: [SERVICE],
        });
        const space = "did:key:z6Mk-acl-ow31-space-5";
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const service = await connect(server);
        try {
          const bound = await openSession(service, space, SERVICE, {
            actingAs: "space-owner",
          });
          expectExists(bound.ok, bound.error?.message);
          const before = server.aclStats.wouldDeny;
          const write = await transactSet(
            service,
            space,
            bound.ok.sessionId,
            "of:ow31-observe-write",
            { observed: true },
            1,
          );
          // Observe mode allows the write but counts it: a non-zero
          // process-identity write would-deny names a residual session-plane
          // write to re-route (verification-coverage.md OW31's canary).
          expectExists(write.ok, write.error?.message);
          expect(server.aclStats.wouldDeny).toBe(before + 1);
        } finally {
          await server.close();
        }
      });
    });

    describe("`off` mode", () => {
      it("admits an open carrying the `actingAs` marker, which has no effect", async () => {
        const server = createAclServer("memory://acl-ow31-off", {
          mode: "off",
        });
        const space = "did:key:z6Mk-acl-ow31-space-6";
        const bob = await connect(server);
        try {
          const opened = await openSession(bob, space, BOB, {
            actingAs: "space-owner",
          });
          expectExists(opened.ok, opened.error?.message);
        } finally {
          await server.close();
        }
      });
    });
  });

  describe("foreignWriteAuthorityFor()", () => {
    it("refuses every principal, the space's own DID included, a space with no store, and creates none", async () => {
      const server = createAclServer("memory://foreign-write-creation", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-foreign-write-creation";
      try {
        for (const principal of [space, ALICE]) {
          expect(await server.foreignWriteAuthorityFor(space, principal))
            .toEqual({
              granted: false,
              reason: `no space has the DID ${space} — a space exists once ` +
                "its genesis ACL commit lands (protocol.md §2b)",
            });
        }
      } finally {
        await server.close();
      }
    });

    it("returns a grant to the space's own DID only when its space's ACL grants it `WRITE`", async () => {
      const server = createAclServer("memory://foreign-write-acl", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-foreign-write-acl";
      const home = "did:key:z6Mk-foreign-write-home";
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [space]: "READ",
        });
        expect(await server.foreignWriteAuthorityFor(space, space)).toEqual({
          granted: false,
          reason: `the ACL of ${space} grants ${space} READ (WRITE required)`,
        });
        expect(await server.foreignWriteAuthorityFor(space, ALICE)).toEqual({
          granted: true,
        });

        await initializeSpaceAcl(server, home, { [home]: "OWNER" });
        expect(await server.foreignWriteAuthorityFor(home, home)).toEqual({
          granted: true,
        });
      } finally {
        await server.close();
      }
    });
  });

  describe("foreignReadAuthorityFor()", () => {
    it("refuses every principal a space with no store, and creates none", async () => {
      const server = createAclServer("memory://foreign-read-creation", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-foreign-read-creation";
      try {
        for (const principal of [space, ALICE]) {
          expect(await server.foreignReadAuthorityFor(space, principal))
            .toEqual({
              granted: false,
              reason: `no space has the DID ${space} — a space exists once ` +
                "its genesis ACL commit lands (protocol.md §2)",
            });
        }
      } finally {
        await server.close();
      }
    });

    it("refuses a read with no acting principal", async () => {
      const server = createAclServer("memory://foreign-read-no-actor", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-foreign-read-no-actor";
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        expect(await server.foreignReadAuthorityFor(space, undefined))
          .toEqual({
            granted: false,
            reason: "no acting principal — a foreign scoped read is " +
              "admitted only under the carried actor's own grant " +
              "(protocol.md §2)",
          });
      } finally {
        await server.close();
      }
    });

    it("returns a grant to a principal its space's ACL grants `READ` or more, in every ACL mode", async () => {
      // The grant is the serving plane's own rule, so `off` decides nothing
      // here: a stranger is refused on a server whose client plane enforces
      // no list at all.
      for (const mode of ["off", "enforce"] as const) {
        const server = createAclServer(`memory://foreign-read-acl-${mode}`, {
          mode,
        });
        const space = `did:key:z6Mk-foreign-read-acl-${mode}`;
        try {
          await initializeSpaceAcl(server, space, {
            [ALICE]: "OWNER",
            [BOB]: "READ",
          });
          expect(await server.foreignReadAuthorityFor(space, ALICE)).toEqual({
            granted: true,
          });
          expect(await server.foreignReadAuthorityFor(space, BOB)).toEqual({
            granted: true,
          });
          expect(await server.foreignReadAuthorityFor(space, CAROL)).toEqual({
            granted: false,
            reason: `the ACL of ${space} grants ${CAROL} nothing ` +
              "(READ required)",
          });
        } finally {
          await server.close();
        }
      }
    });

    it("refuses every principal a space whose ACL is missing or retracted", async () => {
      const server = createAclServer("memory://foreign-read-no-acl", {
        mode: "off",
      });
      const space = "did:key:z6Mk-foreign-read-no-acl";
      try {
        // A populated space with no list: the client path's compat arm
        // admits authenticated principals, the serving plane does not.
        const writer = await connect(server);
        const opened = await openSession(writer, space, ALICE);
        expectExists(opened.ok);
        expectExists(
          (await transactSet(
            writer,
            space,
            opened.ok.sessionId,
            "of:note",
            { text: "hi" },
            1,
          )).ok,
        );
        expect(await server.foreignReadAuthorityFor(space, ALICE)).toEqual({
          granted: false,
          reason: `${space} exists with no ACL document — the serving ` +
            "plane fails closed (protocol.md §2's interim; the client " +
            "path's legacy compat arm is a rollout accommodation, not a " +
            "grant)",
        });
      } finally {
        await server.close();
      }
    });
  });

  describe("checkServedAclChange() and commitServedAclChange()", () => {
    // Each case serves a change of the access list of `space`, which alice
    // owns and bob may write, made by a run delivering an event on a stream
    // of `home`. The change functions here apply no check of their own, so
    // what refuses a change is the server's.

    const space = "did:key:z6Mk-served-acl-space";
    const home = "did:key:z6Mk-served-acl-home";
    const sidecarId = "of:stream-events:served-acl";

    /**
     * Returns a server in `mode` holding `space`'s list, and an entry for each
     * of `fired`'s events on `home`'s stream, each fired by its user.
     */
    const servedAclServer = async (
      label: string,
      mode: "off" | "enforce",
      fired: Record<string, string>,
      store: URL | string = `memory://served-acl-${label}`,
    ): Promise<Server> => {
      const server = createAclServer(store, { mode });
      await initializeSpaceAcl(server, space, {
        [ALICE]: "OWNER",
        [BOB]: "WRITE",
      });
      await initializeSpaceAcl(server, home, { [home]: "OWNER" });
      await server.writeDocument(home, sidecarId, {
        entries: Object.entries(fired).map(([eventId, user]) => ({
          eventId,
          stream: { id: "of:served-acl-stream", path: [] },
          firedAt: { user, session: `${user}-session` },
        })),
      });
      return server;
    };

    /** A change made as `actor`, for its event `eventId`, adding `entry`. */
    const served = (
      actor: string,
      eventId: string,
      entry: Record<string, "READ" | "WRITE" | "OWNER">,
    ) => ({
      space,
      actingPrincipal: actor,
      actingSession: `${actor}-session`,
      capabilityRef: `event-consequence:${eventId}`,
      sourceEvent: { space: home, sidecarId, eventId },
      change: (stored: unknown) =>
        ({ ...(stored as Record<string, string>), ...entry }) as never,
    });

    /** The envelope the serving loop's sink commits under. */
    const envelope = (localSeq: number) => ({
      sessionId: "served-acl-holder",
      localSeq,
    });

    it("commits an `OWNER`'s change as an authored commit of the list alone, under the delegated carriage", async () => {
      const server = await servedAclServer("owner", "enforce", { e1: ALICE });
      try {
        const verdict = await server.commitServedAclChange({
          ...served(ALICE, "e1", { [CAROL]: "WRITE" }),
          ...envelope(1),
        });

        expect(verdict).toEqual({ admitted: true, seq: 2 });
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER", [BOB]: "WRITE", [CAROL]: "WRITE" });
        const engine = await server.engineForSpace(space);
        expect(
          engine.database.prepare(
            `SELECT class, session_id, acting_principal, acting_session, ` +
              `capability_ref FROM "commit" WHERE seq = 2`,
          ).get(),
        ).toEqual({
          class: "authored",
          session_id: "served-acl-holder",
          acting_principal: ALICE,
          acting_session: `${ALICE}-session`,
          capability_ref: "event-consequence:e1",
        });
        expect(
          engine.database.prepare(
            `SELECT id FROM revision WHERE commit_seq = 2`,
          ).all(),
        ).toEqual([{ id: `of:${space}` }]);
      } finally {
        await server.close();
      }
    });

    it("retires, in the transaction of the change, the invitations of an issuer the change leaves without `OWNER`", async () => {
      const server = await servedAclServer("retire", "enforce", {
        e1: ALICE,
        e2: ALICE,
        e3: ALICE,
      });
      try {
        await server.commitServedAclChange({
          ...served(ALICE, "e1", { [BOB]: "OWNER" }),
          ...envelope(1),
        });
        const engine = await server.engineForSpace(space);
        inviteAs(engine, space, BOB);
        const invitations = () =>
          engine.database.prepare("SELECT issuedBy FROM space_invites").all();
        const demotion = {
          ...served(ALICE, "e2", { [BOB]: "WRITE" }),
          ...envelope(2),
        };
        expect(invitations()).toEqual([{ issuedBy: BOB }]);

        // Where the retirement cannot be written, the list does not change.
        engine.database.exec(
          "CREATE TRIGGER retirement_fails BEFORE DELETE ON space_invites " +
            "BEGIN SELECT RAISE(ABORT, 'the retirement cannot be written'); END;",
        );
        await expect(server.commitServedAclChange(demotion)).rejects.toThrow(
          "the retirement cannot be written",
        );
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER", [BOB]: "OWNER" });
        expect(invitations()).toEqual([{ issuedBy: BOB }]);
        engine.database.exec("DROP TRIGGER retirement_fails");

        // A change that takes `OWNER` from no one retires nothing.
        await server.commitServedAclChange({
          ...served(ALICE, "e3", { [CAROL]: "READ" }),
          ...envelope(2),
        });
        expect(invitations()).toEqual([{ issuedBy: BOB }]);

        // The retirement is told of, as the change itself is.
        const told: string[] = [];
        const unwatch = server.watchAdmittedCommits((notice) => {
          if (notice.space !== space) return;
          for (const { id } of notice.writes) told.push(id);
        });
        expect(
          await server.commitServedAclChange({ ...demotion, ...envelope(3) }),
        ).toMatchObject({ admitted: true });
        unwatch();
        expect(told.sort()).toEqual(
          [SPACE_INVITES_REVISION_DOC_ID, `of:${space}`].sort(),
        );
        expect(invitations()).toEqual([]);
        expect(
          (await server.readDocument(space, SPACE_INVITES_REVISION_DOC_ID))
            ?.value,
        ).toEqual({ revision: 2 });
      } finally {
        await server.close();
      }
    });

    it("refuses a `WRITE` member's change, as a transact of the same list from that member is refused", async () => {
      const server = await servedAclServer("write-member", "enforce", {
        e1: BOB,
      });
      try {
        const refusal = {
          refused: `Principal ${BOB} lacks OWNER on space ${space}`,
        };
        const change = served(BOB, "e1", { [BOB]: "OWNER" });

        expect(await server.checkServedAclChange(change)).toEqual(refusal);
        expect(
          await server.commitServedAclChange({ ...change, ...envelope(1) }),
        ).toEqual(refusal);
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER", [BOB]: "WRITE" });
      } finally {
        await server.close();
      }
    });

    it("refuses an `OWNER`'s change to a deleted space, in `off` mode too", async () => {
      for (const mode of ["off", "enforce"] as const) {
        const directory = await Deno.makeTempDir({
          prefix: `memory-served-acl-deleted-${mode}-`,
        });
        const store = toFileUrl(`${directory}/`);
        const server = await servedAclServer(
          "deleted",
          mode,
          { e1: ALICE },
          store,
        );
        try {
          const seq = await deleteElsewhere(store, space, ALICE);
          const refusal = {
            refused: `Space ${space} is deleted`,
            deleted: true,
          };
          const change = served(ALICE, "e1", { [CAROL]: "WRITE" });

          expect(await server.checkServedAclChange(change)).toEqual(refusal);
          expect(
            await server.commitServedAclChange({ ...change, ...envelope(1) }),
          ).toEqual(refusal);
          const engine = await server.engineForSpace(space);
          expect(Engine.serverSeq(engine)).toBe(seq);
        } finally {
          await server.close();
          await Deno.remove(directory, { recursive: true });
        }
      }
    });

    it("admits a member's removal of its own entry and nothing else", async () => {
      const server = await servedAclServer("self-removal", "enforce", {
        e1: BOB,
      });
      try {
        const change = {
          ...served(BOB, "e1", {}),
          change: () => ({ [ALICE]: "OWNER" as const }),
        };

        expect(
          await server.commitServedAclChange({ ...change, ...envelope(1) }),
        ).toEqual({ admitted: true, seq: 2 });
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER" });
      } finally {
        await server.close();
      }
    });

    it("refuses a change leaving no concrete `OWNER`, and whatever the change itself throws", async () => {
      const server = await servedAclServer("shape", "enforce", { e1: ALICE });
      try {
        expect(
          await server.checkServedAclChange({
            ...served(ALICE, "e1", {}),
            change: () => ({ "*": "OWNER" as const }),
          }),
        ).toEqual({
          refused: "ACL must be valid and retain at least one concrete OWNER",
        });
        expect(
          await server.checkServedAclChange({
            ...served(ALICE, "e1", {}),
            change: () => {
              throw new Error("the change refuses");
            },
          }),
        ).toEqual({ refused: "the change refuses" });
      } finally {
        await server.close();
      }
    });

    it("refuses a change to a space with no list, which only its own DID may create", async () => {
      const server = await servedAclServer("genesis", "enforce", { e1: ALICE });
      const fresh = "did:key:z6Mk-served-acl-fresh";
      try {
        expect(
          await server.checkServedAclChange({
            ...served(ALICE, "e1", {}),
            space: fresh,
            change: () => ({ [ALICE]: "OWNER" as const }),
          }),
        ).toEqual({
          refused:
            `Only the space identity or a service DID may initialize ${fresh}`,
        });
      } finally {
        await server.close();
      }
    });

    it("refuses a grant naming an event the carried actor did not fire, or naming another event than the one delivered", async () => {
      const server = await servedAclServer("grant", "enforce", {
        e1: BOB,
        e2: ALICE,
      });
      try {
        expect(
          await server.checkServedAclChange(
            served(ALICE, "e1", { [CAROL]: "READ" }),
          ),
        ).toEqual({
          refused: `The event e1 was not fired by ${ALICE}, the actor the ` +
            "change is made as.",
        });
        expect(
          await server.checkServedAclChange({
            ...served(ALICE, "e2", { [CAROL]: "READ" }),
            capabilityRef: "event-consequence:e1",
          }),
        ).toEqual({
          refused: "The grant event-consequence:e1 does not name the event " +
            "e2 the run delivers.",
        });
        expect(
          await server.checkServedAclChange(
            served(ALICE, "e2", { [CAROL]: "READ" }),
          ),
        ).toEqual({ admitted: true });
      } finally {
        await server.close();
      }
    });

    it("returns admission from the check and commits nothing, and commits nothing for a change leaving the list as it is", async () => {
      const server = await servedAclServer("no-op", "enforce", { e1: ALICE });
      try {
        const engine = await server.engineForSpace(space);
        const seqBefore = engine.database.prepare(
          `SELECT MAX(seq) AS seq FROM "commit"`,
        ).get();

        expect(
          await server.checkServedAclChange(
            served(ALICE, "e1", { [CAROL]: "READ" }),
          ),
        ).toEqual({ admitted: true });
        expect(
          await server.commitServedAclChange({
            ...served(ALICE, "e1", { [BOB]: "WRITE" }),
            ...envelope(1),
          }),
        ).toEqual({ admitted: true });
        expect(
          engine.database.prepare(`SELECT MAX(seq) AS seq FROM "commit"`)
            .get(),
        ).toEqual(seqBefore);
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER", [BOB]: "WRITE" });
      } finally {
        await server.close();
      }
    });

    it("writes the changed list over no write another connection makes between its read and its commit", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-served-foreign-",
      });
      const store = toFileUrl(`${directory}/`);
      const server = await servedAclServer(
        "foreign",
        "enforce",
        { e1: ALICE },
        store,
      );
      const other = await Engine.open({
        url: resolveSpaceStoreUrl(store, space as `did:${string}:${string}`),
      });
      // The other connection does not wait for the store: whether it is open
      // to another writer at that moment is what the test observes.
      other.database.exec("PRAGMA busy_timeout = 0");
      const revokeBob = () => {
        const { [BOB]: _bob, ...rest } = Engine.read(other, {
          id: `of:${space}`,
        })?.value as Record<string, string>;
        Engine.applyCommit(other, {
          sessionId: "another-connection",
          space,
          commitClass: "system",
          commit: {
            localSeq: Engine.serverSeq(other) + 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: rest },
            }],
          },
        });
      };
      try {
        let between: "landed" | Error | undefined;
        const verdict = await server.commitServedAclChange({
          ...served(ALICE, "e1", { [CAROL]: "WRITE" }),
          // Runs between the server's read of the list and its write of the
          // changed one: another connection revokes Bob there.
          change: (stored) => {
            try {
              revokeBob();
              between = "landed";
            } catch (error) {
              between = error as Error;
            }
            return {
              ...(stored as Record<string, string>),
              [CAROL]: "WRITE",
            } as never;
          },
          ...envelope(1),
        });
        const list = (await server.readDocument(space, `of:${space}`))?.value;
        if (between === "landed") {
          expect(list, "a revocation that landed is never written over")
            .not.toHaveProperty(BOB);
        }
        expect(
          between,
          "the store is closed to another writer while the list is read and written",
        ).toBeInstanceOf(Error);
        expect(verdict).toEqual({ admitted: true, seq: 2 });
        expect(list).toEqual({
          [ALICE]: "OWNER",
          [BOB]: "WRITE",
          [CAROL]: "WRITE",
        });

        // Made once the commit is through, the revocation lands on the list
        // the change left, and the list holds both.
        revokeBob();
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER", [CAROL]: "WRITE" });
      } finally {
        Engine.close(other);
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("admits a `WRITE` member's change in `off` mode, as a transact is admitted there", async () => {
      const server = await servedAclServer("off", "off", { e1: BOB });
      try {
        expect(
          await server.commitServedAclChange({
            ...served(BOB, "e1", { [BOB]: "OWNER" }),
            ...envelope(1),
          }),
        ).toEqual({ admitted: true, seq: 2 });
      } finally {
        await server.close();
      }
    });
  });

  describe("ACL writes through another connection to the same store", () => {
    /** Replace `space`'s ACL as another process does: open the space's
     *  store file on a second connection and commit there, so `server`
     *  learns nothing of it in-process. */
    const writeAclElsewhere = async (
      store: URL,
      space: string,
      acl: Record<string, "READ" | "WRITE" | "OWNER">,
    ): Promise<void> => {
      const other = await Engine.open({
        url: resolveSpaceStoreUrl(store, space as `did:${string}:${string}`),
      });
      try {
        Engine.applyCommit(other, {
          sessionId: "invite-service",
          space,
          commitClass: "system",
          commit: {
            localSeq: Engine.serverSeq(other) + 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: acl },
            }],
          },
        });
      } finally {
        Engine.close(other);
      }
    };

    it("admits a principal whose grant another connection wrote, on its next open, without a restart", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-foreign-grant-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-space-foreign-grant";
      const server = createAclServer(store, { mode: "enforce" });
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        // Refused, and the refusal is now the cached decision for Bob.
        const refusedConnection = await connect(server);
        const refused = await openSession(refusedConnection, space, BOB);
        expect(refused.error?.name).toBe("AuthorizationError");
        expect(refused.error?.message).toContain(`${BOB} lacks READ`);

        await writeAclElsewhere(store, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });

        // Any decision in the space finds the change; the space's next
        // refresh then tells the refused connection its principal is
        // admissible, as a grant committed here does.
        expectExists(
          (await openSession(await connect(server), space, ALICE)).ok,
        );
        await server.flushSessions();
        expect(refusedConnection.messages).toEqual([{
          type: "session/admissible",
          space,
          principal: BOB,
        }]);

        // A connection's session-open challenge is single-use, so each open
        // takes a fresh connection: the subject here is the ACL decision.
        const bob = await connect(server);
        const admitted = await openSession(bob, space, BOB);
        expectExists(
          admitted.ok,
          "a grant written through another connection must admit at the next open",
        );
        const read = await graphQuery(
          bob,
          space,
          admitted.ok.sessionId,
          `of:${space}`,
        );
        expectExists(read.ok);
        expect(read.ok.entities[0]?.document?.value).toEqual({
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
      } finally {
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("tells a refused principal's other connection of a grant another connection wrote, when the principal's own open finds it", async () => {
      // The refusal is held for Bob once its connection closes. The open that
      // finds the grant is Bob's, on another connection, as a second device's
      // would be; the runtime still waiting through Bob's home session is
      // told all the same.
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-foreign-grant-held-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-space-foreign-grant-held";
      const bobHome = "did:key:z6Mk-acl-space-foreign-grant-held-bob-home";
      const server = createAclServer(store, { mode: "enforce" });
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const home = await connect(server);
        expectExists((await openSession(home, bobHome, BOB)).ok);
        const refusedConnection = await connect(server);
        expect((await openSession(refusedConnection, space, BOB)).error?.name)
          .toBe("AuthorizationError");
        refusedConnection.connection.close();

        await writeAclElsewhere(store, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        expectExists(
          (await openSession(await connect(server), space, BOB)).ok,
        );
        await server.flushSessions();
        expect(
          home.messages.filter((message) =>
            message.type === "session/admissible"
          ),
        ).toEqual([{ type: "session/admissible", space, principal: BOB }]);
      } finally {
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("tells a connection once when the principal's own open finds the grant and the connection was also refused the space", async () => {
      // The home connection holds Bob's home session and its own refusal of
      // the space, beside the refusal held from a closed connection. The
      // open that finds the grant answers both, so the space's refresh tells
      // the home connection nothing more.
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-foreign-grant-held-once-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-space-foreign-grant-held-once";
      const bobHome = "did:key:z6Mk-acl-space-foreign-grant-held-once-home";
      const server = createAclServer(store, { mode: "enforce" });
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const home = await connect(server);
        const homeOpen = await openSession(home, bobHome, BOB);
        expectExists(homeOpen.ok?.sessionOpen);
        expect(
          (await openSession(
            { ...home, sessionOpen: homeOpen.ok.sessionOpen },
            space,
            BOB,
          )).error?.name,
        ).toBe("AuthorizationError");
        const refusedConnection = await connect(server);
        expect((await openSession(refusedConnection, space, BOB)).error?.name)
          .toBe("AuthorizationError");
        refusedConnection.connection.close();

        await writeAclElsewhere(store, space, {
          [ALICE]: "OWNER",
          [BOB]: "READ",
        });
        expectExists(
          (await openSession(await connect(server), space, BOB)).ok,
        );
        await server.flushSessions();
        expect(
          home.messages.filter((message) =>
            message.type === "session/admissible"
          ),
        ).toEqual([{ type: "session/admissible", space, principal: BOB }]);
      } finally {
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("retires the invitations of an issuer another connection demoted, when this server follows the change", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-foreign-demotion-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-space-foreign-demotion";
      const server = createAclServer(store, { mode: "enforce" });
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "OWNER",
        });
        const engine = await server.engineForSpace(space);
        inviteAs(engine, space, BOB);
        const invitations = () =>
          engine.database.prepare("SELECT issuedBy FROM space_invites").all();
        const bob = await connect(server);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(bobSession.ok);
        // Admitted, and the grant is now the cached decision for Bob.
        expectExists(
          (await transactSet(
            bob,
            space,
            bobSession.ok.sessionId,
            "of:doc:bob",
            { n: 1 },
            1,
          )).ok,
        );
        expect(invitations()).toEqual([{ issuedBy: BOB }]);

        // A process that does not retire demotes Bob, who may still write.
        await writeAclElsewhere(store, space, {
          [ALICE]: "OWNER",
          [BOB]: "WRITE",
        });
        // Bob's next write finds the list changed; the space's next refresh
        // follows the change, and retires what Bob can no longer honor.
        expectExists(
          (await transactSet(
            bob,
            space,
            bobSession.ok.sessionId,
            "of:doc:bob",
            { n: 2 },
            2,
          )).ok,
        );
        await server.flushSessions();

        expect(invitations()).toEqual([]);
        expect(
          (await server.readDocument(space, SPACE_INVITES_REVISION_DOC_ID))
            ?.value,
        ).toEqual({ revision: 2 });
      } finally {
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("refuses a principal whose grant another connection revoked, at its next access", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-foreign-revoke-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-space-foreign-revoke";
      const server = createAclServer(store, { mode: "enforce" });
      try {
        await initializeSpaceAcl(server, space, {
          [ALICE]: "OWNER",
          [BOB]: "WRITE",
        });
        const bob = await connect(server);
        const bobSession = await openSession(bob, space, BOB);
        expectExists(bobSession.ok);
        // Admitted, and the grant is now the cached decision for Bob.
        const first = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { n: 1 },
          1,
        );
        expectExists(first.ok);

        await writeAclElsewhere(store, space, { [ALICE]: "OWNER" });

        // Bob's session is still registered, so the ACL decision itself
        // must refuse him.
        const second = await transactSet(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
          { n: 2 },
          2,
        );
        expect(
          second.error?.name,
          "a revocation written through another connection must refuse the next write",
        ).toBe("AuthorizationError");
        expect(second.error?.message).toContain(`${BOB} lacks WRITE`);

        // The refused decision found the change; the space's next refresh
        // revokes Bob's session, as a revocation committed here does, so
        // no later frame for the space can reach it.
        await server.flushSessions();
        expect(shiftMessage(bob.messages)).toEqual({
          type: "session/revoked",
          space,
          sessionId: bobSession.ok.sessionId,
          reason: "unauthorized",
        });
        const read = await graphQuery(
          bob,
          space,
          bobSession.ok.sessionId,
          "of:doc:bob",
        );
        expect(read.error?.name, "the revoked session is gone").toBe(
          "SessionError",
        );
        // On a fresh connection: a session-open challenge is single-use.
        const reopen = await openSession(await connect(server), space, BOB);
        expect(reopen.error?.name, "and a fresh open").toBe(
          "AuthorizationError",
        );
        expect(reopen.error?.message).toContain(`${BOB} lacks READ`);
      } finally {
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("an ACL refusal's `aclRevision`", () => {
    it("names the `seq` at which the ACL document is stored, not the server's current sequence, and moves only with the document", async () => {
      const server = createAclServer("memory://acl-revision-document-seq", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-revision-space";
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const alice = await connect(server);
        const aliceSession = await openSession(alice, space, ALICE);
        expectExists(aliceSession.ok);
        const aliceId = aliceSession.ok.sessionId;
        // The genesis ACL is the space's first commit.
        const genesisSeq = 1;
        let localSeq = 0;
        for (const n of [1, 2, 3]) {
          const write = await transactSet(
            alice,
            space,
            aliceId,
            `of:doc:${n}`,
            { n },
            ++localSeq,
          );
          expectExists(write.ok);
        }

        const bob = await connect(server);
        const refused = await openSession(bob, space, BOB);
        expect(refused.error).toMatchObject({
          name: "AuthorizationError",
          permanentEvidence: true,
          aclRevision: genesisSeq,
        });

        const changed = await transactSet(
          alice,
          space,
          aliceId,
          `of:${space}`,
          { [ALICE]: "OWNER", [CAROL]: "READ" },
          ++localSeq,
        );
        expectExists(changed.ok);
        const later = await transactSet(
          alice,
          space,
          aliceId,
          "of:doc:later",
          { later: true },
          ++localSeq,
        );
        expectExists(later.ok);
        expect(later.ok.seq).toBeGreaterThan(changed.ok.seq);

        const refusedAgain = await openSession(
          await connect(server),
          space,
          BOB,
        );
        expect(refusedAgain.error).toMatchObject({
          name: "AuthorizationError",
          permanentEvidence: true,
          aclRevision: changed.ok.seq,
        });
      } finally {
        await server.close();
      }
    });

    it("is 0 for a space whose store holds no ACL document, whatever its history", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-revision-none-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-revision-no-acl";
      try {
        const seedServer = createAclServer(store, { mode: "off" });
        try {
          const seed = await connect(seedServer);
          const opened = await openSession(seed, space, ALICE);
          expectExists(opened.ok);
          for (const n of [1, 2]) {
            const write = await transactSet(
              seed,
              space,
              opened.ok.sessionId,
              `of:doc:${n}`,
              { n },
              n,
            );
            expectExists(write.ok);
          }
        } finally {
          await seedServer.close();
        }

        const server = createAclServer(store, { mode: "enforce" });
        try {
          // A space without an ACL admits authenticated principals only, so
          // an anonymous open is refused by its ACL state.
          const { connection, messages, sessionOpen } = await connect(server);
          await connection.receive(encodeMemoryBoundary({
            type: "session.open",
            requestId: nextRequestId("open"),
            space,
            session: {},
            invocation: {
              aud: sessionOpen.audience,
              challenge: sessionOpen.challenge.value,
            },
          }));
          const refused = nextResponse<SessionOpenResult>(messages);
          expect(refused.error).toMatchObject({
            name: "AuthorizationError",
            permanentEvidence: true,
            aclRevision: 0,
          });
        } finally {
          await server.close();
        }
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("a deleted space", () => {
    // Nothing the server admits writes a deletion tombstone yet, so each case
    // writes one as another process would: through a second connection to
    // the space's store file, which the server learns nothing of in-process.

    /**
     * Runs `body` with a file store holding `space`, whose access list makes
     * `ALICE` its owner, served by a server in `mode`, with `serviceDids`.
     */
    const withSpace = async (
      name: string,
      mode: "off" | "observe" | "enforce",
      body: (context: {
        server: Server;
        store: URL;
        space: string;
      }) => Promise<void>,
    ): Promise<void> => {
      const directory = await Deno.makeTempDir({
        prefix: `memory-acl-deleted-${name}-`,
      });
      const store = toFileUrl(`${directory}/`);
      const space = `did:key:z6Mk-acl-deleted-${name}`;
      const server = createAclServer(store, {
        mode,
        serviceDids: [SERVICE],
      });
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        await body({ server, store, space });
      } finally {
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    };

    /** The refusal of every command to deleted `space`, stored at `seq`. */
    const deletedRefusal = (space: string, seq: number) => ({
      name: "AuthorizationError",
      message: `Space ${space} is deleted`,
      deleted: true,
      permanentEvidence: true,
      aclRevision: seq,
    });

    for (const mode of ["off", "observe", "enforce"] as const) {
      it(`refuses a \`session.open\` with the deleted \`AuthorizationError\`, in \`${mode}\` mode`, async () => {
        await withSpace(
          `open-${mode}`,
          mode,
          async ({ server, store, space }) => {
            const seq = await deleteElsewhere(store, space, ALICE);
            const opened = await openSession(
              await connect(server),
              space,
              ALICE,
            );
            expect(opened.ok).toBeUndefined();
            expect(opened.error).toEqual(deletedRefusal(space, seq));
          },
        );
      });
    }

    it("refuses an open carrying an invitation before redeeming it", async () => {
      await withSpace(
        "invited",
        "enforce",
        async ({ server, store, space }) => {
          const seq = await deleteElsewhere(store, space, ALICE);
          const opened = await openSession(await connect(server), space, BOB, {
            invite: { inviteId: "invite-to-deleted", code: "c".repeat(43) },
          });
          expect(opened.error).toEqual(deletedRefusal(space, seq));
        },
      );
    });

    it("refuses a service identity's open, which no other ACL state refuses", async () => {
      await withSpace(
        "service",
        "enforce",
        async ({ server, store, space }) => {
          const seq = await deleteElsewhere(store, space, ALICE);
          const opened = await openSession(
            await connect(server),
            space,
            SERVICE,
          );
          expect(opened.error).toEqual(deletedRefusal(space, seq));
        },
      );
    });

    /** Each command a session can send, as the session on `space` sends it. */
    const commands: ReadonlyArray<{
      label: string;
      send: (
        harness: Harness,
        space: string,
        sessionId: string,
      ) => Promise<ResponseMessage<unknown>>;
    }> = [
      {
        // A patch of the ACL document is a shape violation on a live space.
        label: "a malformed ACL transact",
        send: (harness, space, sessionId) =>
          transactOperation(
            harness,
            space,
            sessionId,
            { op: "patch", id: `of:${space}`, patches: [] },
            1,
          ),
      },
      {
        label: "an ordinary transact",
        send: (harness, space, sessionId) =>
          transactSet(
            harness,
            space,
            sessionId,
            "of:doc:after",
            { after: true },
            1,
          ),
      },
      {
        label: "a graph query",
        send: (harness, space, sessionId) =>
          graphQuery(harness, space, sessionId, "of:doc:after"),
      },
      // A report and a presence update are answered as they are handed over.
      {
        label: "a session report",
        send: async (harness, space, sessionId) => {
          await harness.connection.receive(encodeMemoryBoundary({
            type: "session.report",
            requestId: nextRequestId("deleted-report"),
            space,
            sessionId,
            report: {
              kind: "echo-breaker",
              event: "trip",
              document: { id: "of:doc:after", scopeKey: "space" },
              action: "cf:module/abc:__cfLift_1:xyz",
            },
          }));
          return nextResponse(harness.messages);
        },
      },
      {
        label: "a presence join",
        send: async (harness, space, sessionId) => {
          await harness.connection.receive(encodeMemoryBoundary({
            type: "presence.join",
            requestId: nextRequestId("deleted-presence"),
            space,
            sessionId,
            room: "room-0123456789abcdefghijklmnop",
          }));
          return nextResponse(harness.messages);
        },
      },
    ];

    for (const mode of ["off", "enforce"] as const) {
      for (const command of commands) {
        it(`refuses ${command.label} on a session opened before the deletion, ahead of its own checks, then revokes every session on the space as \`deleted\`, in \`${mode}\` mode`, async () => {
          await withSpace(
            `${command.label.replaceAll(" ", "-")}-${mode}`,
            mode,
            async ({ server, store, space }) => {
              const alice = await connect(server);
              const opened = await openSession(alice, space, ALICE);
              expectExists(opened.ok);
              const other = await connect(server);
              const otherOpened = await openSession(other, space, ALICE);
              expectExists(otherOpened.ok);
              const seq = await deleteElsewhere(store, space, ALICE);

              const response = await command.send(
                alice,
                space,
                opened.ok.sessionId,
              );
              expect(response.error).toEqual(deletedRefusal(space, seq));
              // The command is answered first, and then every session the
              // space has is revoked, this one and another connection's.
              expect(shiftMessage(alice.messages)).toMatchObject({
                type: "session/revoked",
                sessionId: opened.ok.sessionId,
                reason: "deleted",
              });
              expect(
                other.messages.filter((message) =>
                  message.type === "session/revoked"
                ),
              ).toEqual([expect.objectContaining({
                sessionId: otherOpened.ok.sessionId,
                reason: "deleted",
              })]);
              expect(server.accessForTestingOnly.sessionsForSpace(space))
                .toEqual([]);
            },
          );
        });
      }
    }

    it("revokes every session still open on a space deleted through another connection when an open finds it deleted", async () => {
      await withSpace(
        "open-notices",
        "enforce",
        async ({ server, store, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          const seq = await deleteElsewhere(store, space, ALICE);

          expect(
            (await openSession(await connect(server), space, ALICE)).error,
          ).toEqual(deletedRefusal(space, seq));
          expect(
            alice.messages.filter((message) =>
              message.type === "session/revoked"
            ),
          ).toEqual([expect.objectContaining({
            sessionId: opened.ok.sessionId,
            reason: "deleted",
          })]);
        },
      );
    });

    it("revokes the space's sessions when a transact finds a deletion that landed after the command's own check", async () => {
      await withSpace(
        "late-deletion",
        "enforce",
        async ({ server, store, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          // The command's own check opens the engine first; the deletion lands
          // through another connection as the transact opens it next.
          let opens = 0;
          let seq = 0;
          server.accessForTestingOnly.engineOpener = async (
            requestedSpace,
            open,
          ) => {
            if (requestedSpace === space && ++opens === 2) {
              seq = await deleteElsewhere(store, space, ALICE);
            }
            return await open(requestedSpace);
          };
          try {
            const write = await transactSet(
              alice,
              space,
              opened.ok.sessionId,
              "of:doc:late",
              { late: true },
              1,
            );
            expect(write.error).toEqual(deletedRefusal(space, seq));
            expect(shiftMessage(alice.messages)).toMatchObject({
              type: "session/revoked",
              sessionId: opened.ok.sessionId,
              reason: "deleted",
            });
          } finally {
            server.accessForTestingOnly.engineOpener = undefined;
          }
        },
      );
    });

    it("refuses its sole OWNER's deletion whose write transaction finds a member another connection added after the server checked the deletion", async () => {
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-deleted-member-added-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-deleted-member-added";
      const server = new Server({
        store,
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: (message) => {
          const iss = message.invocation?.iss;
          return typeof iss === "string" ? iss : undefined;
        },
        sessionOpenAuth: { audience: TEST_AUDIENCE },
        acl: { mode: "enforce", serviceDids: [SERVICE] },
        ownsSpace: (target) => target === space,
      });
      const members = { [ALICE]: "OWNER", [BOB]: "READ" };
      // A routed session's authority is asked again once the transact has
      // opened the engine and checked the deletion, ahead of its write
      // transaction: the member lands through the other connection then.
      let engineOpened = false;
      let landed = false;
      let other: Engine.Engine | undefined;
      const messages: ServerMessage[] = [];
      const connection = server.connectRouted(
        (message) => messages.push(message),
        (target) => {
          if (engineOpened && !landed && other !== undefined) {
            landed = true;
            Engine.applyCommit(other, {
              sessionId: "invite-service",
              space,
              commitClass: "system",
              commit: {
                localSeq: Engine.serverSeq(other) + 1,
                reads: { confirmed: [], pending: [] },
                operations: [{
                  op: "set",
                  id: `of:${space}`,
                  value: { value: members },
                }],
              },
            });
          }
          return target === space;
        },
      );
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        await connection.receive(encodeMemoryBoundary(HELLO));
        shiftMessage(messages);
        connection.admitRoutedPrincipal(ALICE, server.nowSeconds() + 600);
        await connection.receive(encodeMemoryBoundary({
          type: "session.open",
          requestId: nextRequestId("routed-open"),
          space,
          principal: ALICE,
          session: {},
        }));
        const opened = nextResponse<SessionOpenResult>(messages);
        expectExists(opened.ok);
        other = await Engine.open({
          url: resolveSpaceStoreUrl(store, space as `did:${string}:${string}`),
        });
        server.accessForTestingOnly.engineOpener = (requested, open) => {
          if (requested === space) engineOpened = true;
          return open(requested);
        };

        await connection.receive(encodeMemoryBoundary({
          type: "transact",
          requestId: nextRequestId("delete"),
          space,
          sessionId: opened.ok.sessionId,
          commit: {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: `of:${space}`,
              value: { value: { deleted: { by: ALICE } } },
            }],
          },
        }));

        expect(landed).toBe(true);
        expect(nextResponse<unknown>(messages).error).toEqual({
          name: "AuthorizationError",
          message: `Only the sole member of ${space} may delete it`,
        });
        expect(
          Engine.read(await server.engineForSpace(space), {
            id: `of:${space}`,
          })?.value,
        ).toEqual(members);
      } finally {
        server.accessForTestingOnly.engineOpener = undefined;
        if (other !== undefined) Engine.close(other);
        connection.close();
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    /** A transact by `harness`'s session writing `value` as the ACL. */
    const writeAcl = (
      harness: Harness,
      space: string,
      sessionId: string,
      value: unknown,
      localSeq = 1,
    ) => transactSet(harness, space, sessionId, `of:${space}`, value, localSeq);

    for (const mode of ["off", "observe", "enforce"] as const) {
      it(`admits its sole OWNER's deletion, answers it, then revokes every session on the space as \`deleted\`, in \`${mode}\` mode`, async () => {
        await withSpace(`admit-${mode}`, mode, async ({ server, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          const other = await connect(server);
          const otherOpened = await openSession(other, space, ALICE);
          expectExists(otherOpened.ok);

          const deleted = await writeAcl(alice, space, opened.ok.sessionId, {
            deleted: { by: ALICE },
          });
          expectExists(deleted.ok, deleted.error?.message);
          // The transact's response came first; its own session's
          // revocation follows it.
          expect(shiftMessage(alice.messages)).toMatchObject({
            type: "session/revoked",
            sessionId: opened.ok.sessionId,
            reason: "deleted",
          });
          expect(other.messages.map((message) => message.type)).not
            .toContain("session/admissible");
          expect(
            other.messages.filter((message) =>
              message.type === "session/revoked"
            ),
          ).toEqual([expect.objectContaining({
            sessionId: otherOpened.ok.sessionId,
            reason: "deleted",
          })]);
          expect(server.accessForTestingOnly.sessionsForSpace(space))
            .toEqual([]);
          expect(
            (await openSession(await connect(server), space, ALICE)).error,
          ).toEqual(deletedRefusal(space, deleted.ok.seq));
        });
      });
    }

    for (const mode of ["off", "enforce"] as const) {
      for (const command of commands) {
        it(`refuses ${command.label} sent on a session the deletion revoked, as deleted, in \`${mode}\` mode`, async () => {
          // A command its client sent before the revocation reached it
          // arrives after the session has gone, and is refused as the space
          // is, not as a session this connection never opened.

          await withSpace(
            `revoked-${command.label.replaceAll(" ", "-")}-${mode}`,
            mode,
            async ({ server, space }) => {
              const alice = await connect(server);
              const opened = await openSession(alice, space, ALICE);
              expectExists(opened.ok);
              const other = await connect(server);
              const otherOpened = await openSession(other, space, ALICE);
              expectExists(otherOpened.ok);
              const deleted = await writeAcl(
                alice,
                space,
                opened.ok.sessionId,
                { deleted: { by: ALICE } },
              );
              expectExists(deleted.ok, deleted.error?.message);
              expect(shiftMessage(other.messages)).toMatchObject({
                type: "session/revoked",
                sessionId: otherOpened.ok.sessionId,
                reason: "deleted",
              });

              const response = await command.send(
                other,
                space,
                otherOpened.ok.sessionId,
              );
              expect(response.error).toEqual(
                deletedRefusal(space, deleted.ok.seq),
              );
            },
          );
        });
      }
    }

    it("settles a query in flight when the deletion revokes its session with the deleted `AuthorizationError`", async () => {
      const server = createAclServer("memory://acl-deleted-query-race", {
        mode: "enforce",
      });
      const space = "did:key:z6Mk-acl-deleted-query-race";
      const alice = await connect(server);
      const other = await connect(server);
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        const opened = await openSession(alice, space, ALICE);
        const otherOpened = await openSession(other, space, ALICE);
        expectExists(opened.ok);
        expectExists(otherOpened.ok);

        const aliceSessionId = opened.ok.sessionId;
        const deleteSpace = () =>
          server.transact({
            type: "transact",
            requestId: nextRequestId("deleted-query-race-delete"),
            space,
            sessionId: aliceSessionId,
            commit: {
              localSeq: 1,
              reads: { confirmed: [], pending: [] },
              operations: [{
                op: "set",
                id: `of:${space}`,
                value: { value: { deleted: { by: ALICE } } },
              }],
            },
          });
        let deletion: ReturnType<typeof deleteSpace> | undefined;
        // The deletion lands once the connection has found the session open
        // and handed the query on, before the query reads anything.
        const graphQuery = server.graphQuery.bind(server);
        server.graphQuery = async (message) => {
          deletion = deleteSpace();
          await deletion;
          return await graphQuery(message);
        };

        const queryRequestId = nextRequestId("deleted-query-race");
        await other.connection.receive(encodeMemoryBoundary({
          type: "graph.query",
          requestId: queryRequestId,
          space,
          sessionId: otherOpened.ok.sessionId,
          query: {
            roots: [{
              id: `of:${space}`,
              selector: { path: [], schema: false },
            }],
          },
        }));
        expectExists(deletion);
        const deleted = await deletion;
        expectExists(deleted.ok, deleted.error?.message);

        expect(other.messages).toEqual([
          {
            type: "session/revoked",
            space,
            sessionId: otherOpened.ok.sessionId,
            reason: "deleted",
          },
          {
            type: "response",
            requestId: queryRequestId,
            error: deletedRefusal(space, deleted.ok.seq),
          },
        ]);
      } finally {
        await server.close();
      }
    });

    it("refuses a command on a session the deletion revoked as deleted only on the connection that held it", async () => {
      // The session that committed the deletion is revoked after its
      // transact's response, and is refused as deleted from then on too.

      await withSpace(
        "revoked-elsewhere",
        "enforce",
        async ({ server, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          const deleted = await writeAcl(alice, space, opened.ok.sessionId, {
            deleted: { by: ALICE },
          });
          expectExists(deleted.ok, deleted.error?.message);
          expect(shiftMessage(alice.messages)).toMatchObject({
            type: "session/revoked",
            sessionId: opened.ok.sessionId,
            reason: "deleted",
          });

          expect(
            (await graphQuery(
              alice,
              space,
              opened.ok.sessionId,
              "of:doc:after",
            ))
              .error,
          ).toEqual(deletedRefusal(space, deleted.ok.seq));
          const response = await graphQuery(
            await connect(server),
            space,
            opened.ok.sessionId,
            "of:doc:after",
          );
          expect(response.error).toEqual({
            name: "SessionError",
            message: "Session is not open on this connection",
          });
        },
      );
    });

    for (const mode of ["off", "enforce"] as const) {
      it(`refuses a deletion tombstone that names anyone but its committer, or holds anything more, in \`${mode}\` mode`, async () => {
        await withSpace(
          `tombstone-${mode}`,
          mode,
          async ({ server, space }) => {
            const alice = await connect(server);
            const opened = await openSession(alice, space, ALICE);
            expectExists(opened.ok);
            for (
              const [index, value] of [
                { deleted: { by: BOB } },
                { deleted: { by: ALICE, reason: "tidy" } },
                { deleted: { by: ALICE }, [ALICE]: "OWNER" },
              ].entries()
            ) {
              expect(
                (await writeAcl(
                  alice,
                  space,
                  opened.ok.sessionId,
                  value,
                  index + 1,
                ))
                  .error,
              ).toEqual({
                name: "ProtocolError",
                message:
                  "A deletion tombstone must name the deleting principal and nothing else",
              });
            }
            expect((await server.readDocument(space, `of:${space}`))?.value)
              .toEqual({ [ALICE]: "OWNER" });
          },
        );
      });

      it(`refuses the deletion of a space whose list names another member, in \`${mode}\` mode`, async () => {
        await withSpace(`members-${mode}`, mode, async ({ server, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          expectExists(
            (await writeAcl(alice, space, opened.ok.sessionId, {
              [ALICE]: "OWNER",
              [BOB]: "READ",
            })).ok,
          );
          expect(
            (await writeAcl(alice, space, opened.ok.sessionId, {
              deleted: { by: ALICE },
            }, 2)).error,
          ).toEqual({
            name: "AuthorizationError",
            message: `Only the sole member of ${space} may delete it`,
          });
        });
      });

      it(`admits the deletion of a Home, a space whose list grants its own DID OWNER and that declares no kind, by its own identity, in \`${mode}\` mode`, async () => {
        await withSpace(`home-${mode}`, mode, async ({ server, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          expectExists(
            (await writeAcl(alice, space, opened.ok.sessionId, {
              [space]: "OWNER",
            })).ok,
          );
          const home = await connect(server);
          const homeOpened = await openSession(home, space, space);
          expectExists(homeOpened.ok);
          expectExists(
            (await writeAcl(home, space, homeOpened.ok.sessionId, {
              deleted: { by: space },
            })).ok,
          );
          expect((await server.readDocument(space, `of:${space}`))?.value)
            .toEqual({ deleted: { by: space } });
        });
      });
    }

    it("refuses a service identity's deletion, whose implicit OWNER the list does not name", async () => {
      await withSpace(
        "service-delete",
        "enforce",
        async ({ server, space }) => {
          const service = await connect(server);
          const opened = await openSession(service, space, SERVICE);
          expectExists(opened.ok);
          expect(
            (await writeAcl(service, space, opened.ok.sessionId, {
              deleted: { by: SERVICE },
            })).error,
          ).toEqual({
            name: "AuthorizationError",
            message: `Only the sole member of ${space} may delete it`,
          });
        },
      );
    });

    it("refuses a Home's own identity's deletion while the Home's list names another member", async () => {
      await withSpace(
        "home-members-delete",
        "enforce",
        async ({ server, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          expectExists(
            (await writeAcl(alice, space, opened.ok.sessionId, {
              [space]: "OWNER",
              [BOB]: "READ",
            })).ok,
          );
          const home = await connect(server);
          const homeOpened = await openSession(home, space, space);
          expectExists(homeOpened.ok);
          expect(
            (await writeAcl(home, space, homeOpened.ok.sessionId, {
              deleted: { by: space },
            })).error,
          ).toEqual({
            name: "AuthorizationError",
            message: `Only the sole member of ${space} may delete it`,
          });
          expect((await server.readDocument(space, `of:${space}`))?.value)
            .toEqual({ [space]: "OWNER", [BOB]: "READ" });
        },
      );
    });

    it("refuses a service identity's deletion of a Home, which only its own identity deletes", async () => {
      await withSpace(
        "service-delete-home",
        "enforce",
        async ({ server, space }) => {
          const alice = await connect(server);
          const opened = await openSession(alice, space, ALICE);
          expectExists(opened.ok);
          expectExists(
            (await writeAcl(alice, space, opened.ok.sessionId, {
              [space]: "OWNER",
            })).ok,
          );
          const service = await connect(server);
          const serviceOpened = await openSession(service, space, SERVICE);
          expectExists(serviceOpened.ok);
          expect(
            (await writeAcl(service, space, serviceOpened.ok.sessionId, {
              deleted: { by: SERVICE },
            })).error,
          ).toEqual({
            name: "AuthorizationError",
            message: "A Home space is deleted only by its own identity",
          });
          expect(await server.readDocument(space, `of:${space}`))
            .toMatchObject({ value: { [space]: "OWNER" } });
        },
      );
    });

    it("refuses, in `off` mode, a patch that would leave the ACL document a deletion tombstone", async () => {
      await withSpace("patch-delete", "off", async ({ server, space }) => {
        const alice = await connect(server);
        const opened = await openSession(alice, space, ALICE);
        expectExists(opened.ok);
        expect(
          (await transactOperation(alice, space, opened.ok.sessionId, {
            op: "patch",
            id: `of:${space}`,
            patches: [{
              op: "replace",
              path: "/value",
              value: { deleted: { by: ALICE } },
            }],
          }, 1)).error,
        ).toEqual({
          name: "ProtocolError",
          message: "ACL mutations must replace the space-scoped ACL document",
        });
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER" });
      });
    });

    it("refuses an operator's direct write of a deletion tombstone, in `off` mode too", async () => {
      await withSpace("direct-delete", "off", async ({ server, space }) => {
        await expect(
          server.writeDocument(space, `of:${space}`, {
            deleted: { by: ALICE },
          }),
        ).rejects.toThrow("direct writes may not delete a space");
        expect((await server.readDocument(space, `of:${space}`))?.value)
          .toEqual({ [ALICE]: "OWNER" });
      });
    });

    it("refuses a command whose routed authority has ended as routed, ahead of the deletion", async () => {
      // The deletion check comes once the command is routed to a space this
      // server serves, so an ended routed authority is what a command meets
      // first, deleted space or not, and the session is revoked for it.
      const directory = await Deno.makeTempDir({
        prefix: "memory-acl-deleted-routed-",
      });
      const store = toFileUrl(`${directory}/`);
      const space = "did:key:z6Mk-acl-deleted-routed";
      const server = new Server({
        store,
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: (message) => {
          const iss = message.invocation?.iss;
          return typeof iss === "string" ? iss : undefined;
        },
        sessionOpenAuth: { audience: TEST_AUDIENCE },
        acl: { mode: "enforce", serviceDids: [SERVICE] },
        ownsSpace: (target) => target === space,
      });
      let owns = true;
      const messages: ServerMessage[] = [];
      const connection = server.connectRouted(
        (message) => messages.push(message),
        (target) => owns && target === space,
      );
      try {
        await initializeSpaceAcl(server, space, { [ALICE]: "OWNER" });
        await connection.receive(encodeMemoryBoundary(HELLO));
        shiftMessage(messages);
        connection.admitRoutedPrincipal(ALICE, server.nowSeconds() + 600);
        await connection.receive(encodeMemoryBoundary({
          type: "session.open",
          requestId: nextRequestId("routed-open"),
          space,
          principal: ALICE,
          session: {},
        }));
        const opened = nextResponse<SessionOpenResult>(messages);
        expectExists(opened.ok);
        await deleteElsewhere(store, space, ALICE);

        owns = false;
        await connection.receive(encodeMemoryBoundary({
          type: "graph.query",
          requestId: nextRequestId("routed-query"),
          space,
          sessionId: opened.ok.sessionId,
          query: { roots: [] },
        }));
        expect(messages.map((message) => message.type)).toEqual([
          "session/revoked",
          "response",
        ]);
        expect(messages[0]).toMatchObject({ reason: "unauthorized" });
        expect((messages[1] as ResponseMessage<unknown>).error).toEqual({
          name: "SessionRevokedError",
          message: "Routed memory authority ended",
        });
        expect(connection.hasSession(space, opened.ok.sessionId)).toBe(false);
      } finally {
        connection.close();
        await server.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    for (const mode of ["off", "enforce"] as const) {
      it(`refuses an operator's direct write, in \`${mode}\` mode`, async () => {
        await withSpace(
          `direct-${mode}`,
          mode,
          async ({ server, store, space }) => {
            const seq = await deleteElsewhere(store, space, ALICE);
            const refused = await server.writeDocument(space, "of:doc:direct", {
              direct: true,
            }).then(() => undefined, (error: unknown) => error);
            expect(refused).toBeInstanceOf(Engine.SpaceDeletedError);
            expect(refused).toMatchObject({
              message: `Space ${space} is deleted`,
              aclRevision: seq,
            });
          },
        );
      });
    }

    it("refuses an invitation operation with `space-deleted`", async () => {
      await withSpace("invite", "enforce", async ({ server, store, space }) => {
        await deleteElsewhere(store, space, ALICE);
        const refused = await server.invite({
          operation: "list",
          body: {},
          host: "https://invites.example",
          space,
          principal: ALICE,
          now: Date.now(),
        }).then(() => undefined, (error: unknown) => error);
        expect(refused).toBeInstanceOf(SpaceInviteError);
        expect((refused as SpaceInviteError).code).toBe("space-deleted");
      });
    });

    it("refuses the serving plane's foreign read and write grants, marked `deleted`", async () => {
      await withSpace(
        "foreign",
        "enforce",
        async ({ server, store, space }) => {
          await deleteElsewhere(store, space, ALICE);
          const refusal = {
            granted: false,
            reason: `Space ${space} is deleted`,
            deleted: true,
          };
          expect(await server.foreignReadAuthorityFor(space, ALICE)).toEqual(
            refusal,
          );
          expect(await server.foreignWriteAuthorityFor(space, ALICE)).toEqual(
            refusal,
          );
        },
      );
    });

    it("refuses a fresh commit inside the engine's write transaction, and answers an exact replay from the store", async () => {
      await withSpace("engine", "enforce", async ({ store, space }) => {
        const engine = await Engine.open({
          url: resolveSpaceStoreUrl(store, space as `did:${string}:${string}`),
        });
        try {
          const commit = {
            localSeq: 1,
            reads: { confirmed: [], pending: [] },
            operations: [{
              op: "set",
              id: "of:doc:before",
              value: { value: { before: true } },
            } as Operation],
          };
          const before = Engine.applyCommit(engine, {
            sessionId: "engine-writer",
            space,
            commit,
          });
          const seq = await deleteElsewhere(store, space, ALICE);

          for (const named of [space, undefined]) {
            let refused: unknown;
            try {
              Engine.applyCommit(engine, {
                sessionId: "engine-writer",
                ...(named === undefined ? {} : { space: named }),
                commit: { ...commit, localSeq: 2 },
              });
            } catch (error) {
              refused = error;
            }
            expect(refused).toBeInstanceOf(Engine.SpaceDeletedError);
            expect(refused).toMatchObject({ space, aclRevision: seq });
          }
          const replay = Engine.applyCommit(engine, {
            sessionId: "engine-writer",
            space,
            commit,
          });
          expect(replay.replayed).toBe(true);
          expect(replay.seq).toBe(before.seq);
        } finally {
          Engine.close(engine);
        }
      });
    });

    it("refuses a space whose ACL document is a malformed tombstone as a malformed ACL, unmarked", async () => {
      await withSpace(
        "malformed",
        "enforce",
        async ({ server, store, space }) => {
          await deleteElsewhere(store, space, ALICE, {
            deleted: { by: ALICE, at: 1 },
          });
          const opened = await openSession(await connect(server), space, ALICE);
          expect(opened.error?.name).toBe("AuthorizationError");
          expect(opened.error?.message).toBe(
            `Space ${space} has a malformed, ownerless, or retracted ACL`,
          );
          expect(Object.hasOwn(opened.error!, "deleted")).toBe(false);
        },
      );
    });

    it("refuses nothing as deleted in a live space", async () => {
      await withSpace("live", "enforce", async ({ server, space }) => {
        const opened = await openSession(await connect(server), space, ALICE);
        expectExists(opened.ok);
        expect(await server.foreignReadAuthorityFor(space, ALICE)).toEqual({
          granted: true,
        });
      });
    });
  });

  describe("sameAcl()", () => {
    it("returns `true` only for the exact principals and capabilities in any key order, and `false` for an array or scalar", () => {
      const expected = { [ALICE]: "OWNER" as const, [BOB]: "WRITE" as const };
      expect(sameAcl({ [BOB]: "WRITE", [ALICE]: "OWNER" }, expected)).toBe(
        true,
      );
      expect(sameAcl({ [ALICE]: "OWNER" }, expected), "missing row").toBe(
        false,
      );
      expect(sameAcl({ ...expected, [CAROL]: "READ" }, expected), "extra row")
        .toBe(false);
      expect(sameAcl({ [ALICE]: "OWNER", [BOB]: "READ" }, expected)).toBe(
        false,
      );
      expect(sameAcl(null, expected)).toBe(false);
      expect(sameAcl("OWNER", expected)).toBe(false);
      // Red-first witnessed: an array is an object with zero keys, so []
      // matched an empty expected document.
      expect(sameAcl([], {})).toBe(false);
      expect(sameAcl(undefined, {})).toBe(false);
    });
  });
  describe("branch and history requests in `enforce` mode", () => {
    const space = "did:key:z6Mk-acl-branches";

    /** Sends a request on `harness` and returns the response to it. */
    const request = async <Result>(
      harness: Harness,
      message: Record<string, unknown>,
    ): Promise<ResponseMessage<Result>> => {
      await harness.connection.receive(encodeMemoryBoundary({
        ...message,
        requestId: nextRequestId("branch"),
        space,
      }));
      return nextResponse<Result>(harness.messages);
    };

    /**
     * A server whose space grants ALICE OWNER, BOB WRITE and CAROL READ, and
     * holds one document, with an open session for each of the three.
     */
    const serve = async (store: string) => {
      const server = createAclServer(store, { mode: "enforce" });
      await initializeSpaceAcl(server, space, {
        [ALICE]: "OWNER",
        [BOB]: "WRITE",
        [CAROL]: "READ",
      });
      const open = async (principal: string, session?: SessionDescriptor) => {
        const harness = await connect(server);
        const opened = await openSession(harness, space, principal, session);
        expectExists(opened.ok);
        return { harness, sessionId: opened.ok.sessionId };
      };
      const owner = await open(ALICE);
      expectExists(
        (await transactSet(
          owner.harness,
          space,
          owner.sessionId,
          "of:doc",
          "first",
          1,
        )).ok,
      );
      return { server, open, owner, writer: await open(BOB) };
    };

    it("lists branches and history for a reader, and returns `AuthorizationError` for their fork", async () => {
      const { server, open } = await serve("memory://acl-branch-reader");
      try {
        const reader = await open(CAROL);
        const address = { sessionId: reader.sessionId };

        expectExists(
          (await request(reader.harness, { type: "branch.list", ...address }))
            .ok,
        );
        expectExists(
          (await request(reader.harness, { type: "history.list", ...address }))
            .ok,
        );
        const fork = await request(reader.harness, {
          type: "branch.create",
          name: "fork",
          ...address,
        });
        expect(fork.error?.name).toBe("AuthorizationError");
        const removal = await request(reader.harness, {
          type: "branch.delete",
          name: "fork",
          ...address,
        });
        expect(removal.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("forks for a writer, and returns `AuthorizationError` for their restore", async () => {
      const { server, writer } = await serve("memory://acl-branch-writer");
      try {
        const address = { sessionId: writer.sessionId };

        expectExists(
          (await request(writer.harness, {
            type: "branch.create",
            name: "fork",
            ...address,
          })).ok,
        );
        const history = await request<{ commits: { seq: number }[] }>(
          writer.harness,
          { type: "history.list", ...address },
        );
        expectExists(history.ok);
        const restore = await request(writer.harness, {
          type: "branch.restore",
          sourceSeq: history.ok.commits[0].seq,
          ...address,
        });
        expect(restore.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("returns `AuthorizationError` for a writer's restore naming another branch", async () => {
      // Authorization is decided before the source is looked at, so a writer
      // learns nothing about which sources a restore is served from.

      const { server, writer } = await serve(
        "memory://acl-branch-writer-source",
      );
      try {
        const address = { sessionId: writer.sessionId };
        expectExists(
          (await request(writer.harness, {
            type: "branch.create",
            name: "fork",
            ...address,
          })).ok,
        );

        const restore = await request(writer.harness, {
          type: "branch.restore",
          source: "fork",
          ...address,
        });

        expect(restore.error?.name).toBe("AuthorizationError");
      } finally {
        await server.close();
      }
    });

    it("returns `QueryError` for an owner's restore naming another branch, and leaves the value as it was", async () => {
      const { server, owner } = await serve(
        "memory://acl-branch-owner-source",
      );
      try {
        const address = { sessionId: owner.sessionId };
        expectExists(
          (await request(owner.harness, {
            type: "branch.create",
            name: "fork",
            ...address,
          })).ok,
        );
        expectExists(
          (await transactSet(
            owner.harness,
            space,
            owner.sessionId,
            "of:doc",
            "second",
            2,
          )).ok,
        );

        const restore = await request(owner.harness, {
          type: "branch.restore",
          source: "fork",
          ...address,
        });

        expect(restore.error).toMatchObject({
          name: "QueryError",
          message:
            "a restore is served from the default branch's own history only",
        });
        const kept = await graphQuery(
          owner.harness,
          space,
          owner.sessionId,
          "of:doc",
        );
        expect(kept.ok?.entities[0]?.document?.value).toBe("second");
      } finally {
        await server.close();
      }
    });

    it("restores for an owner, who then reads the earlier value at the restoring commit's seq", async () => {
      const { server, owner } = await serve("memory://acl-branch-owner");
      try {
        const address = { sessionId: owner.sessionId };
        const history = await request<{ commits: { seq: number }[] }>(
          owner.harness,
          { type: "history.list", ...address },
        );
        expectExists(history.ok);
        const then = history.ok.commits[0].seq;
        expectExists(
          (await transactSet(
            owner.harness,
            space,
            owner.sessionId,
            "of:doc",
            "second",
            2,
          )).ok,
        );

        const restore = await request<{ seq?: number }>(owner.harness, {
          type: "branch.restore",
          sourceSeq: then,
          ...address,
        });

        expectExists(restore.ok);
        const restored = await graphQuery(
          owner.harness,
          space,
          owner.sessionId,
          "of:doc",
        );
        expect(restored.ok?.entities[0]?.document?.value).toBe("first");
        expect(restored.ok?.entities[0]?.seq).toBe(restore.ok.seq);
      } finally {
        await server.close();
      }
    });

    describe("a session opened with `branch` and `forkBranch`, for a name the space has no branch of", () => {
      const forking: SessionDescriptor = { branch: "fork", forkBranch: true };

      /** The names of the space's branches, as `owner` is told them. */
      const branchNames = async (
        owner: { harness: Harness; sessionId: string },
      ): Promise<string[]> => {
        const listed = await request<{ branches: { name: string }[] }>(
          owner.harness,
          { type: "branch.list", sessionId: owner.sessionId },
        );
        expectExists(listed.ok);
        return listed.ok.branches.map((branch) => branch.name).toSorted();
      };

      it("reads the default branch as it stands for a reader, and the space gains no branch", async () => {
        const { server, open, owner } = await serve(
          "memory://acl-fork-open-reader",
        );
        try {
          const reader = await open(CAROL, forking);
          expectExists(
            (await transactSet(
              owner.harness,
              space,
              owner.sessionId,
              "of:doc",
              "second",
              2,
            )).ok,
          );

          const read = await graphQuery(
            reader.harness,
            space,
            reader.sessionId,
            "of:doc",
          );

          expect(read.ok?.entities[0]?.branch).toBe("");
          expect(read.ok?.entities[0]?.document?.value).toBe("second");
          expect(await branchNames(owner)).toEqual([""]);
        } finally {
          await server.close();
        }
      });

      it("returns `AuthorizationError` for a reader's write, and leaves the default branch as it was", async () => {
        const { server, open, owner } = await serve(
          "memory://acl-fork-open-reader-write",
        );
        try {
          const reader = await open(CAROL, forking);

          const write = await transactSet(
            reader.harness,
            space,
            reader.sessionId,
            "of:doc",
            "from the reader",
            1,
          );

          expect(write.error?.name).toBe("AuthorizationError");
          const kept = await graphQuery(
            owner.harness,
            space,
            owner.sessionId,
            "of:doc",
          );
          expect(kept.ok?.entities[0]?.document?.value).toBe("first");
        } finally {
          await server.close();
        }
      });

      it("resumes for a reader's open of its session that declares the same, and the space gains no branch", async () => {
        const { server, owner } = await serve(
          "memory://acl-fork-open-reader-resume",
        );
        try {
          const harness = await connect(server);
          const first = await openSession(harness, space, CAROL, forking);
          expectExists(first.ok);

          // A connection's challenge admits one open, so the resume arrives
          // on another.
          const again = await openSession(await connect(server), space, CAROL, {
            ...forking,
            sessionId: first.ok.sessionId,
            sessionToken: first.ok.sessionToken,
          });

          expect(again.ok).toMatchObject({
            sessionId: first.ok.sessionId,
            resumed: true,
          });
          expect(await branchNames(owner)).toEqual([""]);
        } finally {
          await server.close();
        }
      });

      it("writes to a fork for a writer, and leaves the default branch as it was", async () => {
        const { server, open, owner } = await serve(
          "memory://acl-fork-open-writer",
        );
        try {
          const writer = await open(BOB, forking);

          expectExists(
            (await transactSet(
              writer.harness,
              space,
              writer.sessionId,
              "of:doc",
              "on fork",
              1,
            )).ok,
          );

          expect(await branchNames(owner)).toEqual(["", "fork"]);
          const onFork = await graphQuery(
            writer.harness,
            space,
            writer.sessionId,
            "of:doc",
          );
          expect(onFork.ok?.entities[0]?.branch).toBe("fork");
          expect(onFork.ok?.entities[0]?.document?.value).toBe("on fork");
          const onDefault = await graphQuery(
            owner.harness,
            space,
            owner.sessionId,
            "of:doc",
          );
          expect(onDefault.ok?.entities[0]?.document?.value).toBe("first");
        } finally {
          await server.close();
        }
      });

      it("reads a writer's fork for a reader that opens after the writer", async () => {
        const { server, open } = await serve(
          "memory://acl-fork-open-reader-after-writer",
        );
        try {
          const writer = await open(BOB, forking);
          expectExists(
            (await transactSet(
              writer.harness,
              space,
              writer.sessionId,
              "of:doc",
              "on fork",
              1,
            )).ok,
          );

          const reader = await open(CAROL, forking);
          const read = await graphQuery(
            reader.harness,
            space,
            reader.sessionId,
            "of:doc",
          );

          expect(read.ok?.entities[0]?.branch).toBe("fork");
          expect(read.ok?.entities[0]?.document?.value).toBe("on fork");
        } finally {
          await server.close();
        }
      });
    });

    it("returns `ProtocolError` for a write to the access list from a session of a branch, and leaves the list the branch reads as it was", async () => {
      const { server, open, owner } = await serve("memory://acl-branch-acl");
      try {
        expectExists(
          (await request(owner.harness, {
            type: "branch.create",
            name: "fork",
            sessionId: owner.sessionId,
          })).ok,
        );
        const onFork = await open(ALICE, { branch: "fork" });

        const write = await transactSet(
          onFork.harness,
          space,
          onFork.sessionId,
          `of:${space}`,
          { [ALICE]: "OWNER", [CAROL]: "OWNER" },
          1,
        );

        expect(write.error).toMatchObject({
          name: "ProtocolError",
          message: "ACL mutations are only valid on the default branch",
        });
        const acl = await graphQuery(
          onFork.harness,
          space,
          onFork.sessionId,
          `of:${space}`,
        );
        expect(acl.ok?.entities[0]?.branch).toBe("fork");
        expect(acl.ok?.entities[0]?.document?.value).toEqual({
          [ALICE]: "OWNER",
          [BOB]: "WRITE",
          [CAROL]: "READ",
        });
      } finally {
        await server.close();
      }
    });
  });
});
