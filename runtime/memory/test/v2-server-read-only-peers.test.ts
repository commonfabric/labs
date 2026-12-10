/**
 * A person's toolshed and the deployment that reads it, each a v2 `Server`
 * over a store directory of its own (04-protocol.md §4.3.12). The person's
 * toolshed admits the provider's serving identities as delegating peers
 * that only read (`acl.isDelegatingPeer` answers `"reads"`): they read
 * as each space's owner, and change nothing there. The deployment does not
 * count the person's toolshed among its delegating class.
 */

import { Database } from "@db/sqlite";
import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";

import { type ServedRequestCall, Server } from "../v2/server.ts";
import { resolveSpaceStoreUrl } from "../v2/storage-path.ts";
import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  type GraphQueryResult,
  type HelloOkMessage,
  MEMORY_PROTOCOL,
  type ResponseMessage,
  type ServerMessage,
  type SessionDescriptor,
  type SessionEffectMessage,
  type SessionOpenAuthMetadata,
  type SessionOpenResult,
  type SessionSync,
  type SqliteDbRef,
} from "../v2.ts";
import { cfLink, table } from "../v2/sqlite/schema.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** The person's toolshed's own process identity. */
const HOLDER = "did:key:z6Mk-rop-holder";
/** The serving identity of the provider the person chose. */
const PROVIDER = "did:key:z6Mk-rop-provider";
/** Another toolshed of the provider's deployment. */
const SIBLING = "did:key:z6Mk-rop-sibling";
/** An identity nobody configured. */
const STRANGER = "did:key:z6Mk-rop-stranger";
const ALICE = "did:key:z6Mk-rop-alice";
const BOB = "did:key:z6Mk-rop-bob";
const CAROL = "did:key:z6Mk-rop-carol";
const SPACE = "did:key:z6Mk-rop-space";
const DEPLOYMENT_SPACE = "did:key:z6Mk-rop-deployment-space";
const AUDIENCE = "did:key:z6Mk-rop-audience";

type Harness = {
  messages: ServerMessage[];
  connection: ReturnType<Server["connect"]>;
  sessionOpen: SessionOpenAuthMetadata;
};

let requestCounter = 0;
const nextRequestId = (label: string): string => `${label}-${++requestCounter}`;

/**
 * Returns the next response `messages` holds, past the marker-only frames a
 * transact's verdict stages.
 */
const nextResponse = <Result>(
  messages: ServerMessage[],
): ResponseMessage<Result> => {
  while (true) {
    const message = messages.shift();
    if (message === undefined) throw new Error("expected a server message");
    if (message.type === "response") return message as ResponseMessage<Result>;
    const effect = (message as SessionEffectMessage)
      .effect as unknown as SessionSync;
    if (effect.upserts.length > 0 || effect.removes.length > 0) {
      throw new Error("skipped a sync frame with content");
    }
  }
};

/** Says `hello` on a new connection to `server`. */
const connect = async (server: Server): Promise<Harness> => {
  const messages: ServerMessage[] = [];
  const connection = server.connect((message) => messages.push(message));
  await connection.receive(encodeMemoryBoundary({
    type: "hello",
    protocol: MEMORY_PROTOCOL,
    flags: getMemoryProtocolFlags(),
  }));
  const hello = messages.shift() as HelloOkMessage;
  expect(hello.type).toBe("hello.ok");
  return { messages, connection, sessionOpen: hello.sessionOpen! };
};

/**
 * Opens a session on `space` as `principal` over a new connection, its
 * invocation carrying `proofs` when given.
 */
const open = async (
  server: Server,
  space: string,
  principal: string,
  session: SessionDescriptor = {},
  proofs?: string[],
): Promise<
  { harness: Harness; opened: ResponseMessage<SessionOpenResult> }
> => {
  const harness = await connect(server);
  await harness.connection.receive(encodeMemoryBoundary({
    type: "session.open",
    requestId: nextRequestId("open"),
    space,
    session,
    invocation: {
      iss: principal,
      aud: harness.sessionOpen.audience,
      challenge: harness.sessionOpen.challenge.value,
      ...(proofs === undefined ? {} : { prf: proofs }),
    },
  }));
  return {
    harness,
    opened: nextResponse<SessionOpenResult>(harness.messages),
  };
};

/** Sends `message` on `harness`'s session of `space` and returns the response. */
const request = async <Result>(
  harness: Harness,
  space: string,
  sessionId: string,
  message: Record<string, unknown>,
): Promise<ResponseMessage<Result>> => {
  await harness.connection.receive(encodeMemoryBoundary({
    requestId: nextRequestId(String(message.type)),
    space,
    sessionId,
    ...message,
  }));
  return nextResponse<Result>(harness.messages);
};

let localSeq = 0;

/** A commit of `operations` on `harness`'s session of `space`. */
const transact = (
  harness: Harness,
  space: string,
  sessionId: string,
  operations: Record<string, unknown>[],
) =>
  request<{ seq: number }>(harness, space, sessionId, {
    type: "transact",
    commit: {
      localSeq: ++localSeq,
      reads: { confirmed: [], pending: [] },
      operations,
    },
  });

/** A `graph.query` of `id` on `harness`'s session of `space`. */
const query = (
  harness: Harness,
  space: string,
  sessionId: string,
  id: string,
) =>
  request<GraphQueryResult>(harness, space, sessionId, {
    type: "graph.query",
    query: { roots: [{ id, selector: { path: [], schema: false } }] },
  });

const DB: SqliteDbRef = {
  id: "of:rop-db",
  tables: {
    notes: table({
      id: "integer primary key",
      author_cf_link: cfLink(),
      body: "text",
    }),
  },
};

describe("Server", () => {
  describe("with peers that only read", () => {
    let roots: string[];
    let servers: Server[];
    let peers: Set<string>;
    let served: ServedRequestCall[];
    /** The person's toolshed. */
    let holder: Server;
    /** One toolshed of the provider's deployment. */
    let deployment: Server;
    let holderStore: URL;
    let deploymentStore: URL;

    /**
     * A server over a store directory of its own, enforcing ACLs: explicit
     * ones for a deployment, as Mode A does, and not for a person's toolshed.
     */
    const newServer = (
      store: URL,
      acl: {
        delegatingDids: readonly string[];
        isDelegatingPeer: (principal: string) => boolean | "reads";
      },
      requireExplicitAcl: boolean,
    ): Server => {
      const server = new Server({
        store,
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: (message) => {
          const issuer = message.invocation?.iss;
          return typeof issuer === "string" ? issuer : undefined;
        },
        sessionOpenAuth: { audience: AUDIENCE },
        inviteHost: "https://invites.example",
        requireExplicitAcl,
        acl: { mode: "enforce", ...acl },
      });
      server.setServedRequestHandler((call) => {
        served.push(call);
        return Promise.resolve({ ok: { seq: 1, deduped: false } });
      });
      servers.push(server);
      return server;
    };

    /** Creates `space` on `server` with `acl` as its genesis access list. */
    const create = async (
      server: Server,
      space: string,
      acl: Record<string, "READ" | "WRITE" | "OWNER">,
    ): Promise<void> => {
      const { harness, opened } = await open(server, space, space);
      expect(opened.error).toBeUndefined();
      const genesis = await transact(harness, space, opened.ok!.sessionId, [
        { op: "set", id: `of:${space}`, value: { value: acl } },
      ]);
      expect(genesis.error).toBeUndefined();
    };

    /** Whether `store` holds a store for `space`. */
    const hasStore = async (store: URL, space: string): Promise<boolean> => {
      try {
        await Deno.stat(
          resolveSpaceStoreUrl(store, space as `did:key:${string}`),
        );
        return true;
      } catch (error) {
        if (error instanceof Deno.errors.NotFound) return false;
        throw error;
      }
    };

    beforeEach(async () => {
      roots = [Deno.makeTempDirSync(), Deno.makeTempDirSync()];
      servers = [];
      served = [];
      peers = new Set([PROVIDER]);
      holderStore = toFileUrl(`${roots[0]}/`);
      deploymentStore = toFileUrl(`${roots[1]}/`);
      holder = newServer(holderStore, {
        delegatingDids: [HOLDER],
        isDelegatingPeer: (principal) => peers.has(principal) && "reads",
      }, false);
      // The deployment's directory answers for its toolsheds; this predicate
      // stands for its answer once it lists the person's toolshed
      // `delegating: false`, which memory-router-start.test.ts covers. What
      // this server guards is that an identity outside its class carries
      // nothing here, whatever store it comes from.
      deployment = newServer(deploymentStore, {
        delegatingDids: [PROVIDER],
        isDelegatingPeer: (principal) => principal === SIBLING,
      }, true);
      await create(holder, SPACE, { [ALICE]: "OWNER", [BOB]: "READ" });
      const owner = await open(holder, SPACE, ALICE);
      expect(owner.opened.error).toBeUndefined();
      const written = await transact(
        owner.harness,
        SPACE,
        owner.opened.ok!.sessionId,
        [
          { op: "set", id: "of:note", value: { value: "alice's note" } },
          {
            op: "sqlite",
            db: DB,
            sql: "INSERT INTO notes (body) VALUES (?)",
            params: ["alice's row"],
          },
        ],
      );
      expect(written.error).toBeUndefined();
    });

    afterEach(async () => {
      for (const server of servers) await server.close();
      for (const root of roots) Deno.removeSync(root, { recursive: true });
    });

    describe("session.open", () => {
      it("opens a configured peer's session as the space's owner, which reads the owner's documents", async () => {
        const { harness, opened } = await open(holder, SPACE, PROVIDER, {
          actingAs: "space-owner",
        });
        expect(opened.error).toBeUndefined();

        const read = await query(
          harness,
          SPACE,
          opened.ok!.sessionId,
          "of:note",
        );

        expect(read.error).toBeUndefined();
        expect(JSON.stringify(read.ok)).toContain("alice's note");
      });

      it("refuses an identity nobody configured acting as the space's owner", async () => {
        const { opened } = await open(holder, SPACE, STRANGER, {
          actingAs: "space-owner",
        });

        expect(opened.ok).toBeUndefined();
        expect(opened.error?.name).toBe("AuthorizationError");
        expect(opened.error?.message).toContain("not a delegating principal");
      });

      it("refuses a peer's open of a space with no store here, and creates none", async () => {
        const unknown = "did:key:z6Mk-rop-unknown";

        const bound = await open(holder, unknown, PROVIDER, {
          actingAs: "space-owner",
        });
        const plain = await open(holder, unknown, PROVIDER);

        for (const { opened } of [bound, plain]) {
          expect(opened.ok).toBeUndefined();
          expect(opened.error?.name).toBe("AuthorizationError");
          expect(opened.error?.message).toContain("creates no store");
        }
        expect(await hasStore(holderStore, unknown)).toBe(false);
      });

      it("creates the store of a space its own key opens", async () => {
        const unknown = "did:key:z6Mk-rop-created";

        const { opened } = await open(holder, unknown, unknown);

        expect(opened.error).toBeUndefined();
        expect(await hasStore(holderStore, unknown)).toBe(true);
      });

      it("refuses a peer's open carrying an invitation, before redeeming it", async () => {
        const { opened } = await open(holder, SPACE, PROVIDER, {
          invite: { inviteId: "i".repeat(22), code: "c".repeat(43) },
        });

        expect(opened.ok).toBeUndefined();
        expect(opened.error?.message).toContain("redeems no invitation");
      });

      it("refuses a peer's open presenting a proof chain, before verifying it", async () => {
        const { opened } = await open(holder, SPACE, PROVIDER, {}, ["proof"]);

        expect(opened.ok).toBeUndefined();
        expect(opened.error?.message).toContain("presents no proof chain");
      });

      it("refuses the bound session's next request once its principal is no longer configured", async () => {
        const { harness, opened } = await open(holder, SPACE, PROVIDER, {
          actingAs: "space-owner",
        });
        const sessionId = opened.ok!.sessionId;
        const before = await query(harness, SPACE, sessionId, "of:note");

        peers.delete(PROVIDER);
        const after = await query(harness, SPACE, sessionId, "of:note");

        expect(before.error).toBeUndefined();
        expect(after.ok).toBeUndefined();
        expect(after.error?.name).toBe("SessionRevokedError");
      });
    });

    describe("served", () => {
      it("refuses a peer's `served` request with `forbidden`, without calling the handler", async () => {
        const { harness, opened } = await open(holder, SPACE, PROVIDER, {
          actingAs: "space-owner",
        });

        const response = await request(harness, SPACE, opened.ok!.sessionId, {
          type: "served",
          kind: "commit",
          body: { eventId: "e-1" },
        });

        expect(response.error).toMatchObject({
          name: "ServedRequestRefusal",
          code: "forbidden",
        });
        expect(response.error?.message).toContain("only reads");
        expect(served).toEqual([]);
      });

      it("calls the handler for the holder's own identity", async () => {
        const { harness, opened } = await open(holder, SPACE, HOLDER, {
          actingAs: "space-owner",
        });

        const response = await request(harness, SPACE, opened.ok!.sessionId, {
          type: "served",
          kind: "commit",
          body: { eventId: "e-1" },
        });

        expect(response.error).toBeUndefined();
        expect(served.map((call) => call.principal)).toEqual([HOLDER]);
      });
    });

    describe("transact", () => {
      it("refuses a peer's write where the access list grants `*` WRITE, and admits another principal's", async () => {
        const space = "did:key:z6Mk-rop-open-space";
        await create(holder, space, { [ALICE]: "OWNER", "*": "WRITE" });
        const write = async (principal: string) => {
          const session = await openFor(holder, space, principal);
          return await transact(session.harness, space, session.sessionId, [
            { op: "set", id: "of:doc", value: { value: principal } },
          ]);
        };

        const peer = await write(PROVIDER);
        const anyone = await write(CAROL);

        expect(peer.ok).toBeUndefined();
        expect(peer.error?.name).toBe("AuthorizationError");
        expect(peer.error?.message).toContain("only reads");
        expect(anyone.error).toBeUndefined();
      });

      it("refuses a peer's removal of its own access-list entry", async () => {
        const space = "did:key:z6Mk-rop-self-removal";
        await create(holder, space, { [ALICE]: "OWNER", [PROVIDER]: "READ" });
        const peer = await openFor(holder, space, PROVIDER);

        const refused = await transact(peer.harness, space, peer.sessionId, [
          {
            op: "set",
            id: `of:${space}`,
            value: { value: { [ALICE]: "OWNER" } },
          },
        ]);

        expect(refused.ok).toBeUndefined();
        expect(refused.error?.message).toContain("only reads");
      });

      it("refuses a bound peer's write, which the owner's own session makes", async () => {
        const peer = await openFor(holder, SPACE, PROVIDER, "space-owner");
        const owner = await openFor(holder, SPACE, ALICE);
        const write = (session: { harness: Harness; sessionId: string }) =>
          transact(session.harness, SPACE, session.sessionId, [
            { op: "set", id: "of:note", value: { value: "changed" } },
          ]);

        const refused = await write(peer);
        const admitted = await write(owner);

        expect(refused.error?.message).toContain("only reads");
        expect(admitted.error).toBeUndefined();
      });
    });

    describe("space.invite", () => {
      it("refuses a peer's invitation request with `AuthorizationError`", async () => {
        await create(holder, "did:key:z6Mk-rop-listed", {
          [ALICE]: "OWNER",
          [PROVIDER]: "READ",
        });
        const peer = await openFor(holder, "did:key:z6Mk-rop-listed", PROVIDER);

        const refused = await request(
          peer.harness,
          "did:key:z6Mk-rop-listed",
          peer.sessionId,
          {
            type: "space.invite",
            invite: { operation: "list", body: {} },
          },
        );

        expect(refused.error?.name).toBe("AuthorizationError");
        expect(refused.error?.message).toContain("only reads");
      });
    });

    describe("sqlite.query", () => {
      const select = (
        session: { harness: Harness; sessionId: string },
        reader: string,
      ) =>
        request<{ rows: unknown[] }>(
          session.harness,
          SPACE,
          session.sessionId,
          {
            type: "sqlite.query",
            db: DB,
            sql: "SELECT body FROM notes",
            reader: { principal: reader },
          },
        );

      it("answers a peer's query carrying a reader the access list grants READ", async () => {
        const peer = await openFor(holder, SPACE, PROVIDER, "space-owner");

        const answered = await select(peer, BOB);

        expect(answered.error).toBeUndefined();
        expect(answered.ok?.rows).toEqual([{ body: "alice's row" }]);
      });

      it("refuses a peer's query carrying a reader the access list grants nothing", async () => {
        const peer = await openFor(holder, SPACE, PROVIDER, "space-owner");

        const refused = await select(peer, CAROL);

        expect(refused.ok).toBeUndefined();
        expect(refused.error?.name).toBe("AuthorizationError");
      });

      it("refuses a reader carried by a principal outside the delegating class", async () => {
        const reader = await openFor(holder, SPACE, BOB);

        const refused = await select(reader, BOB);

        expect(refused.error?.message).toContain(
          "requires a delegating principal",
        );
      });
    });

    describe("sqlite.register-disk-source", () => {
      let diskPath: string;

      beforeEach(() => {
        diskPath = Deno.makeTempFileSync({ suffix: ".sqlite" });
        const database = new Database(diskPath);
        database.exec("CREATE TABLE lookup (value TEXT)");
        database.close();
      });

      afterEach(() => {
        Deno.removeSync(diskPath);
      });

      const register = (session: { harness: Harness; sessionId: string }) =>
        request<{ id: string }>(session.harness, SPACE, session.sessionId, {
          type: "sqlite.register-disk-source",
          id: "of:connector-db",
          path: diskPath,
        });

      it("registers a disk source for the owner, whose key is no service DID", async () => {
        // On a person's toolshed under server execution, the holder's own key
        // is a space's owner but no service DID; it registers the disk
        // sources its connectors write.
        const owner = await openFor(holder, SPACE, ALICE);

        const registered = await register(owner);

        expect(registered.error).toBeUndefined();
      });

      it("refuses a peer's registration with `AuthorizationError`", async () => {
        const peer = await openFor(holder, SPACE, PROVIDER, "space-owner");

        const refused = await register(peer);

        expect(refused.ok).toBeUndefined();
        expect(refused.error?.name).toBe("AuthorizationError");
      });
    });

    describe("the deployment", () => {
      it("refuses a bound session's commit once the directory lists its toolshed `delegating: false`", async () => {
        roots.push(Deno.makeTempDirSync());
        let delegates = true;
        const server = newServer(toFileUrl(`${roots.at(-1)}/`), {
          delegatingDids: [PROVIDER],
          isDelegatingPeer: (principal) => delegates && principal === SIBLING,
        }, true);
        await create(server, DEPLOYMENT_SPACE, {
          [ALICE]: "OWNER",
          [SIBLING]: "WRITE",
        });
        const sibling = await openFor(
          server,
          DEPLOYMENT_SPACE,
          SIBLING,
          "space-owner",
        );

        delegates = false;
        const refused = await transact(
          sibling.harness,
          DEPLOYMENT_SPACE,
          sibling.sessionId,
          [{ op: "set", id: "of:note", value: { value: "sibling's note" } }],
        );

        expect(refused.ok).toBeUndefined();
        expect(refused.error?.name).toBe("SessionRevokedError");
      });

      it("refuses the person's toolshed acting as an owner, and opens its own sibling's session", async () => {
        await create(deployment, DEPLOYMENT_SPACE, { [ALICE]: "OWNER" });

        const person = await open(deployment, DEPLOYMENT_SPACE, HOLDER, {
          actingAs: "space-owner",
        });
        const sibling = await open(deployment, DEPLOYMENT_SPACE, SIBLING, {
          actingAs: "space-owner",
        });

        expect(person.opened.error?.message).toContain(
          "not a delegating principal",
        );
        expect(sibling.opened.error).toBeUndefined();
      });

      it("refuses the person's toolshed's `served` request, and calls the handler for its sibling's", async () => {
        await create(deployment, DEPLOYMENT_SPACE, {
          [ALICE]: "OWNER",
          [HOLDER]: "READ",
        });
        const send = async (principal: string, actingAs?: "space-owner") => {
          const session = await openFor(
            deployment,
            DEPLOYMENT_SPACE,
            principal,
            actingAs,
          );
          return await request(
            session.harness,
            DEPLOYMENT_SPACE,
            session.sessionId,
            { type: "served", kind: "commit", body: { eventId: "e-1" } },
          );
        };

        const person = await send(HOLDER);
        const sibling = await send(SIBLING, "space-owner");

        expect(person.error).toMatchObject({ code: "forbidden" });
        expect(sibling.error).toBeUndefined();
        expect(served.map((call) => call.principal)).toEqual([SIBLING]);
      });
    });
  });
});
/**
 * Opens a session on `space` as `principal`, bound to the space's owner when
 * `actingAs` says so, and fails the test when it is refused.
 */
async function openFor(
  server: Server,
  space: string,
  principal: string,
  actingAs?: "space-owner",
): Promise<{ harness: Harness; sessionId: string }> {
  const { harness, opened } = await open(
    server,
    space,
    principal,
    actingAs === undefined ? {} : { actingAs },
  );
  expect(opened.error).toBeUndefined();
  return { harness, sessionId: opened.ok!.sessionId };
}
