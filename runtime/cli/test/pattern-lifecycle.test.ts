// Drives the pattern-lifecycle client (lib/pattern-lifecycle.ts) against a
// stubbed memory session, so the wire contract the serving side verifies is
// exercised without a live toolshed: the arguments go without their space,
// and a refusal comes back with the server's code and message.

import { expect } from "@std/expect";
import type { MemorySpace } from "@commonfabric/memory/interface";
import type { ServerMessage } from "@commonfabric/memory/v2";
import {
  connect,
  loopback,
  type SessionOpenAuthFactory,
} from "@commonfabric/memory/v2/client";
import {
  type PatternLifecycleCall,
  Server,
} from "@commonfabric/memory/v2/server";
import { describe, it } from "@commonfabric/test-support/test";
import {
  followPieceOnServer,
  instantiatePieceOnServer,
  type LifecycleClientConfig,
  ServedLifecycleError,
  setPieceSourceOnServer,
  wireProgram,
} from "../lib/pattern-lifecycle.ts";

const SPACE_DID: MemorySpace =
  "did:key:z6MkPatternLifecycleTestSpaceAAAAAAAAAAAAAAAAAAA";

const PROGRAM = {
  main: "/main.tsx",
  mainExport: "default",
  files: [{ name: "/main.tsx", contents: "export default 1;" }],
};

/** An error shaped as the memory client raises a lifecycle refusal. */
const refusal = (code: string, message = `refused: ${code}`) =>
  Object.assign(new Error(message), {
    name: "PatternLifecycleRefusal",
    code,
  });

/** A config whose session records each call and answers with `answer`. */
const sessionConfig = (answer: () => Promise<Record<string, unknown>>) => {
  const sent: { space: MemorySpace; verb: string; body: unknown }[] = [];
  const cfg: LifecycleClientConfig = {
    session: (space, verb, body) => {
      sent.push({ space, verb, body });
      return answer() as never;
    },
  };
  return { cfg, sent };
};

describe("pattern-lifecycle client", () => {
  describe("wireProgram", () => {
    it("carries the entry, its export, the files, the source roots, and the data files, and nothing else", () => {
      const carried = wireProgram({
        ...PROGRAM,
        sourceRoots: ["/main.test.tsx"],
        dataFiles: ["/data/cities.json"],
        // A field the wire does not take.
        extra: 1,
      } as never);
      expect(carried).toEqual({
        ...PROGRAM,
        sourceRoots: ["/main.test.tsx"],
        dataFiles: ["/data/cities.json"],
      });
    });
  });

  describe("instantiatePieceOnServer", () => {
    it("carries the same creation key across explicit retries", async () => {
      const { cfg, sent } = sessionConfig(() =>
        Promise.resolve({
          pieceId: "p1",
          pattern: { identity: "i", symbol: "s" },
        })
      );
      const input = {
        space: SPACE_DID,
        program: PROGRAM,
        requestKey: "stable-request",
      };
      await instantiatePieceOnServer(cfg, input);
      await instantiatePieceOnServer(cfg, input);
      expect(
        sent.map(({ body }) => (body as { requestKey?: string }).requestKey),
      ).toEqual(["stable-request", "stable-request"]);
    });

    it("raises the server's refusal with its code and message", async () => {
      const { cfg } = sessionConfig(() =>
        Promise.reject(refusal("compile-failed", "main.tsx:1 nope"))
      );
      const failure = await instantiatePieceOnServer(cfg, {
        space: SPACE_DID,
        program: PROGRAM,
      }).then(() => undefined, (error) => error);
      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.code).toBe("compile-failed");
      expect(failure.message).toBe("main.tsx:1 nope");
    });
  });

  describe("setPieceSourceOnServer", () => {
    it("names the piece, and carries the override and the start flag only when set", async () => {
      const { cfg, sent } = sessionConfig(() =>
        Promise.resolve({
          pieceId: "p1",
          pattern: { identity: "i", symbol: "s" },
          revisionId: "r1",
          seq: 7,
          detachedOrigin: null,
        })
      );
      const receipt = await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
        repository: "https://example.invalid/repo",
      });
      expect(receipt.revisionId).toBe("r1");
      expect(receipt.seq).toBe(7);
      await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
        dangerouslyAllowIncompatibleSchema: true,
        start: false,
      });
      expect(sent).toEqual([{
        space: SPACE_DID,
        verb: "setsrc",
        body: {
          piece: "p1",
          program: PROGRAM,
          repository: "https://example.invalid/repo",
        },
      }, {
        space: SPACE_DID,
        verb: "setsrc",
        body: {
          piece: "p1",
          program: PROGRAM,
          dangerouslyAllowIncompatibleSchema: true,
          start: false,
        },
      }]);
    });

    it("carries the pin the update is proved against only when set", async () => {
      const { cfg, sent } = sessionConfig(() =>
        Promise.resolve({
          pieceId: "p1",
          pattern: { identity: "i", symbol: "s" },
          revisionId: "r1",
          seq: 7,
          detachedOrigin: null,
        })
      );
      await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
        expectedPattern: { identity: "i0", symbol: "s" },
      });
      await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
      });
      expect(sent).toEqual([{
        space: SPACE_DID,
        verb: "setsrc",
        body: {
          piece: "p1",
          program: PROGRAM,
          expectedPattern: { identity: "i0", symbol: "s" },
        },
      }, {
        space: SPACE_DID,
        verb: "setsrc",
        body: { piece: "p1", program: PROGRAM },
      }]);
    });

    it("carries a revision pin and a revision id to a deployment that takes them", async () => {
      const { cfg, sent } = sessionConfig(() =>
        Promise.resolve({
          pieceId: "p1",
          pattern: { identity: "i", symbol: "s" },
          revisionId: "cfs-r2",
          seq: 8,
          detachedOrigin: null,
        })
      );
      cfg.lifecycleFlags = () => Promise.resolve({ takesRevisions: true });
      await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
        expectedPattern: { identity: "i0", symbol: "s" },
        expectedRevision: "cfs-r1",
        revisionId: "cfs-r2",
      });
      await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
        expectedRevision: null,
      });
      expect(sent.map(({ body }) => body)).toEqual([{
        piece: "p1",
        program: PROGRAM,
        expectedPattern: { identity: "i0", symbol: "s" },
        expectedRevision: "cfs-r1",
        revisionId: "cfs-r2",
      }, {
        piece: "p1",
        program: PROGRAM,
        expectedRevision: null,
      }]);
    });

    it("refuses a revision pin as `revision-unsupported` before a scope or an origin the deployment does not take either, as `setsrc --check` does", async () => {
      const { cfg, sent } = sessionConfig(() => Promise.resolve({}));
      cfg.lifecycleFlags = () =>
        Promise.resolve({
          takesRevisions: false,
          takesScopes: false,
          takesOrigins: false,
        });

      const failure = await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        scope: "user",
        program: PROGRAM,
        origin: "system:followed.tsx",
        expectedRevision: "cfs-r1",
      }).then(() => undefined, (error) => error);

      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.code).toBe("revision-unsupported");
      expect(sent).toEqual([]);
    });

    it("refuses a revision pin as `revision-unsupported`, sending nothing, on a connection whose server does not advertise revisions, though another connection said the deployment takes them", async () => {
      // A mixed deployment: the connection the CLI asked answered that
      // `setsrc` takes revisions, and the one the update goes out on reaches a
      // server built before it did, which reads past both fields.
      const PRINCIPAL = "did:key:z6Mk-mixed-deployment-principal";
      const server = new Server({
        store: new URL(`memory://mixed-deployment-${crypto.randomUUID()}`),
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: () => PRINCIPAL,
        sessionOpenAuth: { audience: "did:key:z6Mk-mixed-deployment" },
      });
      const calls: PatternLifecycleCall[] = [];
      server.setPatternLifecycleHandler((call) => {
        calls.push(call);
        return Promise.resolve({
          ok: {
            pieceId: "p1",
            pattern: { identity: "i", symbol: "s" },
            revisionId: "a-revision-the-server-chose",
            seq: 1,
            detachedOrigin: null,
          },
        });
      });
      const older = {
        connect: (
          send: (message: ServerMessage, payload?: string) => void,
          ...rest: unknown[]
        ) =>
          (server.connect as (...args: unknown[]) => {
            receive(payload: string): Promise<void>;
            close(): void;
          })((message: ServerMessage, payload?: string) => {
            if (message.type !== "hello.ok") return send(message, payload);
            const { patternLifecycleRevisions: _, ...flags } = message.flags;
            send({ ...message, flags } as ServerMessage);
          }, ...rest),
      };
      const auth: SessionOpenAuthFactory = (_space, _session, context) => ({
        invocation: {
          aud: context.audience,
          challenge: context.challenge.value,
        },
        authorization: {},
      });
      const client = await connect({ transport: loopback(older) });
      try {
        const session = await client.mount(SPACE_DID, {}, auth);
        const cfg: LifecycleClientConfig = {
          session: (_space, verb, body, requires) =>
            session.runPatternLifecycle(verb, body, { requires }),
          lifecycleFlags: () => Promise.resolve({ takesRevisions: true }),
        };

        const failure = await setPieceSourceOnServer(cfg, {
          space: SPACE_DID,
          piece: "p1",
          program: PROGRAM,
          expectedRevision: "cfs-r1",
          revisionId: "cfs-r2",
        }).then(() => undefined, (error) => error);

        expect(failure).toBeInstanceOf(ServedLifecycleError);
        expect(failure.code).toBe("revision-unsupported");
        expect(calls).toEqual([]);
      } finally {
        await client.close();
        await server.close();
      }
    });

    it("refuses a revision pin as `revision-unsupported`, sending nothing, on a connection whose server serves no lifecycle verb, though another connection said the deployment takes revisions", async () => {
      // The connection the update goes out on advertises no lifecycle flag at
      // all. It takes revisions no more than one that advertises the verbs
      // without them, and the caller hears the same definite refusal.
      const PRINCIPAL = "did:key:z6Mk-lifecycle-less-principal";
      const server = new Server({
        store: new URL(`memory://lifecycle-less-${crypto.randomUUID()}`),
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: () => PRINCIPAL,
        sessionOpenAuth: { audience: "did:key:z6Mk-lifecycle-less" },
      });
      const calls: PatternLifecycleCall[] = [];
      server.setPatternLifecycleHandler((call) => {
        calls.push(call);
        return Promise.resolve({
          ok: {
            pieceId: "p1",
            pattern: { identity: "i", symbol: "s" },
            revisionId: "a-revision-the-server-chose",
            seq: 1,
            detachedOrigin: null,
          },
        });
      });
      const older = {
        connect: (
          send: (message: ServerMessage, payload?: string) => void,
          ...rest: unknown[]
        ) =>
          (server.connect as (...args: unknown[]) => {
            receive(payload: string): Promise<void>;
            close(): void;
          })((message: ServerMessage, payload?: string) => {
            if (message.type !== "hello.ok") return send(message, payload);
            const flags = Object.fromEntries(
              Object.entries(message.flags).filter(([flag]) =>
                !flag.startsWith("patternLifecycle")
              ),
            );
            send({ ...message, flags } as ServerMessage);
          }, ...rest),
      };
      const auth: SessionOpenAuthFactory = (_space, _session, context) => ({
        invocation: {
          aud: context.audience,
          challenge: context.challenge.value,
        },
        authorization: {},
      });
      const client = await connect({ transport: loopback(older) });
      try {
        const session = await client.mount(SPACE_DID, {}, auth);
        const cfg: LifecycleClientConfig = {
          session: (_space, verb, body, requires) =>
            session.runPatternLifecycle(verb, body, { requires }),
          lifecycleFlags: () => Promise.resolve({ takesRevisions: true }),
        };

        const failure = await setPieceSourceOnServer(cfg, {
          space: SPACE_DID,
          piece: "p1",
          program: PROGRAM,
          expectedRevision: "cfs-r1",
          revisionId: "cfs-r2",
        }).then(() => undefined, (error) => error);

        expect(failure).toBeInstanceOf(ServedLifecycleError);
        expect(failure.code).toBe("revision-unsupported");
        expect(calls).toEqual([]);
      } finally {
        await client.close();
        await server.close();
      }
    });

    it("refuses a revision pin as `revision-unsupported`, sending nothing, on a connection whose server advertises revisions but serves no lifecycle verb", async () => {
      // A server of this build with no lifecycle handler says
      // `patternLifecycle: false` beside `patternLifecycleRevisions: true`.

      const PRINCIPAL = "did:key:z6Mk-handlerless-principal";
      const server = new Server({
        store: new URL(`memory://handlerless-${crypto.randomUUID()}`),
        subscriptionRefreshDelayMs: 0,
        authorizeSessionOpen: () => PRINCIPAL,
        sessionOpenAuth: { audience: "did:key:z6Mk-handlerless" },
      });
      const auth: SessionOpenAuthFactory = (_space, _session, context) => ({
        invocation: {
          aud: context.audience,
          challenge: context.challenge.value,
        },
        authorization: {},
      });
      const client = await connect({ transport: loopback(server) });
      try {
        const session = await client.mount(SPACE_DID, {}, auth);
        expect(client.serverFlags).toMatchObject({
          patternLifecycle: false,
          patternLifecycleRevisions: true,
        });
        const cfg: LifecycleClientConfig = {
          session: (_space, verb, body, requires) =>
            session.runPatternLifecycle(verb, body, { requires }),
          lifecycleFlags: () => Promise.resolve({ takesRevisions: true }),
        };

        const failure = await setPieceSourceOnServer(cfg, {
          space: SPACE_DID,
          piece: "p1",
          program: PROGRAM,
          expectedRevision: "cfs-r1",
        }).then(() => undefined, (error) => error);

        expect(failure).toBeInstanceOf(ServedLifecycleError);
        expect(failure.code).toBe("revision-unsupported");
      } finally {
        await client.close();
        await server.close();
      }
    });

    for (
      const [server, takes] of [
        ["an older server, which does not advertise them", false],
        ["a connection that cannot ask", undefined],
      ] as const
    ) {
      it(`refuses a revision pin or a revision id as \`revision-unsupported\`, sending nothing, to ${server}`, async () => {
        const { cfg, sent } = sessionConfig(() => Promise.resolve({}));
        cfg.lifecycleFlags = () => Promise.resolve({ takesRevisions: takes });
        for (
          const extra of [{ expectedRevision: "cfs-r1" }, {
            expectedRevision: null,
          }, { revisionId: "cfs-r2" }]
        ) {
          const failure = await setPieceSourceOnServer(cfg, {
            space: SPACE_DID,
            piece: "p1",
            program: PROGRAM,
            ...extra,
          }).then(() => undefined, (error) => error);
          expect(failure).toBeInstanceOf(ServedLifecycleError);
          expect(failure.code).toBe("revision-unsupported");
          expect(failure.refused).toBe(true);
        }
        expect(sent).toEqual([]);
        // Without either, the update goes as before.
        await setPieceSourceOnServer(cfg, {
          space: SPACE_DID,
          piece: "p1",
          program: PROGRAM,
        });
        expect(sent).toHaveLength(1);
      });
    }

    it("raises the server's refusal with its code", async () => {
      const { cfg } = sessionConfig(() =>
        Promise.reject(refusal("source-moved", "the piece moved"))
      );
      const failure = await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
      }).then(() => undefined, (error) => error);
      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.code).toBe("source-moved");
    });
  });

  describe("followPieceOnServer", () => {
    it("names the piece and the origin, and carries each pin, the override, and the start flag only when set", async () => {
      const { cfg, sent } = sessionConfig(() =>
        Promise.resolve({
          pieceId: "p1",
          pattern: { identity: "i", symbol: "s" },
          origin: "system:x.tsx",
          revisionId: "r2",
        })
      );
      const receipt = await followPieceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        origin: "system:x.tsx",
      });
      expect(receipt.origin).toBe("system:x.tsx");
      expect(receipt.revisionId).toBe("r2");
      await followPieceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        origin: "system:x.tsx",
        expectedPattern: { identity: "i0", symbol: "s" },
        expectedRevision: null,
        dangerouslyAllowIncompatibleSchema: true,
        start: false,
      });
      expect(sent).toEqual([{
        space: SPACE_DID,
        verb: "follow",
        body: { piece: "p1", origin: "system:x.tsx" },
      }, {
        space: SPACE_DID,
        verb: "follow",
        body: {
          piece: "p1",
          origin: "system:x.tsx",
          expectedPattern: { identity: "i0", symbol: "s" },
          // A pin to an empty source log, which is not an absent pin.
          expectedRevision: null,
          dangerouslyAllowIncompatibleSchema: true,
          start: false,
        },
      }]);
    });

    it("refuses before sending to a deployment whose verbs take no origin, and sends where they do or it cannot tell", async () => {
      const { cfg, sent } = sessionConfig(() =>
        Promise.resolve({
          pieceId: "p1",
          pattern: { identity: "i", symbol: "s" },
          origin: "system:x.tsx",
          revisionId: "r2",
          seq: 3,
          detachedOrigin: null,
        })
      );
      let takes: boolean | undefined = false;
      const config = {
        ...cfg,
        lifecycleFlags: () => Promise.resolve({ takesOrigins: takes }),
      };
      const follow = () =>
        followPieceOnServer(config, {
          space: SPACE_DID,
          piece: "p1",
          origin: "system:x.tsx",
        });
      const setsrc = (origin?: string) =>
        setPieceSourceOnServer(config, {
          space: SPACE_DID,
          piece: "p1",
          program: PROGRAM,
          ...(origin === undefined ? {} : { origin }),
        });

      for (const refused of [follow(), setsrc("system:x.tsx")]) {
        const failure = await refused.then(() => undefined, (error) => error);
        expect(failure).toBeInstanceOf(ServedLifecycleError);
        expect(failure.code).toBe("origin-unsupported");
        expect(failure.refused).toBe(true);
      }
      expect(sent).toEqual([]);
      // An update naming no origin does not depend on the capability.
      await setsrc();
      expect(sent.map(({ verb }) => verb)).toEqual(["setsrc"]);

      takes = true;
      await follow();
      takes = undefined;
      await setsrc("system:x.tsx");
      expect(sent.map(({ verb }) => verb)).toEqual([
        "setsrc",
        "follow",
        "setsrc",
      ]);
    });

    it("sends the scope of a piece addressed at one only to a deployment whose verbs say they take it", async () => {
      const { cfg, sent } = sessionConfig(() =>
        Promise.resolve({
          pieceId: "p1",
          pattern: { identity: "i", symbol: "s" },
          origin: "system:x.tsx",
          revisionId: "r2",
          seq: 3,
          detachedOrigin: null,
          scope: "session",
        })
      );
      let takes: boolean | undefined = false;
      const config = {
        ...cfg,
        lifecycleFlags: () =>
          Promise.resolve({ takesOrigins: true, takesScopes: takes }),
      };
      const follow = () =>
        followPieceOnServer(config, {
          space: SPACE_DID,
          piece: "p1",
          scope: "session",
          origin: "system:x.tsx",
        });
      const setsrc = (scope?: "user") =>
        setPieceSourceOnServer(config, {
          space: SPACE_DID,
          piece: "p1",
          ...(scope === undefined ? {} : { scope }),
          program: PROGRAM,
        });

      // An older server reads past the scope and changes the space
      // instance, and one that cannot be asked might: neither is sent to.
      for (const answer of [false, undefined]) {
        takes = answer;
        for (const refused of [follow(), setsrc("user")]) {
          const failure = await refused.then(() => undefined, (e) => e);
          expect(failure).toBeInstanceOf(ServedLifecycleError);
          expect(failure.code).toBe("scope-unsupported");
          expect(failure.refused).toBe(true);
        }
      }
      expect(sent).toEqual([]);
      // A space piece does not depend on the capability.
      await setsrc();
      expect(sent).toEqual([{
        space: SPACE_DID,
        verb: "setsrc",
        body: { piece: "p1", program: PROGRAM },
      }]);

      takes = true;
      expect((await follow()).scope).toBe("session");
      await setsrc("user");
      expect(sent.slice(1)).toEqual([{
        space: SPACE_DID,
        verb: "follow",
        body: { piece: "p1", scope: "session", origin: "system:x.tsx" },
      }, {
        space: SPACE_DID,
        verb: "setsrc",
        body: { piece: "p1", scope: "user", program: PROGRAM },
      }]);
    });

    it("raises the server's refusal with its code, which settles the verb", async () => {
      const { cfg } = sessionConfig(() =>
        Promise.reject(refusal("origin-unreachable", "Failed to fetch: 404"))
      );
      const failure = await followPieceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        origin: "system:absent.tsx",
      }).then(() => undefined, (error) => error);
      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.code).toBe("origin-unreachable");
      expect(failure.refused).toBe(true);
    });
  });

  describe("on a memory session", () => {
    it("sends the verb on the session of its space, without the space among its arguments", async () => {
      const receipt = {
        pieceId: "p1",
        pattern: { identity: "i", symbol: "s" },
      };
      const { cfg, sent } = sessionConfig(() => Promise.resolve(receipt));
      const result = await instantiatePieceOnServer(cfg, {
        space: SPACE_DID,
        program: PROGRAM,
        requestKey: "k",
        register: true,
      });
      expect(result).toEqual(receipt);
      expect(sent).toEqual([{
        space: SPACE_DID,
        verb: "instantiate",
        body: { requestKey: "k", program: PROGRAM, register: true },
      }]);
    });

    it("throws a settled refusal when the memory server does not take the request", async () => {
      const { cfg } = sessionConfig(() =>
        Promise.reject(refusal("lifecycle-unsupported"))
      );
      const failure = await setPieceSourceOnServer(cfg, {
        space: SPACE_DID,
        piece: "p1",
        program: PROGRAM,
      }).then(() => undefined, (error) => error);
      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.code).toBe("lifecycle-unsupported");
      expect(failure.refused).toBe(true);
    });

    it("throws a settled refusal with the server's code", async () => {
      const { cfg } = sessionConfig(() =>
        Promise.reject(refusal("slug-taken", "the slug names a piece"))
      );
      const failure = await instantiatePieceOnServer(cfg, {
        space: SPACE_DID,
        program: PROGRAM,
      }).then(() => undefined, (error) => error);
      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.code).toBe("slug-taken");
      expect(failure.refused).toBe(true);
      expect(failure.message).toBe("the slug names a piece");
    });

    it("throws a settled refusal from a memory server that runs no verbs", async () => {
      const { cfg } = sessionConfig(() =>
        Promise.reject(refusal("server-execution-off"))
      );
      const failure = await instantiatePieceOnServer(cfg, {
        space: SPACE_DID,
        program: PROGRAM,
      }).then(() => undefined, (error) => error);
      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.refused).toBe(true);
    });

    it("throws an unsettled refusal for a code that leaves the outcome unknown", async () => {
      const { cfg } = sessionConfig(() => Promise.reject(refusal("internal")));
      const failure = await instantiatePieceOnServer(cfg, {
        space: SPACE_DID,
        program: PROGRAM,
      }).then(() => undefined, (error) => error);
      expect(failure).toBeInstanceOf(ServedLifecycleError);
      expect(failure.refused).toBe(false);
    });

    it("throws a lost connection as it came", async () => {
      const lost = Object.assign(new Error("socket closed"), {
        name: "ConnectionError",
      });
      const { cfg } = sessionConfig(() => Promise.reject(lost));
      const failure = await instantiatePieceOnServer(cfg, {
        space: SPACE_DID,
        program: PROGRAM,
      }).then(() => undefined, (error) => error);
      expect(failure).toBe(lost);
    });
  });

  describe("ServedLifecycleError", () => {
    describe("instance members", () => {
      describe("refused", () => {
        it("returns `true` for a code that settles the verb, and `false` for any other", () => {
          expect(new ServedLifecycleError("forbidden", "").refused).toBe(true);
          expect(new ServedLifecycleError("space-not-served", "").refused)
            .toBe(false);
          expect(new ServedLifecycleError("internal", "").refused).toBe(false);
        });
      });
    });
  });
});
