/**
 * What a CLI verb's own session costs a piece whose derived state is per
 * session, against a real serving loop. The verbs run as `cf piece call` and
 * `cf cell get` run them, beside a session that renders the piece's
 * per-session values, and each case reads from the store which session's
 * instances the serving loop derived (scopes.md §2: a session counts for a
 * piece's per-session nodes only when its demand reaches a document at that
 * session's scope).
 */

import { expect } from "@std/expect";
import { createSession, Identity, type Session } from "@commonfabric/identity";
import type { DID, MemorySpace } from "@commonfabric/memory/interface";
import { resolveScopeKey } from "@commonfabric/memory/v2";
import * as Engine from "@commonfabric/memory/v2/engine";
import { assignSlug } from "@commonfabric/piece";
import {
  confirmServedInstantiate,
  PiecesController,
  servedInstantiatePiece,
} from "@commonfabric/piece/ops";
import {
  type Cell,
  pullFromServer,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import type { ExecutorHost } from "@commonfabric/runner/executor/host";
import {
  type ServingMemoryServer,
  startServingMemoryServer,
} from "@commonfabric/runner/executor/serving-memory-server.deno";
import { waitForSettledThroughHead } from "@commonfabric/runner/executor/watermark";
import { EmulatedStorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  executePieceCallable,
  getCellValue,
  type PieceConfig,
} from "../lib/piece.ts";

const spaceSigner = await Identity.fromPassphrase("cli per-session space");
const space = spaceSigner.did() as MemorySpace;
const serviceSigner = await Identity.fromPassphrase("cli per-session service");
const aliceSigner = await Identity.fromPassphrase("cli per-session alice");

/**
 * A piece shaped as a board's card list is: a count every session shares, a
 * per-session choice of how much of it to show, and two derivations that read
 * the choice, so they run once for each session that demands them.
 */
const PROGRAM: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: `/// <cts-enable />
import { computed, handler, NAME, pattern, Writable } from "commonfabric";

const bump = handler<{ by: number }, { count: Writable<number> }>(
  (event, state) => {
    state.count.set(state.count.get() + event.by);
  },
);

export default pattern<{ step: number }>(() => {
  const count = new Writable<number>(0).for("count");
  const shown = new Writable.perSession<number>(1);
  const view = computed(() => "shown " + shown.get() + " of " + count.get());
  const badge = computed(() => "[" + view + "]");
  return {
    [NAME]: "Per-session board",
    count,
    view,
    badge,
    bump: bump({ count }),
  };
});
`,
  }],
};

describe("served-per-session-nodes", () => {
  let serving: ServingMemoryServer;
  let host: ExecutorHost;
  let session: Session;
  let engine: Engine.Engine;
  let cleanups: Array<() => Promise<void>>;
  let pieceId: string;
  let config: PieceConfig;

  const clientPieces = async (): Promise<PiecesController> => {
    const manager = EmulatedStorageManager.connectTo(serving.server, {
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

  /** The dependencies that point a CLI operation at `pieces`. */
  const depsFor = (pieces: PiecesController) => ({
    loadPieces: () => Promise.resolve(pieces),
  });

  /** As `depsFor()`, with the piece named by its id rather than a slug. */
  const byIdFor = (pieces: PiecesController) => ({
    ...depsFor(pieces),
    resolvePieceAddress: (_pieces: unknown, token: string) =>
      Promise.resolve(token),
  });

  /**
   * The values the store holds at the scope of the session `pieces` runs
   * under, sorted: what the serving loop derived for that session alone.
   */
  const sessionValues = (pieces: PiecesController): unknown[] => {
    const scopeKey = resolveScopeKey(
      "session",
      pieces.runtime.scopeKeyIdentity,
    );
    return (engine.database.prepare(
      `SELECT id FROM head WHERE scope_key = :scope_key AND op != 'delete'`,
    ).all({ scope_key: scopeKey }) as Array<{ id: string }>)
      .map(({ id }) => Engine.read(engine, { id, scopeKey } as never)?.value)
      .sort();
  };

  /**
   * Waits until the serving loop has covered an authored write made now. It
   * handles a session's demand in the cycle that follows the change, so what
   * a session's demand asked of it before this has been derived after it.
   */
  const settle = async (pieces: PiecesController): Promise<void> => {
    const poke = pieces.runtime.getCell<{ n: number }>(
      space,
      `per-session-poke-${crypto.randomUUID()}`,
      undefined,
    );
    await poke.sync();
    const tx = pieces.runtime.edit();
    poke.withTx(tx).set({ n: 1 });
    expect((await tx.commit().settled).error).toBeUndefined();
    await pieces.runtime.storageManager.synced();
    const head = engine.database.prepare(
      `SELECT MAX(seq) AS seq FROM "commit"`,
    ).get() as { seq: number };
    await waitForSettledThroughHead(pieces.runtime, space, head.seq);
  };

  /**
   * A session that renders the piece: it holds the piece's result under the
   * result schema, which reaches its own instances of `view` and `badge`.
   */
  const render = async (): Promise<
    { pieces: PiecesController; result: Cell<unknown> }
  > => {
    const pieces = await clientPieces();
    const result = await pieces.getPieceCell(pieceId, {
      reconcile: false,
      start: false,
    });
    await result.sync();
    const cancel = result.sink(() => {});
    cleanups.push(() => Promise.resolve(cancel()));
    await pullFromServer(
      pieces.runtime,
      result.key("badge" as never) as Cell<unknown>,
    );
    return { pieces, result };
  };

  beforeEach(async () => {
    serving = await startServingMemoryServer({
      apiUrl: new URL(import.meta.url),
      serviceIdentity: serviceSigner,
      policy: { flushDeadlineMs: 5_000, idleParkMs: 600_000 },
      worker: false,
    });
    host = serving.host.host!;
    engine = await serving.server.engineForSpace(space);
    session = createSession({
      identity: serviceSigner,
      spaceDid: space as DID,
    });
    cleanups = [];
    ({ pieceId } = await host.runLifecycleVerb(space, {
      name: "instantiate",
      run: (runtime) =>
        servedInstantiatePiece(
          new PiecesController(session, runtime, { deferSpaceCellSync: true }),
          {
            source: { program: PROGRAM },
            argument: { step: 2 },
            actingUser: aliceSigner.did(),
          },
        ),
      confirm: (runtime, receipt) =>
        confirmServedInstantiate(runtime, space, receipt, aliceSigner.did()),
    }));
    config = {
      apiUrl: "http://localhost:1",
      space,
      identity: "/nonexistent/keyfile",
      piece: pieceId,
    };
  });

  afterEach(async () => {
    await host.close();
    for (const cleanup of cleanups.reverse()) await cleanup();
    await serving.close();
  });

  it("derives the per-session values of a session that renders the piece", async () => {
    const browser = await render();
    await settle(browser.pieces);

    expect(sessionValues(browser.pieces)).toEqual([
      "[shown 1 of 0]",
      "shown 1 of 0",
    ]);
  });

  it("derives no per-session value for the session of `cf piece call`, and still updates the rendering session's", async () => {
    const browser = await render();
    const cli = await clientPieces();

    const { invocation } = await executePieceCallable(
      config,
      "bump",
      ["--by", "1"],
      {
        ...byIdFor(cli),
        invocation: { id: crypto.randomUUID(), session: "test-session" },
      },
    );
    await settle(browser.pieces);

    expect(invocation?.status).toBe("settled");
    expect(sessionValues(cli)).toEqual([]);
    expect(sessionValues(browser.pieces)).toEqual([
      "[shown 1 of 1]",
      "shown 1 of 1",
    ]);
  });

  it("derives no per-session value for the session of `cf cell get --input`", async () => {
    const browser = await render();
    const cli = await clientPieces();

    const value = await getCellValue(
      config,
      ["step"],
      { input: true },
      byIdFor(cli),
    );
    await settle(browser.pieces);

    expect(value).toBe(2);
    expect(sessionValues(cli)).toEqual([]);
  });

  it("derives no per-session value for a session that names the piece by its slug", async () => {
    const browser = await render();
    await assignSlug(browser.pieces, browser.result, "board");
    const cli = await clientPieces();

    const value = await getCellValue(
      { ...config, piece: "board" },
      ["step"],
      { input: true },
      depsFor(cli),
    );
    await settle(browser.pieces);

    expect(value).toBe(2);
    expect(sessionValues(cli)).toEqual([]);
  });

  it("derives the per-session value a `cf cell get` of it asks for", async () => {
    const browser = await render();
    const cli = await clientPieces();

    const value = await getCellValue(config, ["badge"], {}, byIdFor(cli));

    expect(value).toBe("[shown 1 of 0]");
    expect(sessionValues(cli)).toEqual(["[shown 1 of 0]", "shown 1 of 0"]);
    expect(sessionValues(browser.pieces)).toEqual([
      "[shown 1 of 0]",
      "shown 1 of 0",
    ]);
  });
});
