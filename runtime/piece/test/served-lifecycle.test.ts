// The served lifecycle verbs, end to end: a serving host over a real
// in-process memory server runs each verb on the space's serving runtime,
// and a client runtime opened afterwards reads what the verb left in the
// store. What is pinned is the store's state, never the serving runtime's
// own view of it.

import { expect } from "@std/expect";
import { entityRefToString } from "@commonfabric/data-model/cell-rep";
import { createSession, Identity, type Session } from "@commonfabric/identity";
import {
  streamEntriesDocId,
  type StreamEventEntry,
} from "@commonfabric/memory/v2";
import type { DID, MemorySpace } from "@commonfabric/memory/interface";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  type Cell,
  entityIdFrom,
  getPatternIdentityRef,
  getPatternSource,
  getPieceReconciliation,
  getPieceSourceRevisions,
  type NormalizedFullLink,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import type { ExecutorHost } from "@commonfabric/runner/executor/host";
import { observeCompilerStackDemandsForTestingOnly } from "@commonfabric/runner/for-testing-only";
import { LifecycleVerbFailure } from "@commonfabric/runner/executor/lifecycle-verb";
import {
  type ServingMemoryServer,
  startServingMemoryServer,
} from "@commonfabric/runner/executor/serving-memory-server.deno";
import { EmulatedStorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { loadVerifiedSourceClosure } from "../../runner/src/compilation-cache/cell-cache.ts";
import { watchMetaReads } from "../../runner/test/support/watch-meta-reads.ts";
import { PiecesController } from "../src/ops/pieces-controller.ts";
import {
  buildServedLifecycleVerb,
  servedLifecycleRunner,
} from "../src/ops/served-lifecycle-verbs.ts";
import { pieceId } from "../src/piece-id.ts";
import { resolveSlugTargetCell } from "../src/slugs.ts";
import {
  completeServedRegistration,
  confirmServedFollow,
  confirmServedInstantiate,
  confirmServedRegistration,
  confirmServedSetSource,
  eventFailedDurably,
  finishServedRegistration,
  prepareServedRegistration,
  readServedInstantiateReceipt,
  servedFollowPieceSource,
  type ServedFollowPreparation,
  type ServedFollowReceipt,
  type ServedFollowRequest,
  type ServedInstance,
  servedInstantiatePiece,
  type ServedInstantiateReceipt,
  ServedLifecycleRefusal,
  type ServedPatternSource,
  servedPrepareFollow,
  type ServedRegistrationPreparation,
  servedSetPieceSource,
  type ServedSetSourceRequest,
  servedUploadPattern,
} from "../src/ops/served-lifecycle.ts";

const spaceSigner = await Identity.fromPassphrase("served lifecycle space");
const space = spaceSigner.did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase(
  "served lifecycle service",
);
const aliceSigner = await Identity.fromPassphrase("served lifecycle alice");

function programOf(contents: string): RuntimeProgram {
  return { main: "/main.tsx", files: [{ name: "/main.tsx", contents }] };
}

/** One optional input, one output. */
const BASE_PROGRAM = programOf([
  "import { NAME, pattern } from 'commonfabric';",
  "export default pattern<{ seed?: string }, { label: string }>(",
  "  ({ seed }) => ({",
  "    [NAME]: 'Served lifecycle',",
  "    label: seed ?? 'unset',",
  "  }),",
  ");",
  "",
].join("\n"));

const BROKEN_PROGRAM = programOf(
  "import { pattern } from 'commonfabric';\nexport default pattern<{}, {}>(() => ({ label: undefinedName }));\n",
);

/** A release of `BASE_PROGRAM`'s contract, as a patterns route serves it. */
const RELEASED_SOURCE = [
  "import { NAME, pattern } from 'commonfabric';",
  "export default pattern<{ seed?: string }, { label: string }>(",
  "  ({ seed }) => ({",
  "    [NAME]: 'Served lifecycle',",
  "    label: seed ?? 'released',",
  "  }),",
  ");",
  "",
].join("\n");

/** `BASE_PROGRAM` with its `seed` argument narrowed to a number. */
const NUMERIC_SEED_PROGRAM = programOf([
  "import { NAME, pattern } from 'commonfabric';",
  "export default pattern<{ seed?: number }, { label: string }>(",
  "  ({ seed }) => ({",
  "    [NAME]: 'Served lifecycle',",
  "    label: seed === undefined ? 'unset' : String(seed),",
  "  }),",
  ");",
  "",
].join("\n"));

/** A piece publishing a `value` of either type. */
const UNION_VALUE_PROGRAM = programOf([
  "import { pattern } from 'commonfabric';",
  "export default pattern<{}, { value: number | string }>(() => ({",
  "  value: 1,",
  "}));",
  "",
].join("\n"));

/** A piece publishing a numeric `value`. */
const NUMBER_VALUE_PROGRAM = programOf([
  "import { pattern } from 'commonfabric';",
  "export default pattern<{}, { value: number }>(() => ({",
  "  value: 1,",
  "}));",
  "",
].join("\n"));

/** A piece whose argument's fields are `input`, passing `value` on. */
function modedProgram(input: string): RuntimeProgram {
  return programOf([
    "import { pattern } from 'commonfabric';",
    `interface Input { ${input} }`,
    "export default pattern<Input>(({ value }) => ({ value }));",
    "",
  ].join("\n"));
}

/**
 * A handler whose write is authorized by its own module, over a field it
 * binds — the shape a source update must carry writer authority across.
 */
function authorizedWriterProgram(version: string): RuntimeProgram {
  return {
    main: "/app/main.tsx",
    files: [
      {
        name: "/app/main.tsx",
        contents: `/// <cts-enable />
import {
  handler,
  pattern,
  Writable,
  WriteAuthorizedBy,
} from "commonfabric";
import { revision } from "../shared/revision.ts";

const setName = handler<
  { name: string },
  { name: Writable<string> }
>((event, state) => {
  state.name.set(revision + ":" + event.name);
});

export default pattern<{ seed?: string }>(() => {
  const name = new Writable<
    WriteAuthorizedBy<string, typeof setName>
  >("initial").for("name");
  return { name, setName: setName({ name }) };
});
`,
      },
      {
        name: "/shared/revision.ts",
        contents: `/// <cts-enable />
export const revision = ${JSON.stringify(version)};
`,
      },
    ],
  };
}

describe("served lifecycle verbs", () => {
  let serving: ServingMemoryServer;
  let server: MemoryV2Server.Server;
  let host: ExecutorHost;
  let session: Session;
  let cleanups: Array<() => Promise<void>>;

  beforeEach(async () => {
    serving = await startServingMemoryServer({
      apiUrl: new URL(import.meta.url),
      serviceIdentity: serviceSigner,
      policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
      // The verbs below are closures over the host, which a loop in a
      // worker cannot take.
      worker: false,
    });
    server = serving.server;
    host = serving.host.host!;
    session = createSession({
      identity: serviceSigner,
      spaceDid: space as DID,
    });
    cleanups = [];
  });

  afterEach(async () => {
    await host.close();
    for (const cleanup of cleanups.reverse()) await cleanup();
    await serving.close();
  });

  /** A client's view of the space, opened as alice after the verb ran. */
  const clientPieces = async (): Promise<PiecesController> => {
    const manager = EmulatedStorageManager.connectTo(server, {
      as: aliceSigner,
    });
    const runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: manager,
      experimental: { serverExecution: true },
    });
    cleanups.push(async () => {
      await runtime.dispose();
      await manager.close();
    });
    const pieces = new PiecesController(session, runtime, {
      deferSpaceCellSync: true,
    });
    await pieces.ready;
    return pieces;
  };

  const served = <T>(
    name: string,
    run: (pieces: PiecesController) => Promise<T>,
    confirm?: (runtime: Runtime, receipt: T) => Promise<void>,
  ): Promise<T> =>
    host.runLifecycleVerb(space, {
      name,
      run: (runtime) =>
        run(
          new PiecesController(session, runtime, { deferSpaceCellSync: true }),
        ),
      ...(confirm === undefined ? {} : { confirm }),
    });

  const instantiate = (
    source: ServedPatternSource,
    argument?: object,
    naming: {
      slug?: string;
      force?: boolean;
      register?: boolean;
      requestKey?: string;
    } = {},
  ) =>
    served(
      "instantiate",
      (pieces) =>
        servedInstantiatePiece(pieces, {
          source,
          ...(argument === undefined ? {} : { argument }),
          ...naming,
          actingUser: aliceSigner.did(),
        }),
      (runtime, receipt) =>
        confirmServedInstantiate(runtime, space, receipt, aliceSigner.did()),
    );

  /**
   * A piece whose `scope` instance for alice runs `program`, its space
   * instance holding none, and the instance a served verb names for alice.
   * The fixture sets the instance up from alice's own runtime, since no
   * served verb creates a scoped piece.
   */
  const scopedPiece = async (
    program: RuntimeProgram,
    scope: ServedInstance["scope"],
  ) => {
    const pieces = await clientPieces();
    const runtime = pieces.runtime;
    const pattern = await runtime.patternManager.compilePattern(program, {
      space,
    });
    const id = runtime.getCell(space, `scoped-${crypto.randomUUID()}`)
      .getAsNormalizedFullLink().id;
    await runtime.runSynced(
      runtime.getCellFromEntityId(space, id, [], undefined, undefined, scope),
      pattern,
      {},
    );
    const instance: ServedInstance = {
      scope,
      identity: scope === "user" ? { principal: aliceSigner.did() } : {
        principal: aliceSigner.did(),
        sessionId: runtime.scopeKeyIdentity.sessionId,
      },
    };
    /** The pattern alice's runtime reads at the instance, after a pull. */
    const readPattern = async () => {
      const cell = runtime.getCellFromEntityId(
        space,
        id,
        [],
        undefined,
        undefined,
        scope,
      );
      await cell.pull();
      return getPatternIdentityRef(cell);
    };
    return {
      id,
      instance,
      readPattern,
      pattern: runtime.patternManager.getArtifactEntryRef(pattern)!,
    };
  };

  /** The pattern the space instance of `id` holds, read by a fresh client. */
  const spacePattern = async (id: string) => {
    const reader = await clientPieces();
    const cell = reader.runtime.getCellFromEntityId(space, id);
    await cell.sync();
    return getPatternIdentityRef(cell);
  };

  /**
   * A value-link slot to `pieceId`, written from alice's runtime: the
   * address a piece stored into another piece's list or object is reached
   * by, which redirects to the piece and carries no pattern of its own.
   */
  const slotTo = async (pieceId: string): Promise<string> => {
    const pieces = await clientPieces();
    const piece = await pieces.get(pieceId, false);
    const slot = pieces.runtime.getCell(
      space,
      `served lifecycle slot ${crypto.randomUUID()}`,
    );
    const write = await pieces.runtime.editWithRetry((tx) =>
      slot.withTx(tx).set(piece.getCell().getAsLink())
    );
    expect(write.error).toBeUndefined();
    return entityRefToString(slot.entityId);
  };

  const refusalOf = async (work: Promise<unknown>) => {
    try {
      await work;
    } catch (error) {
      expect(error).toBeInstanceOf(ServedLifecycleRefusal);
      return error as ServedLifecycleRefusal;
    }
    throw new Error("expected a refusal");
  };

  describe("instantiate", () => {
    it("refuses registration without a matching durable creation record", async () => {
      const created = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      const pieces = await clientPieces();
      const missing = { ...created, requestKey: "absent-creation" };
      for (const phase of ["prepare", "finish"] as const) {
        await expect(
          phase === "prepare"
            ? prepareServedRegistration(pieces, missing, aliceSigner.did())
            : finishServedRegistration(
              pieces,
              { receipt: missing },
              aliceSigner.did(),
              {},
            ),
        )
          .rejects.toThrow("Could not retain the registration");
      }
      const record = pieces.runtime.getCell(pieces.getSpace(), {
        purpose: "piece-instantiation-receipt",
        principal: aliceSigner.did(),
        requestKey: missing.requestKey,
      });
      expect(await record.pull()).toBeUndefined();
      const other = await instantiate({ program: BASE_PROGRAM });
      await expect(
        prepareServedRegistration(pieces, {
          ...created,
          pieceId: other.pieceId,
        }, aliceSigner.did()),
      )
        .rejects.toThrow("Could not retain the registration");
      expect(await pieces.getDefaultPattern(false)).toBeUndefined();
    });

    it("retains a recoverable failure when the root has no registration handler", async () => {
      const root = await instantiate({ program: BASE_PROGRAM });
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      const pieces = await clientPieces();
      await pieces.linkDefaultPattern(
        (await pieces.get(root.pieceId)).getCell(),
      );
      const prepared = await prepareServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
      );
      expect(prepared.delivery).toBeUndefined();
      expect(prepared.error).toBe(
        "The default pattern has no addPiece handler",
      );
      const failed = await finishServedRegistration(
        pieces,
        prepared,
        aliceSigner.did(),
        {},
      );
      expect(failed.registration.status).toBe("failed");
      expect(failed.registration.terminal).toBeUndefined();
      await confirmServedRegistration(
        pieces.runtime,
        space,
        failed,
        aliceSigner.did(),
      );
      await expect(confirmServedRegistration(pieces.runtime, space, {
        ...failed,
        requestKey: "unknown-creation",
      }, aliceSigner.did())).rejects.toThrow(
        "Registration receipt was not retained",
      );
      await expect(confirmServedRegistration(pieces.runtime, space, {
        ...failed,
        registration: { status: "handled" },
      }, aliceSigner.did())).rejects.toThrow(
        "Registration outcome was not retained",
      );
      await expect(confirmServedRegistration(pieces.runtime, space, {
        ...failed,
        registration: { ...failed.registration, terminal: true },
      }, aliceSigner.did())).rejects.toThrow(
        "Registration outcome was not retained",
      );
    });

    it("leaves skipped registration unchanged and refuses completion inside a serving wave", async () => {
      const skipped = await instantiate({ program: BASE_PROGRAM });
      const pieces = await clientPieces();
      const prepared = await prepareServedRegistration(
        pieces,
        skipped,
        aliceSigner.did(),
      );
      expect(
        await finishServedRegistration(pieces, prepared, aliceSigner.did(), {}),
      ).toEqual(skipped);
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      await expect(
        served(
          "unsafe-completion",
          (controller) =>
            completeServedRegistration(controller, pending, aliceSigner.did()),
        ),
      )
        .rejects.toThrow(
          "Registration completion requires a client runtime outside the serving wave",
        );
      const incomplete = await finishServedRegistration(
        pieces,
        { receipt: pending },
        aliceSigner.did(),
        {},
      );
      expect(incomplete.registration.error).toBe(
        "Registration has no delivery plan",
      );
      expect(incomplete.registration.terminal).toBeUndefined();
    });

    it("retries a terminal registration failure after repair without creating another piece", async () => {
      const rootReceipt = await instantiate({
        program: programOf(`
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {blocked: Writable<boolean>, panels: Writable<Writable<unknown>[]>}>(
  ({piece}, {blocked, panels}) => { if (blocked.get()) throw new Error("Registration blocked"); panels.addUnique(piece); },
);
export default pattern(() => {
  const blocked = new Writable(true);
  const panels = new Writable<Writable<unknown>[]>([]);
  return { blocked, panels, pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({blocked, panels}) };
});
`),
      });
      const pieces = await clientPieces();
      const root = await pieces.get(rootReceipt.pieceId);
      // The registration below runs the root's handler in this runtime, and
      // the test writes the root's `blocked` through this cell: `get()`
      // loads the piece's document alone, so the result is loaded here.
      await root.getCell().sync();
      await pieces.linkDefaultPattern(root.getCell());
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      const events: string[] = [];
      const options = {
        append: async (
          { stream, eventId, piece }: {
            stream: NormalizedFullLink;
            eventId: string;
            piece: Cell<unknown>;
          },
        ) => {
          events.push(eventId);
          await server.commitDelegatedAppend({
            targetSpace: stream.space,
            targetStream: streamEntriesDocId(stream),
            targetStreamLink: stream,
            eventId,
            payload: { piece: piece.getAsLink() },
            actingPrincipal: aliceSigner.did(),
            actingSession: aliceSigner.did(),
            capabilityRef: `stream-append:${streamEntriesDocId(stream)}`,
            sessionId: `repair:${crypto.randomUUID()}`,
            localSeq: 1,
          });
        },
      };
      const failed = await completeServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
        options,
      );
      expect(failed.registration.status).toBe("failed");
      const repair = await pieces.runtime.editWithRetry((tx) =>
        root.getCell().withTx(tx).key("blocked").set(false)
      );
      expect(repair.error).toBeUndefined();
      const retried = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
        requestKey: pending.requestKey,
      });
      const [handled, concurrent] = await Promise.all([
        completeServedRegistration(pieces, retried, aliceSigner.did(), options),
        completeServedRegistration(pieces, retried, aliceSigner.did(), options),
      ]);
      expect(handled.registration.status).toBe("handled");
      expect(concurrent.registration.status).toBe("handled");
      expect(handled.pieceId).toBe(pending.pieceId);
      expect(events.length).toBe(3);
      expect(events[0]).not.toBe(events[1]);
      expect(events[1]).toBe(events[2]);
      const registry = await pieces.getRegisteredPieces();
      expect(registry.length).toBe(1);
    });

    it("retries a committed no-op registration after repair without creating another piece", async () => {
      const rootReceipt = await instantiate({
        program: programOf(`
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {blocked: Writable<boolean>, panels: Writable<Writable<unknown>[]>}>(
  ({piece}, {blocked, panels}) => { if (blocked.get()) return; panels.addUnique(piece); },
);
export default pattern(() => {
  const blocked = new Writable(true);
  const panels = new Writable<Writable<unknown>[]>([]);
  return { blocked, panels, pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({blocked, panels}) };
});
`),
      });
      const pieces = await clientPieces();
      const root = await pieces.get(rootReceipt.pieceId);
      // The registration below runs the root's handler in this runtime, and
      // the test writes the root's `blocked` through this cell: `get()`
      // loads the piece's document alone, so the result is loaded here.
      await root.getCell().sync();
      await pieces.linkDefaultPattern(root.getCell());
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      const events: string[] = [];
      const options = {
        append: async (
          { stream, eventId, piece }: {
            stream: NormalizedFullLink;
            eventId: string;
            piece: Cell<unknown>;
          },
        ) => {
          events.push(eventId);
          await server.commitDelegatedAppend({
            targetSpace: stream.space,
            targetStream: streamEntriesDocId(stream),
            targetStreamLink: stream,
            eventId,
            payload: { piece: piece.getAsLink() },
            actingPrincipal: aliceSigner.did(),
            actingSession: aliceSigner.did(),
            capabilityRef: `stream-append:${streamEntriesDocId(stream)}`,
            sessionId: `repair:${crypto.randomUUID()}`,
            localSeq: 1,
          });
        },
      };
      const appended = Promise.withResolvers<void>();
      const releaseAcknowledgment = Promise.withResolvers<void>();
      const uncertainCompletion = completeServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
        {
          append: async (input: Parameters<typeof options.append>[0]) => {
            await options.append(input);
            appended.resolve();
            await releaseAcknowledgment.promise;
            throw new Error("Lost delayed append acknowledgment");
          },
        },
      );
      await appended.promise;
      const failed = await completeServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
        options,
      ).finally(() => releaseAcknowledgment.resolve());
      const uncertain = await uncertainCompletion;
      expect(uncertain.registration.terminal).toBe(true);
      expect(failed.registration.status).toBe("failed");
      expect(failed.registration.error).toBe(
        "The addPiece handler committed without registering the piece",
      );
      const repair = await pieces.runtime.editWithRetry((tx) =>
        root.getCell().withTx(tx).key("blocked").set(false)
      );
      expect(repair.error).toBeUndefined();
      const retried = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
        requestKey: pending.requestKey,
      });
      const [handled, concurrent] = await Promise.all([
        completeServedRegistration(pieces, retried, aliceSigner.did(), options),
        completeServedRegistration(pieces, retried, aliceSigner.did(), options),
      ]);
      expect(handled.registration.status).toBe("handled");
      expect(handled.registration.attempt).toBe(1);
      expect(concurrent.registration.status).toBe("handled");
      expect(handled.pieceId).toBe(pending.pieceId);
      expect(events.length).toBe(4);
      expect(events[0]).toBe(events[1]);
      expect(events[1]).not.toBe(events[2]);
      expect(events[2]).toBe(events[3]);
      const registry = await pieces.getRegisteredPieces();
      expect(registry.length).toBe(1);
    });

    for (
      const mode of [
        "client event",
        "trusted delegated ingress",
        "lost append acknowledgment",
      ]
    ) {
      const delegated = mode !== "client event";
      it(`registers through the computed root action using ${mode}`, async () => {
        // The root records the principal its `addPiece` acts for.
        const rootReceipt = await instantiate({
          program: programOf(`
import { computed, currentPrincipal, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>, adder: Writable<string>}>(
  ({piece}, {panels, adder}) => { panels.addUnique(piece); adder.set(currentPrincipal() ?? ""); },
);
const removePiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>}>(
  ({piece}, {panels}) => { panels.set(panels.get().filter(member => !member.equals(piece))); },
);
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  const adder = new Writable<string>("");
  return { panels, adder, pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels, adder}), removePiece: removePiece({panels}) };
});
`),
        });
        const pieces = await clientPieces();
        const root = await pieces.get(rootReceipt.pieceId);
        // The registration below runs the root's handler in this runtime:
        // `get()` loads the piece's document alone, so the result is
        // loaded here.
        await root.getCell().sync();
        await pieces.linkDefaultPattern(root.getCell());
        const pending = await instantiate(
          { program: BASE_PROGRAM },
          undefined,
          { register: true },
        );
        let appends = 0;
        const options = delegated
          ? {
            append: async (
              { stream, eventId, piece }: {
                stream: NormalizedFullLink;
                eventId: string;
                piece: Cell<unknown>;
              },
            ) => {
              appends++;
              await server.commitDelegatedAppend({
                targetSpace: stream.space,
                targetStream: streamEntriesDocId(stream),
                targetStreamLink: stream,
                eventId,
                payload: { piece: piece.getAsLink() },
                actingPrincipal: aliceSigner.did(),
                actingSession: aliceSigner.did(),
                capabilityRef: `stream-append:${streamEntriesDocId(stream)}`,
                sessionId: `lifecycle-test:${crypto.randomUUID()}`,
                localSeq: 1,
              });
              if (mode === "lost append acknowledgment" && appends === 1) {
                throw new Error("Lost append acknowledgment");
              }
            },
          }
          : {};
        const created = await completeServedRegistration(
          pieces,
          pending,
          aliceSigner.did(),
          options,
        );
        if (mode === "client event") {
          expect(created.registration.error).toBeUndefined();
        }
        const retried = await instantiate(
          { program: BASE_PROGRAM },
          undefined,
          { requestKey: pending.requestKey, register: true },
        );
        expect(
          (await completeServedRegistration(
            pieces,
            retried,
            aliceSigner.did(),
            options,
          )).registration,
        ).toMatchObject({ status: "handled" });
        if (delegated) {
          expect(appends).toBe(mode === "lost append acknowledgment" ? 2 : 1);
        }
        expect(created.registration.status).toBe(
          mode === "lost append acknowledgment" ? "failed" : "handled",
        );
        const panels = root.getCell().asSchema({
          type: "object",
          required: ["panels"],
          properties: {
            panels: {
              type: "array",
              items: { type: "unknown", asCell: ["cell"] },
            },
          },
        }).key("panels");
        await panels.pull();
        expect(panels.get().length).toBe(1);
        expect(
          panels.key(0).resolveAsCell().equals(
            pieces.runtime.getCellFromEntityId(
              space,
              entityIdFrom(created.pieceId),
            ),
          ),
        ).toBe(true);
        expect(
          await root.getCell().asSchema({
            type: "object",
            properties: { adder: { type: "string" } },
          }).key("adder").pull(),
        ).toBe(aliceSigner.did());
        expect(await pieces.remove(created.pieceId)).toBe(true);
        await panels.pull();
        expect(panels.get().length).toBe(0);
      });
    }

    it("confirms only the caller's retained creation identity and original receipt", async () => {
      const created = await instantiate({ program: BASE_PROGRAM }, undefined, {
        slug: "original",
      });
      const other = await instantiate({ program: BASE_PROGRAM });
      const pieces = await clientPieces();
      for (
        const altered of [
          { ...created, requestKey: "missing-creation" },
          { ...created, pieceId: other.pieceId },
          { ...created, slug: "changed" },
          { ...created, pattern: { ...created.pattern, symbol: "other" } },
          { ...created, pattern: { ...created.pattern, identity: "other" } },
        ]
      ) {
        await expect(
          confirmServedInstantiate(
            pieces.runtime,
            space,
            altered,
            aliceSigner.did(),
          ),
        )
          .rejects.toThrow("Creation receipt was not retained");
      }
      await expect(
        confirmServedInstantiate(
          pieces.runtime,
          space,
          created,
          serviceSigner.did(),
        ),
      )
        .rejects.toThrow("Creation receipt was not retained");
    });

    it("resumes failed creation registration after a legitimate source update", async () => {
      const pending = await instantiate({ program: BASE_PROGRAM }, {
        seed: "retained",
      }, {
        requestKey: "registration-after-setsrc",
        register: true,
      });
      const pieces = await clientPieces();
      const failed = await completeServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
      );
      expect(failed.registration.status).toBe("failed");
      const successor = programOf(
        BASE_PROGRAM.files[0]!.contents.replace(
          "Served lifecycle",
          "Updated lifecycle",
        ),
      );
      const { ref } = await served(
        "upload",
        (controller) => servedUploadPattern(controller, successor),
      );
      await served(
        "setsrc",
        (controller) =>
          servedSetPieceSource(controller, {
            pieceId: pending.pieceId,
            pattern: ref,
            actingUser: aliceSigner.did(),
          }),
        (runtime, receipt) => confirmServedSetSource(runtime, space, receipt),
      );
      const rootReceipt = await instantiate({
        program: programOf(`
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>}>(
  ({piece}, {panels}) => { panels.addUnique(piece); },
);
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  return { panels, pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels}) };
});
`),
      });
      const root = await pieces.get(rootReceipt.pieceId);
      await pieces.linkDefaultPattern(root.getCell());
      const replay = await instantiate({ program: BASE_PROGRAM }, {
        seed: "replacement refused",
      }, {
        requestKey: pending.requestKey,
        register: true,
      });
      expect(replay.pieceId).toBe(pending.pieceId);
      expect(replay.pattern).toEqual(pending.pattern);
      const handled = await completeServedRegistration(
        pieces,
        replay,
        aliceSigner.did(),
      );
      expect(handled.registration.status).toBe("handled");
      const updated = await (await clientPieces()).get(pending.pieceId);
      expect(getPatternIdentityRef(updated.getCell())).toEqual(ref);
      const argument = pieces.getArgument<{ seed: string }>(updated.getCell());
      await argument.sync();
      expect(argument.get().seed).toBe("retained");
      const registry = await pieces.getRegisteredPieces();
      expect(registry.map((piece) => piece.id)).toEqual([pending.pieceId]);
    });

    it("retries one request key without creating another piece or resetting its argument", async () => {
      const first = await instantiate({ program: BASE_PROGRAM }, {
        seed: "first",
      }, {
        requestKey: "same-creation",
      });
      const second = await instantiate({ program: BASE_PROGRAM }, {
        seed: "retry",
      }, {
        requestKey: "same-creation",
      });
      expect(second.pieceId).toBe(first.pieceId);
      const pieces = await clientPieces();
      const piece = await pieces.get(first.pieceId, false);
      const argument = pieces.getArgument<{ seed: string }>(piece.getCell());
      await argument.sync();
      expect(argument.get().seed).toBe("first");
    });

    it("answers a later client the receipt its request key left, and nothing for another key or caller", async () => {
      const receipt = await instantiate({ program: BASE_PROGRAM }, {
        seed: "first",
      }, {
        requestKey: "read-back",
      });
      const pieces = await clientPieces();

      expect(
        await readServedInstantiateReceipt(
          pieces,
          "read-back",
          aliceSigner.did(),
        ),
      ).toEqual(receipt);
      expect(
        await readServedInstantiateReceipt(
          pieces,
          "never-sent",
          aliceSigner.did(),
        ),
      ).toBeUndefined();
      expect(
        await readServedInstantiateReceipt(
          pieces,
          "read-back",
          (await Identity.generate()).did(),
        ),
      ).toBeUndefined();
    });

    it("creates a piece a later client reads with the pattern pointer and argument the verb wrote", async () => {
      const receipt = await instantiate({ program: BASE_PROGRAM }, {
        seed: "planted",
      });
      expect(receipt.pattern.symbol).toBe("default");

      const pieces = await clientPieces();
      const piece = await pieces.get(receipt.pieceId);
      expect(getPatternIdentityRef(piece.getCell())).toEqual(receipt.pattern);
      const argument = pieces.getArgument<{ seed?: string }>(piece.getCell());
      await argument.sync();
      expect(argument.get()).toEqual({ seed: "planted" });
      expect(getPieceSourceRevisions(piece.getCell())).toHaveLength(1);
      expect(host.stats().lifecycleVerbs).toEqual({ runs: 1, failures: 0 });
    });

    it("takes a pattern an earlier upload left in the space", async () => {
      const { ref } = await served(
        "upload",
        (pieces) => servedUploadPattern(pieces, BASE_PROGRAM),
      );
      const receipt = await instantiate({ pattern: ref });
      expect(receipt.pattern).toEqual(ref);
      const pieces = await clientPieces();
      const piece = await pieces.get(receipt.pieceId);
      expect(getPatternIdentityRef(piece.getCell())).toEqual(ref);
    });

    it("refuses a pattern the space does not hold", async () => {
      const refusal = await refusalOf(instantiate({
        pattern: { identity: "no-such-identity", symbol: "default" },
      }));
      expect(refusal.code).toBe("pattern-not-found");
    });

    it("throws the loader's failure, not a `pattern-not-found` refusal, when loading a held pattern throws", async () => {
      const { ref } = await served(
        "upload",
        (pieces) => servedUploadPattern(pieces, BASE_PROGRAM),
      );
      const failure = await served("instantiate", async (pieces) => {
        const patternManager = pieces.runtime.patternManager;
        const load = patternManager.loadPatternByIdentity;
        patternManager.loadPatternByIdentity = () =>
          Promise.reject(new Error("the closure read failed"));
        try {
          return await servedInstantiatePiece(pieces, {
            source: { pattern: ref },
            actingUser: aliceSigner.did(),
          });
        } finally {
          patternManager.loadPatternByIdentity = load;
        }
      }).then(() => {
        throw new Error("expected the load to fail");
      }, (error) => error);
      // The wire names a refusal by this name; under any other, the client
      // sees `internal`.
      expect(failure).not.toBeInstanceOf(ServedLifecycleRefusal);
      expect(failure.name).toBe("Error");
      expect(failure.message).toBe("the closure read failed");

      const refusal = await refusalOf(
        instantiate({ pattern: { identity: ref.identity, symbol: "absent" } }),
      );
      expect(refusal.code).toBe("pattern-not-found");
      expect((await instantiate({ pattern: ref })).pattern).toEqual(ref);
    });

    it("claims the slug with the creation, refuses a taken name, and takes it under force", async () => {
      const first = await instantiate({ program: BASE_PROGRAM }, undefined, {
        slug: "named-piece",
      });
      expect(first.slug).toBe("named-piece");
      const pieces = await clientPieces();
      expect(pieceId(await resolveSlugTargetCell(pieces, "named-piece")))
        .toBe(first.pieceId);

      const refusal = await refusalOf(
        instantiate({ program: BASE_PROGRAM }, undefined, {
          slug: "named-piece",
        }),
      );
      expect(refusal.code).toBe("slug-taken");
      expect(refusal.message).toContain("nothing was created");

      const taken = await instantiate({ program: BASE_PROGRAM }, undefined, {
        slug: "named-piece",
        force: true,
      });
      // A client opened after the forced claim: the earlier one holds the
      // name's document from before it moved.
      const later = await clientPieces();
      expect(pieceId(await resolveSlugTargetCell(later, "named-piece")))
        .toBe(taken.pieceId);
    });

    it("refuses to register a piece in a space with no root", async () => {
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      const pieces = await clientPieces();
      const receipt = await completeServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
      );
      expect(receipt.registration.status).toBe("failed");
      expect(receipt.registration.error).toContain("no default pattern");
      expect(receipt.pieceId).toBe(pending.pieceId);
      const retried = await instantiate({ program: BASE_PROGRAM }, undefined, {
        requestKey: pending.requestKey,
        register: true,
      });
      expect(retried.pieceId).toBe(pending.pieceId);
    });

    it("refuses, as `compile-failed`, a program whose default export is not a pattern", async () => {
      const refusal = await refusalOf(served(
        "upload",
        (pieces) =>
          servedUploadPattern(
            pieces,
            programOf("export default { label: 'not a pattern' };\n"),
          ),
      ));
      expect(refusal.code).toBe("compile-failed");
      expect(refusal.message).toBe(
        "the compiled source has no pattern identity",
      );
      const { ref } = await served(
        "upload",
        (pieces) => servedUploadPattern(pieces, BASE_PROGRAM),
      );
      expect(ref.symbol).toBe("default");
    });

    it("refuses a pattern the space holds the closure of under another export", async () => {
      const { ref } = await served(
        "upload",
        (pieces) => servedUploadPattern(pieces, BASE_PROGRAM),
      );
      const refusal = await refusalOf(
        instantiate({ pattern: { identity: ref.identity, symbol: "absent" } }),
      );
      expect(refusal.code).toBe("pattern-not-found");
      expect(refusal.message).toBe(
        `pattern ${ref.identity}#absent is not held by the space`,
      );
      expect((await instantiate({ pattern: ref })).pattern).toEqual(ref);
    });

    it("refuses an argument setup cannot store, creating nothing under its request key", async () => {
      // JSON can name `__proto__` as an ordinary key, which the runtime
      // reserves.
      const refusal = await refusalOf(
        instantiate(
          { program: BASE_PROGRAM },
          JSON.parse('{ "__proto__": { "seed": "smuggled" } }'),
          { requestKey: "unstorable-argument" },
        ),
      );
      expect(refusal.code).toBe("setup-failed");
      expect(refusal.message).toContain("`__proto__`");
      const pieces = await clientPieces();
      expect(
        await readServedInstantiateReceipt(
          pieces,
          "unstorable-argument",
          aliceSigner.did(),
        ),
      ).toBeUndefined();

      const created = await instantiate({ program: BASE_PROGRAM }, {
        seed: "stored",
      }, { requestKey: "unstorable-argument" });
      const piece = await (await clientPieces()).get(created.pieceId, false);
      expect(getPatternIdentityRef(piece.getCell())).toEqual(created.pattern);
    });

    it("returns one receipt to concurrent requests under one request key, whatever program each sent", async () => {
      // Both requests read no receipt before either commits, so whichever
      // commits second finds the first's receipt inside its transaction and
      // sets nothing up.
      const pieces = await clientPieces();
      const request = (requestKey: string, program: RuntimeProgram) =>
        servedInstantiatePiece(pieces, {
          source: { program },
          requestKey,
          actingUser: aliceSigner.did(),
        });

      const [first, second] = await Promise.all([
        request("concurrent-creation", BASE_PROGRAM),
        request("concurrent-creation", programOf(RELEASED_SOURCE)),
      ]);

      expect(second).toEqual(first);
      const reader = await clientPieces();
      const piece = await reader.get(first.pieceId, false);
      expect(getPatternIdentityRef(piece.getCell())).toEqual(first.pattern);
      const other = await request("another-creation", BASE_PROGRAM);
      expect(other.pieceId).not.toBe(first.pieceId);
    });

    it("retains a terminal failure when the root's handler throws on a client event", async () => {
      const rootReceipt = await instantiate({
        program: programOf(`
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>}>(
  () => { throw new Error("Registration blocked"); },
);
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  return { panels, pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels}) };
});
`),
      });
      const pieces = await clientPieces();
      await pieces.linkDefaultPattern(
        (await pieces.get(rootReceipt.pieceId)).getCell(),
      );
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });

      const failed = await completeServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
      );

      expect(failed.registration).toMatchObject({
        status: "failed",
        attempt: 0,
        terminal: true,
      });
      expect(failed.registration.error).toContain("Registration blocked");
      await confirmServedRegistration(
        pieces.runtime,
        space,
        failed,
        aliceSigner.did(),
      );
      expect(await pieces.getRegisteredPieces()).toEqual([]);
    });

    it("returns the handled receipt, with no delivery, to a registration prepared from a stale pending one", async () => {
      const rootReceipt = await instantiate({
        program: programOf(`
import { computed, handler, pattern, Writable } from "commonfabric";
const addPiece = handler<{piece: Writable<unknown>}, {panels: Writable<Writable<unknown>[]>}>(
  ({piece}, {panels}) => { panels.addUnique(piece); },
);
export default pattern(() => {
  const panels = new Writable<Writable<unknown>[]>([]);
  return { panels, pieceRegistry: computed(() => panels.get().map(piece => piece)), addPiece: addPiece({panels}) };
});
`),
      });
      const pieces = await clientPieces();
      await pieces.linkDefaultPattern(
        (await pieces.get(rootReceipt.pieceId)).getCell(),
      );
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      const handled = await completeServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
      );
      expect(handled.registration.status).toBe("handled");

      const prepared = await prepareServedRegistration(
        pieces,
        pending,
        aliceSigner.did(),
      );

      expect(prepared).toEqual({ receipt: handled });
      expect(
        await finishServedRegistration(pieces, prepared, aliceSigner.did(), {}),
      ).toEqual(handled);
      // The handled outcome retained supersedes the pending one asked about.
      await confirmServedRegistration(
        pieces.runtime,
        space,
        pending,
        aliceSigner.did(),
      );
      expect((await pieces.getRegisteredPieces()).map((piece) => piece.id))
        .toEqual([pending.pieceId]);
    });

    it("does not confirm a retained creation receipt whose piece holds no pattern", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const pieces = await clientPieces();
      const runtime = pieces.runtime;
      // The receipt a creation retains, for a piece setup never wrote.
      const requestKey = "receipt-without-piece";
      const orphan: ServedInstantiateReceipt = {
        requestKey,
        registration: { status: "skipped" },
        pieceId: entityRefToString(
          runtime.getCell(space, {
            purpose: "piece-instantiation",
            principal: aliceSigner.did(),
            requestKey,
          }).entityId,
        ),
        pattern: created.pattern,
      };
      const write = await runtime.editWithRetry((tx) =>
        runtime.getCell(space, {
          purpose: "piece-instantiation-receipt",
          principal: aliceSigner.did(),
          requestKey,
        }).withTx(tx).set(orphan)
      );
      expect(write.error).toBeUndefined();

      await expect(
        confirmServedInstantiate(runtime, space, orphan, aliceSigner.did()),
      ).rejects.toThrow(
        `piece ${orphan.pieceId} has no pattern: the creation did not commit`,
      );
      await confirmServedInstantiate(
        runtime,
        space,
        created,
        aliceSigner.did(),
      );
    });

    it("refuses a program that does not compile, naming the failure", async () => {
      const refusal = await refusalOf(instantiate({ program: BROKEN_PROGRAM }));
      expect(refusal.code).toBe("compile-failed");
      expect(refusal.message).toContain("undefinedName");
      expect(host.stats().lifecycleVerbs).toEqual({ runs: 1, failures: 1 });
    });
  });

  describe("eventFailedDurably()", () => {
    const entry = (
      eventId: string,
      outcome: Partial<StreamEventEntry>,
    ): StreamEventEntry => ({
      eventId,
      stream: { id: "of:stream", path: ["addPiece"] },
      ...outcome,
    });
    const recording = (...entries: StreamEventEntry[]) => ({
      pull: () => Promise.resolve({ entries }),
    });

    it("returns `true` for an event recorded dropped, needing attention, or in an error", async () => {
      for (
        const outcome of [
          { status: "dropped" as const, reason: "expired" },
          { status: "needs-attention" as const },
          { error: "handler threw" },
        ]
      ) {
        expect(
          await eventFailedDurably(
            recording(entry("other", {}), entry("delivered", outcome)),
            "delivered",
          ),
        ).toBe(true);
      }
    });

    it("returns `false` for a consequenced event, one not recorded, and one whose outcome cannot be read", async () => {
      expect(
        await eventFailedDurably(
          recording(
            entry("delivered", { consequenced: true }),
            entry("other", { error: "handler threw" }),
          ),
          "delivered",
        ),
      ).toBe(false);
      expect(
        await eventFailedDurably(
          { pull: () => Promise.resolve({}) },
          "delivered",
        ),
      ).toBe(false);
      expect(
        await eventFailedDurably(
          { pull: () => Promise.reject(new Error("session lost")) },
          "delivered",
        ),
      ).toBe(false);
    });
  });

  describe("descriptors", () => {
    it("retains completed timings and refusal identity when compilation fails", async () => {
      const runner = servedLifecycleRunner(host, serviceSigner);
      const failure = await runner.runLifecycleVerb(space, {
        name: "upload",
        request: { program: BROKEN_PROGRAM },
      }).then(() => {
        throw new Error("expected compilation to fail");
      }, (error) => error);
      expect(failure).toBeInstanceOf(LifecycleVerbFailure);
      expect(failure.code).toBe("compile-failed");
      expect(failure.name).toBe("ServedLifecycleRefusal");
      expect(failure.timings.map((timing: { phase: string }) => timing.phase))
        .toEqual([
          "upload.session",
          "upload.queue",
          "upload.run",
        ]);
    });

    it("runs the verbs their descriptors name through the host, and demands the piece's root when asked", async () => {
      const runner = servedLifecycleRunner(host, serviceSigner);
      const uploaded = await runner.runLifecycleVerb(space, {
        name: "upload",
        request: { program: authorizedWriterProgram("v1") },
      });
      const ref = uploaded.receipt as { identity: string; symbol: string };
      expect(ref.symbol).toBe("default");
      // A verb without a confirm times its commit from the end of its run.
      expect(uploaded.timings.map((timing) => timing.phase)).toEqual([
        "upload.session",
        "upload.queue",
        "upload.run",
        "upload.commit",
      ]);
      const creation = await runner.runLifecycleVerb(space, {
        name: "instantiate",
        request: {
          source: { pattern: ref },
          actingUser: aliceSigner.did(),
          start: true,
        },
      });
      const created = creation.receipt as {
        pieceId: string;
        pattern: { identity: string };
      };
      expect(created.pattern).toEqual(ref);
      // Asked to start, the verb names the piece's root as warm demand.
      const root = `of:${created.pieceId.replace(/^of:/, "")}`;
      expect(host.spaceServer(space)?.warmDemandIds.has(root)).toBe(true);
      expect(creation.timings.map((timing) => timing.phase)).toEqual([
        "instantiate.session",
        "instantiate.queue",
        "instantiate.run",
        "instantiate.commit",
        "instantiate.confirm",
      ]);
      for (const { ms } of creation.timings) {
        expect(Number.isInteger(ms) && ms >= 0).toBe(true);
      }
      const successor = (await runner.runLifecycleVerb(space, {
        name: "upload",
        request: { program: authorizedWriterProgram("v2") },
      })).receipt as { identity: string; symbol: string };
      const replaced = (await runner.runLifecycleVerb(space, {
        name: "setsrc",
        request: {
          pieceId: created.pieceId,
          pattern: successor,
          actingUser: aliceSigner.did(),
          start: false,
        },
      })).receipt as { pieceId: string; pattern: { identity: string } };
      expect(replaced.pieceId).toBe(created.pieceId);
      expect(replaced.pattern.identity).toBe(successor.identity);
      const pieces = await clientPieces();
      const piece = await pieces.get(created.pieceId);
      expect(getPatternIdentityRef(piece.getCell())).toEqual(successor);
    });

    it("prepares and finishes a registration from descriptors, carrying the preparation's error into the receipt", async () => {
      const runner = servedLifecycleRunner(host, serviceSigner);
      const root = await instantiate({ program: BASE_PROGRAM });
      const pending = await instantiate({ program: BASE_PROGRAM }, undefined, {
        register: true,
      });
      const pieces = await clientPieces();
      await pieces.linkDefaultPattern(
        (await pieces.get(root.pieceId)).getCell(),
      );
      const prepared = (await runner.runLifecycleVerb(space, {
        name: "registration-prepare",
        request: { receipt: pending, actingUser: aliceSigner.did() },
      })).receipt as ServedRegistrationPreparation;
      expect(prepared.error).toBe(
        "The default pattern has no addPiece handler",
      );
      const finished = (await runner.runLifecycleVerb(space, {
        name: "registration-finish",
        request: { prepared, actingUser: aliceSigner.did(), outcome: {} },
      })).receipt as ServedInstantiateReceipt;
      expect(finished.registration.status).toBe("failed");
    });

    it("refuses to build a verb from a descriptor it does not know", () => {
      expect(() =>
        buildServedLifecycleVerb(
          space,
          { name: "frobnicate", request: {} } as never,
          createSession({ identity: serviceSigner, spaceDid: space as DID }),
        )
      ).toThrow('no served lifecycle verb is named "frobnicate"');
    });
  });

  describe("setsrc", () => {
    // The served source update commits its setup transaction directly to
    // the store, outside the cycle's wave, so the update's module authority
    // registers from a durable verdict on the serving runtime and a later
    // runtime reads it from the stored closure.

    // A program is uploaded as a verb of its own, the way the route does
    // it, so its closure is durable before the update reads it.
    const patternOf = async (source: ServedPatternSource) =>
      source.pattern ?? (await served(
        "upload",
        (pieces) => servedUploadPattern(pieces, source.program),
      )).ref;

    const setSource = async (
      pieceId: string,
      source: ServedPatternSource,
      options: Omit<
        ServedSetSourceRequest,
        "pieceId" | "pattern" | "actingUser"
      > = {},
    ) => {
      const pattern = await patternOf(source);
      return await served(
        "setsrc",
        (pieces) =>
          servedSetPieceSource(pieces, {
            pieceId,
            pattern,
            ...options,
            actingUser: aliceSigner.did(),
          }),
        (runtime, receipt) => confirmServedSetSource(runtime, space, receipt),
      );
    };

    it("asks for no compiler to move a piece onto a pattern the space holds compiled", async () => {
      const created = await instantiate({
        program: authorizedWriterProgram("v1"),
      });
      const candidate = await patternOf({
        program: authorizedWriterProgram("v2"),
      });
      let demands = 0;

      const receipt = await served(
        "setsrc",
        async (pieces) => {
          const stop = observeCompilerStackDemandsForTestingOnly(() =>
            demands++
          );
          try {
            return await servedSetPieceSource(pieces, {
              pieceId: created.pieceId,
              pattern: candidate,
              actingUser: aliceSigner.did(),
            });
          } finally {
            stop();
          }
        },
        (runtime, receipt) => confirmServedSetSource(runtime, space, receipt),
      );

      expect(receipt.pattern).toEqual(candidate);
      expect(demands).toBe(0);
    });

    it("replaces the source a later client reads, with the revision the receipt names, and authorizes the successor over the predecessor", async () => {
      const created = await instantiate({
        program: authorizedWriterProgram("v1"),
      });
      const candidate = await patternOf({
        program: authorizedWriterProgram("v2"),
      });
      // Registered on the serving runtime from the committed transaction:
      // read inside the verb, before the cycle's wave could commit.
      let granted: boolean | undefined;
      const receipt = await served(
        "setsrc",
        async (pieces) => {
          const receipt = await servedSetPieceSource(pieces, {
            pieceId: created.pieceId,
            pattern: candidate,
            actingUser: aliceSigner.did(),
          });
          granted = pieces.runtime.grantsModuleDelegation(
            space,
            receipt.pattern.identity,
            created.pattern.identity,
          );
          return receipt;
        },
        (runtime, receipt) => confirmServedSetSource(runtime, space, receipt),
      );
      expect(receipt.pieceId).toBe(created.pieceId);
      expect(receipt.pattern.identity).not.toBe(created.pattern.identity);
      expect(receipt.seq).toBeGreaterThan(0);
      expect(receipt.detachedOrigin).toBeNull();
      expect(granted).toBe(true);

      const pieces = await clientPieces();
      const piece = await pieces.get(receipt.pieceId);
      expect(getPatternIdentityRef(piece.getCell())).toEqual(receipt.pattern);
      const revisions = getPieceSourceRevisions(piece.getCell());
      expect(revisions.at(-1)?.revisionId).toBe(receipt.revisionId);
      expect(revisions.at(-1)?.pattern).toEqual(receipt.pattern);
      // The stored closure carries the delegation a fresh runtime registers
      // from.
      const tx = pieces.runtime.edit();
      try {
        const closure = await loadVerifiedSourceClosure(
          pieces.runtime,
          space,
          receipt.pattern.identity,
          tx,
        );
        expect(
          closure?.get(receipt.pattern.identity)?.delegatedModuleIdentities,
        ).toContain(created.pattern.identity);
      } finally {
        tx.abort();
      }
      expect(host.stats().lifecycleVerbs).toEqual({ runs: 3, failures: 0 });
    });

    it("refuses a source whose argument schema is not backward compatible, and applies it under the dangerous override", async () => {
      // Created without a seed, so the stored argument satisfies either
      // schema and only the declared contract stands between the two.
      const created = await instantiate({ program: BASE_PROGRAM });
      const refusal = await refusalOf(
        setSource(created.pieceId, { program: NUMERIC_SEED_PROGRAM }),
      );
      expect(refusal.code).toBe("incompatible");
      expect(refusal.message).toContain("not backward compatible");
      const unchanged = await clientPieces();
      expect(
        getPatternIdentityRef((await unchanged.get(created.pieceId)).getCell()),
      ).toEqual(created.pattern);

      const receipt = await setSource(
        created.pieceId,
        { program: NUMERIC_SEED_PROGRAM },
        { dangerouslyAllowIncompatibleSchema: true },
      );
      const pieces = await clientPieces();
      expect(
        getPatternIdentityRef((await pieces.get(created.pieceId)).getCell()),
      ).toEqual(receipt.pattern);
    });

    it("refuses as `incompatible` a source that does not fit a link the stored argument holds", async () => {
      // `value` publishes `number | string`; the candidate's new `mode`
      // takes a number alone. The schemas are compatible, so only the
      // retained link's check refuses.
      const linked = await instantiate({ program: UNION_VALUE_PROGRAM });
      const created = await instantiate(
        { program: modedProgram("value: number;") },
        { value: 4 },
      );
      // Written as a client that bypasses the piece's projection writes
      // it: a link carrying its schema.
      const client = await clientPieces();
      const value = (await (await client.get(linked.pieceId)).result
        .getCell()).key("value");
      const input = await (await client.get(created.pieceId)).input.getCell();
      const write = await client.runtime.editWithRetry((tx) => {
        input.withTx(tx).key("mode").setRawUntyped(value.getAsLink({
          base: input,
          includeSchema: true,
        }));
      });
      expect(write.error).toBeUndefined();
      await client.synced();

      const refusal = await refusalOf(
        setSource(created.pieceId, {
          program: modedProgram("value: number; mode?: number;"),
        }),
      );

      expect(refusal.code).toBe("incompatible");
      expect(refusal.message).toMatch(
        /^piece source is incompatible with retained input: /,
      );
      const unchanged = await clientPieces();
      expect(
        getPatternIdentityRef((await unchanged.get(created.pieceId)).getCell()),
      ).toEqual(created.pattern);
    });

    it("refuses as `setup-failed`, not `incompatible`, when reading a retained link's producer schema fails, and applies once the read succeeds", async () => {
      const linked = await instantiate({ program: NUMBER_VALUE_PROGRAM });
      const created = await instantiate(
        { program: modedProgram("value: number;") },
        { value: 4 },
      );
      const client = await clientPieces();
      const producer = await (await client.get(linked.pieceId)).result
        .getCell();
      const producerId = producer.getAsNormalizedFullLink().id;
      const value = producer.key("value");
      const input = await (await client.get(created.pieceId)).input.getCell();
      const write = await client.runtime.editWithRetry((tx) => {
        input.withTx(tx).key("mode").setRawUntyped(value.getAsLink({
          base: input,
          includeSchema: true,
        }));
      });
      expect(write.error).toBeUndefined();
      await client.synced();

      const candidate = modedProgram("value: number; mode?: number;");
      const readFailure = "the producer's result schema could not be read";
      const unwatch = watchMetaReads("schema", (address) => {
        if (address.id === producerId) throw new Error(readFailure);
      });
      let refusal: { code: string; message: string };
      try {
        refusal = await refusalOf(
          setSource(created.pieceId, { program: candidate }),
        );
      } finally {
        unwatch();
      }

      expect(refusal.code).toBe("setup-failed");
      expect(refusal.message).toContain(readFailure);
      const unchanged = await clientPieces();
      expect(
        getPatternIdentityRef((await unchanged.get(created.pieceId)).getCell()),
      ).toEqual(created.pattern);

      const applied = await setSource(created.pieceId, { program: candidate });
      expect(applied.pattern).not.toEqual(created.pattern);
    });

    it("refuses a piece the space does not hold, and an address that names none", async () => {
      const refusal = await refusalOf(
        setSource("no-such-piece", { program: BASE_PROGRAM }),
      );
      expect(refusal.code).toBe("piece-not-found");
      const malformed = await refusalOf(
        setSource("", { program: BASE_PROGRAM }),
      );
      expect(malformed.code).toBe("piece-not-found");
    });

    it("refuses an update proved against a pattern the piece is no longer on", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const refusal = await refusalOf(
        setSource(created.pieceId, { program: BASE_PROGRAM }, {
          expectedPattern: { identity: "elsewhere", symbol: "default" },
        }),
      );
      expect(refusal.code).toBe("source-moved");
    });

    it("appends the revision under the id the request chose, refuses a stale revision pin as `source-moved` and a held id as `revision-exists`", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const reader = await clientPieces();
      const read = getPieceSourceRevisions(
        (await reader.get(created.pieceId)).getCell(),
      ).at(-1)?.revisionId ?? null;

      const receipt = await setSource(created.pieceId, {
        program: BASE_PROGRAM,
      }, { expectedRevision: read, revisionId: "cfs-served-1" });
      expect(receipt.revisionId).toBe("cfs-served-1");

      const stale = await refusalOf(
        setSource(created.pieceId, { program: BASE_PROGRAM }, {
          expectedRevision: read,
          revisionId: "cfs-served-2",
        }),
      );
      expect(stale.code).toBe("source-moved");
      expect(stale.message).toContain("cfs-served-1");

      const held = await refusalOf(
        setSource(created.pieceId, { program: BASE_PROGRAM }, {
          revisionId: "cfs-served-1",
        }),
      );
      expect(held.code).toBe("revision-exists");

      const pieces = await clientPieces();
      const log = getPieceSourceRevisions(
        (await pieces.get(created.pieceId)).getCell(),
      );
      expect(log.at(-1)?.revisionId).toBe("cfs-served-1");
      expect(log.map((revision) => revision.revisionId)).not.toContain(
        "cfs-served-2",
      );
    });

    it("refuses a pattern the space does not hold", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const refusal = await refusalOf(
        setSource(created.pieceId, {
          pattern: { identity: "no-such-identity", symbol: "default" },
        }),
      );
      expect(refusal.code).toBe("pattern-not-found");
    });

    it("records the origin the update names, so the piece follows it from then on", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const receipt = await setSource(
        created.pieceId,
        { program: programOf(RELEASED_SOURCE) },
        { origin: "system:followed.tsx" },
      );
      expect(receipt.origin).toBe("system:followed.tsx");
      expect(receipt.detachedOrigin).toBeNull();

      const pieces = await clientPieces();
      const cell = (await pieces.get(created.pieceId)).getCell();
      expect(getPatternIdentityRef(cell)).toEqual(receipt.pattern);
      expect(getPatternSource(cell)).toBe("system:followed.tsx");
      expect(getPieceSourceRevisions(cell).at(-1)).toMatchObject({
        revisionId: receipt.revisionId,
        operation: "edit",
        origin: "system:followed.tsx",
      });
    });

    it("confirms only the pattern, revision and origin the piece holds", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const receipt = await setSource(
        created.pieceId,
        { program: programOf(RELEASED_SOURCE) },
        { origin: "system:followed.tsx" },
      );
      const { runtime } = await clientPieces();
      await confirmServedSetSource(runtime, space, receipt);

      for (
        const altered of [
          { ...receipt, pattern: { ...receipt.pattern, symbol: "other" } },
          { ...receipt, pattern: created.pattern },
          { ...receipt, revisionId: "no-such-revision" },
          { ...receipt, origin: "system:numeric.tsx" },
        ]
      ) {
        await expect(confirmServedSetSource(runtime, space, altered))
          .rejects.toThrow("the source update did not commit");
      }
    });

    it("refuses an origin no piece can follow, and leaves the piece as it was", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const refusal = await refusalOf(
        setSource(
          created.pieceId,
          { program: programOf(RELEASED_SOURCE) },
          { origin: "https://source.test/pattern.tsx" },
        ),
      );
      expect(refusal.code).toBe("origin-unreachable");
      const pieces = await clientPieces();
      const cell = (await pieces.get(created.pieceId)).getCell();
      expect(getPatternIdentityRef(cell)).toEqual(created.pattern);
      expect(getPatternSource(cell)).toBeUndefined();
    });

    it("leaves a client with server execution on able to change a user-scoped piece's source itself", async () => {
      // What `cf piece setsrc` does for a piece addressed at a scope, which
      // the served verb, taking the piece's id alone, cannot address.
      const pieces = await clientPieces();
      const runtime = pieces.runtime;
      const pattern = await runtime.patternManager.compilePattern(
        BASE_PROGRAM,
        { space },
      );
      const id = runtime.getCell(space, "a user-scoped piece")
        .getAsNormalizedFullLink().id;
      await runtime.runSynced(
        runtime.getCellFromEntityId(
          space,
          id,
          [],
          undefined,
          undefined,
          "user",
        ),
        pattern,
        {},
      );
      const piece = await pieces.get(id, false, undefined, "user");

      const receipt = await piece.setPattern(programOf(RELEASED_SOURCE));

      expect(receipt.refresh).toEqual({ status: "completed" });
      const reader = await clientPieces();
      const read = await reader.get(id, false, undefined, "user");
      expect(getPatternIdentityRef(read.getCell())).toEqual(receipt.ref);
    });

    for (const scope of ["user", "session"] as const) {
      it(`replaces the source of a ${scope}-scoped piece on the requester's instance, leaving the space instance alone`, async () => {
        const { id, instance, readPattern, pattern } = await scopedPiece(
          BASE_PROGRAM,
          scope,
        );
        const candidate = await patternOf({
          program: programOf(RELEASED_SOURCE),
        });

        const receipt = await served(
          "setsrc",
          (pieces) =>
            servedSetPieceSource(pieces, {
              pieceId: id,
              instance,
              pattern: candidate,
              actingUser: aliceSigner.did(),
            }),
          (runtime, receipt) =>
            confirmServedSetSource(runtime, space, receipt, instance),
        );

        expect(receipt.scope).toBe(scope);
        expect(receipt.pattern).toEqual(candidate);
        expect(receipt.pattern).not.toEqual(pattern);
        expect(await readPattern()).toEqual(candidate);
        expect(await spacePattern(id)).toBeUndefined();
      });
    }

    it("refuses a space address that redirects to a user instance, changing neither instance", async () => {
      // The served verb opens the space address it is given. A slot there
      // that links to alice's user instance would otherwise open that
      // instance as the serving runtime's own, outside the instance the
      // request named and the receipt reports.
      const { id, readPattern, pattern } = await scopedPiece(
        BASE_PROGRAM,
        "user",
      );
      const pieces = await clientPieces();
      const slot = pieces.runtime.getCell(space, "a slot to a user instance");
      const write = await pieces.runtime.editWithRetry((tx) =>
        slot.withTx(tx).set(
          pieces.runtime.getCellFromEntityId(
            space,
            id,
            [],
            undefined,
            undefined,
            "user",
          ).getAsLink(),
        )
      );
      expect(write.error).toBeUndefined();
      const candidate = await patternOf({
        program: programOf(RELEASED_SOURCE),
      });

      const refusal = await refusalOf(
        served("setsrc", (pieces) =>
          servedSetPieceSource(pieces, {
            pieceId: entityRefToString(slot.entityId),
            pattern: candidate,
            actingUser: aliceSigner.did(),
          })),
      );

      expect(refusal.code).toBe("piece-not-found");
      expect(await readPattern()).toEqual(pattern);
      expect(await spacePattern(id)).toBeUndefined();
    });

    it("refuses an instance the requester does not hold", async () => {
      const { id } = await scopedPiece(BASE_PROGRAM, "user");
      const candidate = await patternOf({
        program: programOf(RELEASED_SOURCE),
      });
      const bob = await Identity.fromPassphrase("served lifecycle bob");
      const refusal = await refusalOf(
        served("setsrc", (pieces) =>
          servedSetPieceSource(pieces, {
            pieceId: id,
            instance: { scope: "user", identity: { principal: bob.did() } },
            pattern: candidate,
            actingUser: bob.did(),
          })),
      );
      expect(refusal.code).toBe("piece-not-found");
    });

    it("reports the refresh as deferred on the receipt the served update is built on", async () => {
      // The served option on the client's own runtime: the commit is the
      // store's as always there, and the piece is left to whoever runs it.
      const created = await instantiate({ program: BASE_PROGRAM });
      const candidate = await patternOf({ program: NUMERIC_SEED_PROGRAM });
      const pieces = await clientPieces();
      const pattern = await pieces.runtime.patternManager
        .loadPatternByIdentity(candidate.identity, candidate.symbol, space);
      const piece = await pieces.get(created.pieceId);
      const receipt = await piece.setCompiledPattern(pattern!, {
        dangerouslyAllowIncompatibleSchema: true,
        served: { actingUser: aliceSigner.did() },
      });
      expect(receipt.status).toBe("committed");
      expect(receipt.refresh).toEqual({ status: "deferred" });
      expect(getPatternIdentityRef(piece.getCell())).toEqual(receipt.ref);
    });

    describe("the receipt of an update that committed", () => {
      // Through the verbs the route builds from descriptors, with their own
      // confirmation, as a deployment runs them.
      const runSetsrc = async (request: {
        pieceId: string;
        pattern: { identity: string; symbol: string };
        expectedPattern?: { identity: string; symbol: string };
      }) =>
        (await servedLifecycleRunner(host, serviceSigner).runLifecycleVerb(
          space,
          {
            name: "setsrc",
            request: {
              ...request,
              actingUser: aliceSigner.did(),
              start: false,
            },
          },
        )).receipt as Awaited<ReturnType<typeof servedSetPieceSource>>;

      it("names and confirms the piece a write through a value-link slot changed", async () => {
        const created = await instantiate({ program: BASE_PROGRAM });
        const slot = await slotTo(created.pieceId);
        const candidate = await patternOf({
          program: programOf(RELEASED_SOURCE),
        });

        const receipt = await runSetsrc({ pieceId: slot, pattern: candidate });

        expect(receipt.pieceId).toBe(created.pieceId);
        const reader = await clientPieces();
        const cell = (await reader.get(created.pieceId)).getCell();
        expect(getPatternIdentityRef(cell)).toEqual(candidate);
        expect(getPieceSourceRevisions(cell).at(-1)?.revisionId).toBe(
          receipt.revisionId,
        );
      });

      it("tells each writer in one batch that its write committed, though a later one moved the piece", async () => {
        const created = await instantiate({ program: BASE_PROGRAM });
        const candidate = await patternOf({
          program: programOf(RELEASED_SOURCE),
        });

        // Queued together, so the loop runs both in one cycle and settles
        // them after it: the first writes the piece's own pattern again, and
        // the second, pinned to the same pattern, moves it on.
        const [first, second] = await Promise.all([
          runSetsrc({
            pieceId: created.pieceId,
            pattern: created.pattern,
            expectedPattern: created.pattern,
          }),
          runSetsrc({
            pieceId: created.pieceId,
            pattern: candidate,
            expectedPattern: created.pattern,
          }),
        ]);

        expect(first.pattern).toEqual(created.pattern);
        expect(second.pattern).toEqual(candidate);
        const reader = await clientPieces();
        const revisions = getPieceSourceRevisions(
          (await reader.get(created.pieceId)).getCell(),
        );
        expect(revisions.slice(-2).map((revision) => revision.revisionId))
          .toEqual([first.revisionId, second.revisionId]);
      });
    });
  });

  describe("follow", () => {
    // A follow resolves its origin on the serving runtime, so the origin's
    // patterns route is what this stubs: `followed.tsx` serves a release
    // `BASE_PROGRAM` can take, `numeric.tsx` one it cannot, and the route
    // answers every other path, and every identity request, with a 404.
    const routes: Record<string, string> = {
      "/api/patterns/followed.tsx": RELEASED_SOURCE,
      "/api/patterns/numeric.tsx": NUMERIC_SEED_PROGRAM.files[0].contents,
      "/api/patterns/broken.tsx": BROKEN_PROGRAM.files[0].contents,
      "/api/patterns/not-a-pattern.tsx":
        "export default { label: 'not a pattern' };\n",
    };
    let restoreFetch: () => void;

    beforeEach(() => {
      const original = globalThis.fetch;
      globalThis.fetch =
        ((input: string | URL | Request, init?: RequestInit) => {
          const url = new URL(
            typeof input === "string"
              ? input
              : input instanceof URL
              ? input.href
              : input.url,
          );
          if (!url.pathname.startsWith("/api/patterns/")) {
            return original(input, init);
          }
          const contents = url.searchParams.has("identity")
            ? undefined
            : routes[url.pathname];
          return Promise.resolve(
            contents === undefined
              ? new Response("not found", { status: 404 })
              : new Response(contents, {
                status: 200,
                headers: { "content-type": "text/typescript-jsx" },
              }),
          );
        }) as typeof globalThis.fetch;
      restoreFetch = () => {
        globalThis.fetch = original;
      };
    });

    afterEach(() => {
      restoreFetch();
    });

    const prepare = (
      pieceId: string,
      origin: string,
      options: Omit<ServedFollowRequest, "pieceId" | "origin"> = {},
    ): Promise<ServedFollowPreparation> =>
      served(
        "follow-prepare",
        (pieces) =>
          servedPrepareFollow(pieces, { pieceId, origin, ...options }),
      );

    const apply = (
      preparation: ServedFollowPreparation,
    ): Promise<ServedFollowReceipt> =>
      served(
        "follow",
        (pieces) =>
          servedFollowPieceSource(pieces, preparation, aliceSigner.did()),
        (runtime, receipt) => confirmServedFollow(runtime, space, receipt),
      );

    // The two halves in consecutive cycles, the way the route runs them.
    const follow = async (
      pieceId: string,
      origin: string,
      options: Omit<ServedFollowRequest, "pieceId" | "origin"> = {},
    ): Promise<ServedFollowReceipt> =>
      await apply(await prepare(pieceId, origin, options));

    /** The piece as a client opened afterwards reads it. */
    const stored = async (pieceId: string) => {
      const pieces = await clientPieces();
      const cell = (await pieces.get(pieceId)).getCell();
      return {
        pattern: getPatternIdentityRef(cell),
        origin: getPatternSource(cell),
        revisions: getPieceSourceRevisions(cell),
        reconciliation: getPieceReconciliation(cell),
      };
    };

    it("points a detached piece at the origin and adopts what it serves, as a later client reads it", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const before = await stored(created.pieceId);
      expect(before.origin).toBeUndefined();
      const receipt = await follow(created.pieceId, "system:followed.tsx", {
        expectedPattern: created.pattern,
        expectedRevision: before.revisions.at(-1)!.revisionId,
      });
      expect(receipt.pieceId).toBe(created.pieceId);
      expect(receipt.origin).toBe("system:followed.tsx");
      expect(receipt.pattern.identity).not.toBe(created.pattern.identity);
      expect(receipt.acceptedIncompatibility).toBeUndefined();

      const after = await stored(created.pieceId);
      expect(after.pattern).toEqual(receipt.pattern);
      expect(after.origin).toBe("system:followed.tsx");
      expect(after.revisions.at(-1)).toMatchObject({
        revisionId: receipt.revisionId,
        operation: "repoint",
        origin: "system:followed.tsx",
        pattern: receipt.pattern,
      });
      // What following the origin last did, written as the serving loop's
      // own bookkeeping beside the direct commit.
      expect(after.reconciliation).toMatchObject({
        outcome: "followed",
        origin: "system:followed.tsx",
        offered: receipt.pattern,
      });
      expect(host.stats().lifecycleVerbs).toEqual({ runs: 3, failures: 0 });
    });

    it("refuses a candidate the piece cannot take, and follows under the dangerous override", async () => {
      // Created without a seed, so the stored argument satisfies either
      // schema and only the declared contract stands between the two.
      const created = await instantiate({ program: BASE_PROGRAM });
      const refusal = await refusalOf(
        prepare(created.pieceId, "system:numeric.tsx"),
      );
      expect(refusal.code).toBe("incompatible");
      expect(refusal.message).toContain("not backward compatible");
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: created.pattern,
        origin: undefined,
      });

      const receipt = await follow(created.pieceId, "system:numeric.tsx", {
        dangerouslyAllowIncompatibleSchema: true,
      });
      expect(receipt.acceptedIncompatibility).toContain(
        "not backward compatible",
      );
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: receipt.pattern,
        origin: "system:numeric.tsx",
      });
    });

    it("confirms only the follow the piece holds", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const receipt = await follow(created.pieceId, "system:followed.tsx");
      const { runtime } = await clientPieces();
      await confirmServedFollow(runtime, space, receipt);

      for (
        const altered of [
          { ...receipt, pattern: created.pattern },
          { ...receipt, pattern: { ...receipt.pattern, symbol: "other" } },
          { ...receipt, origin: "system:numeric.tsx" },
          { ...receipt, revisionId: "no-such-revision" },
        ]
      ) {
        await expect(confirmServedFollow(runtime, space, altered))
          .rejects.toThrow("the follow did not commit");
      }
    });

    it("refuses a follow pinned to a pattern or a revision the piece is off", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const offPattern = await refusalOf(
        prepare(created.pieceId, "system:followed.tsx", {
          expectedPattern: { identity: "elsewhere", symbol: "default" },
        }),
      );
      expect(offPattern.code).toBe("source-moved");
      // The creation appended a revision, so a pin to an empty log is off.
      const offRevision = await refusalOf(
        prepare(created.pieceId, "system:followed.tsx", {
          expectedRevision: null,
        }),
      );
      expect(offRevision.code).toBe("source-moved");
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: created.pattern,
        origin: undefined,
      });
    });

    it("refuses to make a prepared follow once the piece's source has moved, though the request named no pin", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      // Unpinned: the change is held to the source state its review read.
      const preparation = await prepare(created.pieceId, "system:followed.tsx");
      const moved = (await served(
        "upload",
        (pieces) =>
          servedUploadPattern(
            pieces,
            programOf(RELEASED_SOURCE.replace("'released'", "'moved'")),
          ),
      )).ref;
      await served(
        "setsrc",
        (pieces) =>
          servedSetPieceSource(pieces, {
            pieceId: created.pieceId,
            pattern: moved,
            actingUser: aliceSigner.did(),
          }),
        (runtime, receipt) => confirmServedSetSource(runtime, space, receipt),
      );

      const refusal = await refusalOf(apply(preparation));
      expect(refusal.code).toBe("source-moved");
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: moved,
        origin: undefined,
      });
    });

    it("refuses an origin no piece can follow, one whose route serves nothing, and one whose source does not compile", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const unusable = await refusalOf(
        prepare(created.pieceId, "https://source.test/pattern.tsx"),
      );
      expect(unusable.code).toBe("origin-unreachable");
      const absent = await refusalOf(
        prepare(created.pieceId, "system:absent.tsx"),
      );
      expect(absent.code).toBe("origin-unreachable");
      expect(absent.message).toContain("404");
      const broken = await refusalOf(
        prepare(created.pieceId, "system:broken.tsx"),
      );
      expect(broken.code).toBe("origin-unreachable");
      expect(broken.message).toContain("undefinedName");
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: created.pattern,
        origin: undefined,
      });
    });

    it("refuses a candidate the piece's stored argument does not satisfy, under the dangerous override too", async () => {
      const created = await instantiate({ program: BASE_PROGRAM }, {
        seed: "planted",
      });
      for (const dangerouslyAllowIncompatibleSchema of [false, true]) {
        const refusal = await refusalOf(
          prepare(created.pieceId, "system:numeric.tsx", {
            dangerouslyAllowIncompatibleSchema,
          }),
        );
        expect(refusal.code).toBe("setup-failed");
        expect(refusal.message).toContain(
          "updated arguments do not match the candidate schema",
        );
      }
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: created.pattern,
        origin: undefined,
      });
    });

    it("refuses, as `origin-unreachable`, a follow of an origin whose source exports no pattern", async () => {
      const created = await instantiate({ program: BASE_PROGRAM });
      const refusal = await refusalOf(
        prepare(created.pieceId, "system:not-a-pattern.tsx"),
      );
      expect(refusal.code).toBe("origin-unreachable");
      expect(refusal.message).toBe(
        "the candidate source has no pattern identity",
      );
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: created.pattern,
        origin: undefined,
      });
    });

    describe("the receipt of a follow that committed", () => {
      // Through the verbs the route builds from descriptors, with their own
      // confirmation, as a deployment runs them.
      const runner = () => servedLifecycleRunner(host, serviceSigner);
      const followThrough = async (request: ServedFollowRequest) => {
        const preparation = (await runner().runLifecycleVerb(space, {
          name: "follow-prepare",
          request,
        })).receipt as ServedFollowPreparation;
        return runner().runLifecycleVerb(space, {
          name: "follow",
          request: { preparation, actingUser: aliceSigner.did(), start: false },
        });
      };

      it("names and confirms the piece a follow through a value-link slot changed", async () => {
        const created = await instantiate({ program: BASE_PROGRAM });
        const slot = await slotTo(created.pieceId);

        const receipt = (await followThrough({
          pieceId: slot,
          origin: "system:followed.tsx",
        })).receipt as ServedFollowReceipt;

        expect(receipt.pieceId).toBe(created.pieceId);
        const after = await stored(created.pieceId);
        expect(after.origin).toBe("system:followed.tsx");
        expect(after.revisions.at(-1)?.revisionId).toBe(receipt.revisionId);
      });

      it("confirms a follow by the revision it appended after a later update detached the piece", async () => {
        const created = await instantiate({ program: BASE_PROGRAM });
        const receipt = (await followThrough({
          pieceId: created.pieceId,
          origin: "system:followed.tsx",
        })).receipt as ServedFollowReceipt;
        const candidate = (await runner().runLifecycleVerb(space, {
          name: "upload",
          request: { program: programOf(RELEASED_SOURCE) },
        })).receipt as { identity: string; symbol: string };
        await runner().runLifecycleVerb(space, {
          name: "setsrc",
          request: {
            pieceId: created.pieceId,
            pattern: candidate,
            actingUser: aliceSigner.did(),
            start: false,
          },
        });
        const { runtime } = await clientPieces();

        await confirmServedFollow(runtime, space, receipt);
        await expect(
          confirmServedFollow(runtime, space, {
            ...receipt,
            origin: "system:numeric.tsx",
          }),
        ).rejects.toThrow("the follow did not commit");
      });
    });

    describe("once the piece's argument changed after the review", () => {
      /** Writes `seed` into the piece's argument from alice's runtime. */
      const writeSeed = async (pieceId: string, seed: string | number) => {
        const pieces = await clientPieces();
        const piece = await pieces.get(pieceId, false);
        const argument = pieces.getArgument<{ seed?: string | number }>(
          piece.getCell(),
        );
        await argument.sync();
        const write = await pieces.runtime.editWithRetry((tx) =>
          argument.withTx(tx).key("seed").set(seed)
        );
        expect(write.error).toBeUndefined();
      };

      it("refuses a follow the review found compatible", async () => {
        const created = await instantiate({ program: BASE_PROGRAM });
        const preparation = await prepare(
          created.pieceId,
          "system:followed.tsx",
        );
        await writeSeed(created.pieceId, "changed");

        const refusal = await refusalOf(apply(preparation));

        expect(refusal.code).toBe("setup-failed");
        expect(refusal.message).toBe(
          "the retained piece input changed after compatibility was checked",
        );
        expect(await stored(created.pieceId)).toMatchObject({
          pattern: created.pattern,
          origin: undefined,
        });
      });

      it("refuses as incompatible a follow whose incompatibility the request accepted", async () => {
        // The number still satisfies the candidate, so what changed is the
        // argument the acceptance was given over, not whether it fits.
        const created = await instantiate({ program: BASE_PROGRAM });
        const preparation = await prepare(
          created.pieceId,
          "system:numeric.tsx",
          { dangerouslyAllowIncompatibleSchema: true },
        );
        expect(preparation.acceptedIncompatibility).toContain(
          "not backward compatible",
        );
        await writeSeed(created.pieceId, 5);

        const refusal = await refusalOf(apply(preparation));

        expect(refusal.code).toBe("incompatible");
        expect(refusal.message).toContain("not backward compatible");
        expect(await stored(created.pieceId)).toMatchObject({
          pattern: created.pattern,
          origin: undefined,
        });
      });
    });

    it("refuses a piece the space does not hold", async () => {
      const refusal = await refusalOf(
        prepare("no-such-piece", "system:followed.tsx"),
      );
      expect(refusal.code).toBe("piece-not-found");
    });

    it("follows an origin on the requester's instance of a user-scoped piece", async () => {
      const { id, instance, readPattern, pattern } = await scopedPiece(
        BASE_PROGRAM,
        "user",
      );
      const preparation = await prepare(id, "system:followed.tsx", {
        instance,
      });
      const receipt = await served(
        "follow",
        (pieces) =>
          servedFollowPieceSource(pieces, preparation, aliceSigner.did()),
        (runtime, receipt) =>
          confirmServedFollow(runtime, space, receipt, instance),
      );

      expect(receipt.scope).toBe("user");
      expect(receipt.origin).toBe("system:followed.tsx");
      expect(receipt.pattern).not.toEqual(pattern);
      expect(await readPattern()).toEqual(receipt.pattern);
      expect(await spacePattern(id)).toBeUndefined();
    });

    it("runs both halves from descriptors, and demands the piece's root when asked", async () => {
      const runner = servedLifecycleRunner(host, serviceSigner);
      const created = await instantiate({ program: BASE_PROGRAM });
      const preparing = await runner.runLifecycleVerb(space, {
        name: "follow-prepare",
        request: { pieceId: created.pieceId, origin: "system:followed.tsx" },
      });
      expect(preparing.timings.map((timing) => timing.phase)).toEqual([
        "follow-prepare.session",
        "follow-prepare.queue",
        "follow-prepare.run",
        "follow-prepare.commit",
      ]);
      const following = await runner.runLifecycleVerb(space, {
        name: "follow",
        request: {
          preparation: preparing.receipt as ServedFollowPreparation,
          actingUser: aliceSigner.did(),
          start: true,
        },
      });
      const receipt = following.receipt as ServedFollowReceipt;
      expect(following.timings.map((timing) => timing.phase)).toEqual([
        "follow.session",
        "follow.queue",
        "follow.run",
        "follow.commit",
        "follow.confirm",
      ]);
      const root = `of:${created.pieceId.replace(/^of:/, "")}`;
      expect(host.spaceServer(space)?.warmDemandIds.has(root)).toBe(true);
      expect(await stored(created.pieceId)).toMatchObject({
        pattern: receipt.pattern,
        origin: "system:followed.tsx",
      });
    });
  });
});
