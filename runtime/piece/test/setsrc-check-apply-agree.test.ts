/**
 * `checkPattern()` (what `setsrc --check` runs) and `setPattern()` (what
 * `setsrc` runs) over the same piece state, the same candidate and the same
 * options must reach the same verdict: the check previews the update, so a
 * check that passes an update the update refuses, or refuses one it would
 * commit, has drifted from it. Each row is one input both verbs are fed, on a
 * fresh piece each; most rows are a case where the two once disagreed.
 *
 * Two runtimes share one store, so the writer that moves a piece mid-call
 * reads and commits as a separate client would.
 */

import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import { createSession, Identity } from "@commonfabric/identity";
import {
  getPatternIdentityRef,
  getPieceSourceRevisions,
  getPieceSourceSnapshot,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import { rawMetaWriteAuthorization } from "@commonfabric/runner/meta-seam";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import {
  PieceController,
  type PieceSourceAction,
  PieceSourceChangedError,
  PieceSourceRevisionExistsError,
} from "../src/ops/piece-controller.ts";
import { PiecesController } from "../src/ops/pieces-controller.ts";

const signer = await Identity.fromPassphrase("setsrc check apply agree");

/** A program whose pattern differs from every other `named` one. */
function named(
  name: string,
  n: "number" | "string" = "number",
): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { NAME, pattern } from 'commonfabric';",
        `export default pattern<{ n?: ${n} }>(({ n }) => ({`,
        `  [NAME]: '${name}',`,
        "  n,",
        "}));",
        "",
      ].join("\n"),
    }],
  };
}

type Verdict = "passed" | "moved" | "held" | "refused";

type Options = {
  expectedPattern?: { identity: string; symbol: string };
  expectedRevision?: string | null;
  revisionId?: string;
};

/**
 * What a row sets up before the call, on the piece it is given: the options
 * and candidate both verbs get, identities this runtime cannot load, and
 * what another writer does while the call holds in its load of the piece's
 * pattern (with that load then failing, when `fails`).
 */
interface Arranged {
  options: Options;
  candidate?: RuntimeProgram;
  unloadable?: string[];
  duringLoad?: { fails: boolean; act: () => Promise<void> };
}

describe("setsrc-check-apply-agree", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let other: Runtime;
  let pieces: PiecesController;
  let otherPieces: PiecesController;

  beforeEach(async () => {
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager,
    });
    const space = await runtime.createSpace();
    pieces = new PiecesController(
      createSession({ identity: signer, spaceDid: space }),
      runtime,
    );
    await pieces.synced();
    other = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager,
    });
    otherPieces = new PiecesController(
      createSession({ identity: signer, spaceDid: space }),
      other,
    );
    await otherPieces.synced();
  });

  afterEach(async () => {
    await other?.dispose({ closeStorage: false });
    await runtime?.dispose();
    await storageManager?.close();
  });

  async function state(piece: PieceController) {
    await pieces.synced();
    await otherPieces.synced();
    return getPieceSourceSnapshot(piece.getCell())!;
  }

  async function otherWriter(piece: PieceController) {
    await pieces.synced();
    await otherPieces.synced();
    return await otherPieces.get(piece.id, false);
  }

  /** A document in the space that runs no pattern. */
  async function plainDocument(): Promise<PieceController> {
    const cell = runtime.getCell<{ n: number }>(
      pieces.getSpace(),
      `plain-${crypto.randomUUID()}`,
    );
    const write = await runtime.editWithRetry((tx) =>
      cell.withTx(tx).set({ n: 0 })
    );
    expect(write.error).toBeUndefined();
    await pieces.synced();
    return new PieceController(pieces, cell as never);
  }

  function verdictOf(work: Promise<unknown>): Promise<Verdict | string> {
    return work.then(
      (result) =>
        result !== null && typeof result === "object" &&
          (("compatible" in result && result.compatible === false) ||
            ("status" in result && result.status === "incompatible"))
          ? "refused"
          : "passed",
      (error) =>
        error instanceof PieceSourceRevisionExistsError
          ? "held"
          : error instanceof PieceSourceChangedError
          ? "moved"
          : error instanceof Error
          ? "refused"
          : `threw ${String(error)}`,
    );
  }

  /**
   * Runs `verb` on a piece `arrange` set up, with this runtime's pattern
   * loads failing for the identities it names, and its hold, if any, around
   * the first load of the piece's own pattern.
   */
  async function run(
    verb:
      | "check"
      | "setsrc"
      | ((piece: PieceController) => Promise<PieceSourceAction>),
    start: () => Promise<PieceController>,
    arrange: (piece: PieceController) => Promise<Arranged>,
  ): Promise<Verdict | string> {
    const piece = await start();
    const arranged = await arrange(piece);
    const action = typeof verb === "function" ? await verb(piece) : undefined;
    // The pointer alone: a row's source log need not validate.
    const before = getPatternIdentityRef(piece.getCell());
    const load = runtime.patternManager.loadPatternByIdentity.bind(
      runtime.patternManager,
    );
    const loaded = Promise.withResolvers<void>();
    const released = Promise.withResolvers<void>();
    let holding = arranged.duringLoad !== undefined;
    const loads = stub(
      runtime.patternManager,
      "loadPatternByIdentity",
      async (identity, ...rest) => {
        if (arranged.unloadable?.includes(identity)) {
          throw new Error(`pattern ${identity} is not loadable here`);
        }
        if (holding && identity === before?.identity) {
          holding = false;
          loaded.resolve();
          await released.promise;
          if (arranged.duringLoad!.fails) {
            throw new Error(`pattern ${identity} failed to load`);
          }
        }
        return await load(identity, ...rest);
      },
    );
    try {
      const candidate = arranged.candidate ?? named("R");
      const { revisionId: _id, ...pins } = arranged.options;
      const call = verb === "check"
        ? piece.checkPattern(candidate, arranged.options)
        : verb === "setsrc"
        ? piece.setPattern(candidate, arranged.options)
        : piece.changeSource(action!, pins);
      if (arranged.duringLoad !== undefined) {
        await loaded.promise;
        await arranged.duringLoad.act();
        await state(piece);
        await piece.getCell().pull();
        released.resolve();
      }
      const verdict = await verdictOf(call);
      if (verdict !== "passed" || verb === "check") return verdict;
      // A write that went ahead records, as its revision, the pattern the
      // piece runs after it.
      await state(piece);
      const recorded = getPieceSourceRevisions(piece.getCell()).at(-1)
        ?.pattern;
      const runs = getPatternIdentityRef(piece.getCell());
      return recorded?.identity === runs?.identity &&
          recorded?.symbol === runs?.symbol
        ? verdict
        : "passed, recording a pattern the piece does not run";
    } finally {
      loads.restore();
    }
  }

  const fresh = () => pieces.create(named("P"), { input: {} });

  const rows: {
    row: string;
    start?: () => Promise<PieceController>;
    arrange: (piece: PieceController) => Promise<Arranged>;
    verdict: Verdict;
  }[] = [
    {
      row: "no precondition, a compatible candidate",
      arrange: () => Promise.resolve({ options: {} }),
      verdict: "passed",
    },
    {
      row: "a candidate the current pattern's input refuses",
      arrange: () =>
        Promise.resolve({ options: {}, candidate: named("R", "string") }),
      verdict: "refused",
    },
    {
      row: "a pattern pin the piece has moved off (#10534 round 1, 4)",
      arrange: async (piece) => {
        const read = await state(piece);
        await (await otherWriter(piece)).setPattern(named("Q"));
        return { options: { expectedPattern: read.pattern } };
      },
      verdict: "moved",
    },
    {
      row: "a revision pin the log has moved past",
      arrange: async (piece) => {
        const read = await state(piece);
        await (await otherWriter(piece)).setPattern(named("Q"));
        return { options: { expectedRevision: read.revisionId } };
      },
      verdict: "moved",
    },
    {
      row:
        "an id the log holds, beside pins that no longer hold (#10535 round 1, 4: the held id first)",
      arrange: async (piece) => {
        const read = await state(piece);
        await piece.setPattern(named("Q"), { revisionId: "cfs-held" });
        return {
          options: {
            revisionId: "cfs-held",
            expectedPattern: read.pattern,
            expectedRevision: read.revisionId,
          },
        };
      },
      verdict: "held",
    },
    {
      row: "an id not in the caller's form (#10535 round 2, 4)",
      arrange: () => Promise.resolve({ options: { revisionId: "none" } }),
      verdict: "refused",
    },
    {
      row: "a pin over a document running no pattern (#10534 round 2, 3)",
      start: plainDocument,
      arrange: () =>
        Promise.resolve({
          options: {
            expectedPattern: { identity: "A".repeat(43), symbol: "default" },
          },
        }),
      verdict: "moved",
    },
    {
      row:
        "a pattern pin the piece has moved off, onto a pattern this runtime cannot load (#10534 round 1, 3)",
      arrange: async (piece) => {
        const read = await state(piece);
        const moved = await (await otherWriter(piece)).setPattern(named("Q"));
        return {
          options: { expectedPattern: read.pattern },
          unloadable: [moved.ref.identity],
        };
      },
      verdict: "moved",
    },
    {
      row:
        "an id the log holds, on a piece whose pattern this runtime cannot load (#10535 round 1, 4)",
      arrange: async (piece) => {
        const landed = await piece.setPattern(named("Q"), {
          revisionId: "cfs-held",
        });
        return {
          options: { revisionId: "cfs-held" },
          unloadable: [landed.ref.identity],
        };
      },
      verdict: "held",
    },
    {
      row: "no precondition, on a piece whose pattern this runtime cannot load",
      arrange: async (piece) => ({
        options: {},
        unloadable: [(await state(piece)).pattern.identity],
      }),
      verdict: "refused",
    },
    {
      row:
        "a pattern pin that holds when the call reads it, and a write moves the piece while the pattern loads (#10534 round 1, 4)",
      arrange: async (piece) => {
        const read = await state(piece);
        const writer = await otherWriter(piece);
        return {
          options: { expectedPattern: read.pattern },
          duringLoad: {
            fails: false,
            act: async () => {
              await writer.setPattern(named("Q"));
            },
          },
        };
      },
      verdict: "moved",
    },
    {
      row:
        "a revision pin that a write landing while P loads satisfies, at Q (#10535 rounds 2 and 3)",
      arrange: async (piece) => {
        const writer = await otherWriter(piece);
        return {
          options: { expectedRevision: "cfs-lands-during-the-load" },
          candidate: named("R", "string"),
          duringLoad: {
            fails: false,
            act: async () => {
              await writer.setPattern(named("Q", "string"), {
                dangerouslyAllowIncompatibleSchema: true,
                revisionId: "cfs-lands-during-the-load",
              });
            },
          },
        };
      },
      verdict: "moved",
    },
    {
      row:
        "the same, with P's load failing and Q the candidate itself (#10535 round 4, 2)",
      arrange: async (piece) => {
        const writer = await otherWriter(piece);
        return {
          options: { expectedRevision: "cfs-lands-during-the-load" },
          candidate: named("Q"),
          duringLoad: {
            fails: true,
            act: async () => {
              await writer.setPattern(named("Q"), {
                revisionId: "cfs-lands-during-the-load",
              });
            },
          },
        };
      },
      verdict: "moved",
    },
    {
      row: "no precondition, on a piece whose source log does not validate",
      arrange: async (piece) => {
        const tx = runtime.edit();
        piece.getCell().withTx(tx).setMetaRaw(
          "pieceSourceHistory",
          [{ revisionId: "" }],
          rawMetaWriteAuthorization,
        );
        expect((await tx.commit().settled).error).toBeUndefined();
        return { options: {} };
      },
      verdict: "refused",
    },
  ];

  for (const { row, start, arrange, verdict } of rows) {
    it(`gives one verdict, ${verdict}, for: ${row}`, async () => {
      const check = await run("check", start ?? fresh, arrange);
      const update = await run("setsrc", start ?? fresh, arrange);
      expect({ check, update }).toEqual({ check: verdict, update: verdict });
    });
  }

  // The source actions read the piece through the same fallback for a
  // pattern that fails to load (`#sourceChangeBasis`), and have no check of
  // their own to agree with. Each row runs one, and asserts its verdict and,
  // for one that goes ahead, that the revision it appends names the pattern
  // the piece runs. `follow`, `adopt` and `repoint` resolve an origin over
  // the network, which this runtime cannot; they run the same basis.
  const actionRows: {
    row: string;
    action: (piece: PieceController) => Promise<PieceSourceAction>;
    arrange: (piece: PieceController) => Promise<Arranged>;
    verdict: Verdict;
  }[] = [
    {
      row:
        "a detach while a write lands Q with an origin and P's load fails (#10535 round 5, 1)",
      action: () => Promise.resolve({ kind: "detach" }),
      arrange: async (piece) => {
        const writer = await otherWriter(piece);
        return {
          options: {},
          duringLoad: {
            fails: true,
            act: async () => {
              await writer.setPattern(named("Q"), {
                origin: "system:q.tsx",
              });
            },
          },
        };
      },
      verdict: "passed",
    },
    {
      row: "the same detach, with P's load succeeding",
      action: () => Promise.resolve({ kind: "detach" }),
      arrange: async (piece) => {
        const writer = await otherWriter(piece);
        return {
          options: {},
          duringLoad: {
            fails: false,
            act: async () => {
              await writer.setPattern(named("Q"), {
                origin: "system:q.tsx",
              });
            },
          },
        };
      },
      verdict: "passed",
    },
    {
      row: "a detach under a pattern pin, while a write lands Q",
      action: () => Promise.resolve({ kind: "detach" }),
      arrange: async (piece) => {
        await piece.setPattern(named("P2"), { origin: "system:p.tsx" });
        const read = await state(piece);
        const writer = await otherWriter(piece);
        return {
          options: { expectedPattern: read.pattern },
          duringLoad: {
            fails: true,
            act: async () => {
              await writer.setPattern(named("Q"), {
                origin: "system:q.tsx",
              });
            },
          },
        };
      },
      verdict: "moved",
    },
    {
      row:
        "a restore of P's first revision while a write lands Q and P's load fails",
      action: (piece) =>
        Promise.resolve({
          kind: "restore",
          revisionId: getPieceSourceRevisions(piece.getCell())[0].revisionId,
        }),
      arrange: async (piece) => {
        const writer = await otherWriter(piece);
        return {
          options: {},
          duringLoad: {
            fails: true,
            act: async () => {
              await writer.setPattern(named("Q"));
            },
          },
        };
      },
      verdict: "passed",
    },
  ];

  for (const { row, action, arrange, verdict } of actionRows) {
    it(`gives a source action the verdict ${verdict}, recording what the piece runs, for: ${row}`, async () => {
      expect(await run(action, fresh, arrange)).toEqual(verdict);
    });
  }

  it("names the attempted pattern in a load failure a write overtakes, so the check does not blame the pattern that landed (#10535 round 4, 2)", async () => {
    // Unpinned, both verbs go on past the preconditions. The check's review
    // has to be about P, whose load failed, not Q, which loads and is the
    // candidate.
    const piece = await fresh();
    const p = (await state(piece)).pattern;
    const writer = await otherWriter(piece);
    const load = runtime.patternManager.loadPatternByIdentity.bind(
      runtime.patternManager,
    );
    const loaded = Promise.withResolvers<void>();
    const released = Promise.withResolvers<void>();
    let holding = true;
    using _loads = stub(
      runtime.patternManager,
      "loadPatternByIdentity",
      async (identity, ...rest) => {
        if (holding && identity === p.identity) {
          holding = false;
          loaded.resolve();
          await released.promise;
          throw new Error(`pattern ${identity} failed to load`);
        }
        return await load(identity, ...rest);
      },
    );
    const checking = piece.checkPattern(named("Q"));
    await loaded.promise;
    const landed = await writer.setPattern(named("Q"));
    await state(piece);
    await piece.getCell().pull();
    released.resolve();

    const report = await checking;
    expect(report.compatible).toBe(false);
    expect(report.message).toContain(p.identity);
    expect(report.message).not.toContain(landed.ref.identity);
  });
});
