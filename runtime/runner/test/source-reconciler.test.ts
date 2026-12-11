import { spy, stub } from "@std/testing/mock";
import { expect } from "@std/expect";

import type { FabricValue } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import { getLogger } from "@commonfabric/logger";
import { defer, type Deferred } from "@commonfabric/async/defer";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { ProcessModuleByteCache } from "@commonfabric/test-support/compile-byte-cache";
import {
  EmulatedStorageManager,
  newLoopbackServer,
  StorageManager,
} from "../src/storage/cache.deno.ts";
import {
  openSidecarSurface,
  type SidecarSurfaceState,
} from "../src/builtins/wish.ts";
import {
  applyPieceSourceTransition,
  type Cell,
  getPatternIdentityRef,
  getPatternSetupIdentityRef,
  getPatternSource,
  getPieceReconciliation,
  getPieceSourceRevisions,
  getPieceSourceSnapshot,
  type IExtendedStorageTransaction,
  type Pattern,
  PATTERN_KEY_MOVE_COUNT,
  preparePieceSourceTransitionBaseline,
  resolveEntryIdentity,
  Runtime,
  type RuntimeFetch,
  type RuntimeProgram,
  setPatternSource,
  setPieceReconciliation,
  systemPatternSource,
} from "../src/index.ts";
import {
  readStoredCfcMetadata,
  readStoredCfcSchemaHash,
} from "../src/cfc/metadata.ts";
import { getPatternProgram } from "../src/builder/pattern-metadata.ts";
import {
  loadCompiledClosure,
  loadSourceClosure,
  setCompileCacheRuntimeVersionForTesting,
  sourceDocKey,
} from "../src/compilation-cache/cell-cache.ts";
import { ensurePieceRunningVerdict } from "../src/ensure-piece-running.ts";
import { observeCompilerStackDemandsForTestingOnly } from "../src/harness/deferred-compiler-stack.ts";
import { PatternsRoute } from "../src/harness/patterns-route.deno.ts";
import type { NormalizedFullLink } from "../src/link-utils.ts";
import { rawMetaWriteAuthorization } from "../src/meta-seam.ts";
import type {
  IMemorySpaceAddress,
  MemorySpace,
} from "../src/storage/interface.ts";
import {
  SEED_ENVELOPE_SCHEMA_HASH,
  seedStoredEnvelope,
  storedFields,
  writeSeedEnvelopeDoc,
} from "./cfc-seed-envelope.ts";

const signer = await Identity.fromPassphrase("piece source reconciliation");
const PARENT_PATH = "/api/patterns/system/reconcile-parent.tsx";
// The `system:` ref that route path denotes — what a reconciled piece is
// stamped with, whichever legacy spelling it started from.
const PARENT_SOURCE = systemPatternSource("system/reconcile-parent.tsx");
const SOURCE_PATH = "/api/patterns/system/reconcile-target.tsx";
const SYMBOL = "TrackedPattern";

const parentSource = [
  `import { ${SYMBOL} } from "./reconcile-target.tsx";`,
  `export { ${SYMBOL} };`,
  `export default ${SYMBOL};`,
  "",
].join("\n");

function source(marker: string): string {
  return [
    "import { computed, pattern } from 'commonfabric';",
    `export const ${SYMBOL} = pattern<Record<string, never>, { marker: string }>(() => ({ marker: computed(() => "${marker}") }));`,
    "",
  ].join("\n");
}

/**
 * The tracked pattern with data beside its references: `note` is its data, and
 * `release` changes only a comment.
 */
function sourceWithNote(release: string, note = "fixed"): string {
  return [
    "import { computed, pattern } from 'commonfabric';",
    `export const ${SYMBOL} = pattern<Record<string, never>, { marker: string; note: string }>(() => ({ marker: computed(() => "v1"), note: "${note}" }));`,
    `// ${release}`,
    "",
  ].join("\n");
}

/**
 * The tracked pattern with a sub-pattern whose result holds data beside its
 * references, as a view does; `release` changes only a comment.
 */
function sourceWithNestedNote(release: string): string {
  return [
    "import { computed, pattern } from 'commonfabric';",
    `const View = pattern<Record<string, never>, { marker: string; note: string }>(() => ({ marker: computed(() => "v1"), note: "fixed" }));`,
    `export const ${SYMBOL} = pattern<Record<string, never>, { view: { marker: string; note: string } }>(() => ({ view: View({}) }));`,
    `// ${release}`,
    "",
  ].join("\n");
}

function sourceWithRequiredInput(marker: string): string {
  return [
    "import { computed, pattern } from 'commonfabric';",
    `export const ${SYMBOL} = pattern<{ required: string }, { marker: string }>(() => ({ marker: computed(() => "${marker}") }));`,
    "",
  ].join("\n");
}

/** The same argument contract with a result the previous one does not carry. */
function sourceWithExtraResult(marker: string): string {
  return [
    "import { computed, pattern } from 'commonfabric';",
    `export const ${SYMBOL} = pattern<Record<string, never>, { marker: string; extra: string }>(() => ({ marker: computed(() => "${marker}"), extra: computed(() => "extra") }));`,
    "",
  ].join("\n");
}

/** A different contract the piece's empty stored argument still satisfies. */
function sourceWithChangedContract(marker: string): string {
  return [
    "import { computed, pattern } from 'commonfabric';",
    `export const ${SYMBOL} = pattern<{ optional?: string }, { marker: string; extra: string }>(() => ({ marker: computed(() => "${marker}"), extra: computed(() => "extra") }));`,
    "",
  ].join("\n");
}

/** The tracked pattern with a `ping` stream the others do not have. */
function sourceWithStream(marker: string): string {
  return [
    "import { computed, handler, pattern, type Stream } from 'commonfabric';",
    "const ping = handler<number, Record<string, never>>(() => {});",
    `export const ${SYMBOL} = pattern<Record<string, never>, { marker: string; ping: Stream<number> }>(() => ({ marker: computed(() => "${marker}"), ping: ping({}) }));`,
    "",
  ].join("\n");
}

/**
 * The tracked pattern with an argument confidential under a label it declares,
 * so that a setup of it is prepared and measures what it writes.
 */
function sourceWithConfidentialArgument(marker: string): string {
  return [
    "/// <cts-enable />",
    "import { type Confidential, pattern } from 'commonfabric';",
    "const ATOM = { type: 'https://commonfabric.org/cfc/atom/Resource', class: 'SuppliedStampRepair', subject: 'did:example:owner' } as const;",
    "type Label = readonly [typeof ATOM];",
    `export const ${SYMBOL} = pattern<{ seed: Confidential<string, Label> }, { marker: string }>(({ seed }) => ({ marker: "${marker}:" + seed }));`,
    "",
  ].join("\n");
}

function parentProgram(contents: string): RuntimeProgram {
  return {
    main: PARENT_PATH,
    mainExport: SYMBOL,
    files: [
      { name: PARENT_PATH, contents: parentSource },
      { name: SOURCE_PATH, contents },
    ],
  };
}

function identityFor(contents: string): Promise<string> {
  const files = new Map(
    parentProgram(contents).files.map(({ name, contents }) => [name, contents]),
  );
  return resolveEntryIdentity(
    PARENT_PATH,
    (name) =>
      files.has(name)
        ? Promise.resolve(files.get(name)!)
        : Promise.reject(new Error(`not found: ${name}`)),
  );
}

/**
 * The messages the reconciler's logger logged at debug level under `key`
 * while `debug` spied on it, each resolved the way the logger resolves a lazy
 * message. The logger's level is `warn`, so none of them reach the console.
 */
function debugLogged(
  debug: { calls: readonly { args: readonly unknown[] }[] },
  key: string,
): unknown[][] {
  return debug.calls.filter((call) => call.args[0] === key).map((call) =>
    call.args.slice(1).flatMap((message) =>
      typeof message === "function" ? message() : [message]
    )
  );
}

const reconcileLogger = getLogger("runner.source-reconcile");

describe("piece source reconciliation", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let identityGate: Deferred<void> | undefined;

  beforeEach(() => {
    storageManager = StorageManager.emulate({ as: signer });
  });

  afterEach(async () => {
    identityGate?.resolve();
    await runtime?.sourceReconciler.idle();
    // A compile the test started writes its cache entries behind itself, so
    // teardown waits for them rather than closing storage underneath one.
    await runtime?.patternManager.flushCompileCacheWrites();
    await runtime?.dispose();
  });

  function createRuntime(fetch: RuntimeFetch): Runtime {
    runtime = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager,
      fetch,
    });
    return runtime;
  }

  /** A piece running v1 of the tracked pattern, with no origin yet. */
  async function preparePiece(fetch: RuntimeFetch) {
    createRuntime(fetch);
    const space = signer.did();
    const initialIdentity = await identityFor(source("v1"));
    const initial = await runtime.patternManager.compilePattern(
      parentProgram(source("v1")),
      { space },
    );
    const piece = runtime.getCell<{ marker?: string }>(
      space,
      `reconcile-${crypto.randomUUID()}`,
    );
    await runtime.setup(undefined, initial, {}, piece);
    expect(getPatternIdentityRef(piece)).toEqual({
      identity: initialIdentity,
      symbol: SYMBOL,
    });
    return piece;
  }

  /** A piece created running v1 of the tracked pattern from `origin`. */
  async function createPieceFrom(fetch: RuntimeFetch, origin: string) {
    createRuntime(fetch);
    const space = signer.did();
    const initial = await runtime.patternManager.compilePattern(
      parentProgram(source("v1")),
      { space },
    );
    const piece = runtime.getCell<{ marker?: string }>(
      space,
      `reconcile-${crypto.randomUUID()}`,
    );
    await runtime.setup(undefined, initial, {}, piece, {
      initializePieceSourceHistory: true,
      initialPieceSourceOrigin: origin,
    });
    await runtime.idle();
    return piece;
  }

  async function compileMarkerPattern(marker: string) {
    return await runtime.patternManager.compilePattern(
      parentProgram(source(marker)),
      { space: signer.did() },
    );
  }

  async function stampSource(piece: Cell<unknown>, origin: string) {
    const result = await runtime.editWithRetry((tx) => {
      setPatternSource(piece, tx, origin);
    });
    expect(result.error).toBeUndefined();
  }

  function reconcile(piece: Cell<unknown>) {
    return runtime.sourceReconciler.reconcile(piece);
  }

  /**
   * Captures the observer the reconciler subscribes when the runtime is
   * constructed, so a test can report a replacement itself.
   */
  function captureSessionReplaced(): (space: MemorySpace) => void {
    let observer: ((space: MemorySpace) => void) | undefined;
    storageManager.subscribeSpaceSessionReplaced = (subscribed) => {
      observer = subscribed;
      return () => {
        observer = undefined;
      };
    };
    return (space) => observer?.(space);
  }

  /**
   * Serves the tracked pattern's route, advertising `identity` for it, and
   * beside it the release time `releasedAt` returns and the pattern move count
   * `moves` returns, each when that is not `undefined`.
   */
  function servingFetch(
    identity: () => string,
    contents: () => string,
    record?: (url: URL, init?: RequestInit) => void,
    releasedAt?: () => string | undefined,
    moves?: () => string | undefined,
  ): RuntimeFetch {
    return (input, init) => {
      const url = new URL(
        input instanceof Request
          ? input.url
          : input instanceof URL
          ? input.href
          : input,
      );
      record?.(url, init);
      if (url.pathname === PARENT_PATH) {
        if (!url.searchParams.has("identity")) {
          return Promise.resolve(new Response(parentSource));
        }
        const released = releasedAt?.();
        const counted = moves?.();
        return Promise.resolve(
          new Response(identity(), {
            headers: {
              ...(released === undefined ? {} : { "CF-Released-At": released }),
              ...(counted === undefined
                ? {}
                : { "CF-Pattern-Key-Moves": counted }),
            },
          }),
        );
      }
      if (url.pathname === SOURCE_PATH) {
        return Promise.resolve(new Response(contents()));
      }
      return Promise.resolve(new Response("not found", { status: 404 }));
    };
  }

  const refuseEveryFetch: RuntimeFetch = () =>
    Promise.reject(new Error("this origin must not be fetched"));

  describe("origins nothing follows", () => {
    it("reports a piece with no recorded origin as detached", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      expect(await reconcile(piece)).toBe("detached");
      expect(getPatternSource(piece)).toBeUndefined();
    });

    it("does not fetch a rooted path that names no pattern route", async () => {
      // Resolving such a path against the host reaches whatever the site
      // serves for an unrouted path — the shell answers 200 with its own HTML
      // for any of them — so it names no source at all.
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, "/participant-identity-card.tsx");

      expect(await reconcile(piece)).toBe("unusable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(getPatternSource(piece)).toBe("/participant-identity-card.tsx");
    });

    it("does not follow a string that is no URL at all", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      await stampSource(piece, "custom");
      expect(await reconcile(piece)).toBe("unusable");
      expect(getPatternSource(piece)).toBe("custom");
    });

    it("does not follow a URL whose scheme serves no program", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      await stampSource(piece, "file:///etc/passwd");
      expect(await reconcile(piece)).toBe("unusable");
    });
  });

  describe("a legacy rooted path", () => {
    it("becomes the system ref naming the same file, and then follows it", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = await preparePiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_PATH);

      expect(await reconcile(piece)).toBe("migrated");
      expect(getPatternSource(piece)).toBe(PARENT_SOURCE);
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      // Re-spelling the origin is an origin change to the history, which is
      // the accepted cost of migrating in place: this pair is what a reader of
      // the source panel sees once, per piece, and never again.
      expect(getPieceSourceRevisions(piece).map((entry) => entry.operation))
        .toEqual(["baseline", "origin-update"]);
      // The baseline keeps the path the piece actually carried, alongside the
      // absolute URL it resolved to, so the panel can show a reader what the
      // piece stored before the migration rewrote it.
      expect(getPieceSourceRevisions(piece).map((entry) => entry.origin))
        .toEqual([
          new URL(PARENT_PATH, runtime.apiUrl).href,
          PARENT_SOURCE,
        ]);
      expect(getPieceSourceRevisions(piece)[0].recordedOrigin).toBe(
        PARENT_PATH,
      );
    });

    it("becomes the system ref from the absolute spelling on its own host", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = await preparePiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      // The spelling a piece carries once a source transition recorded its
      // route path against the space's host.
      const legacyOrigin = new URL(PARENT_PATH, runtime.apiUrl).href;
      await stampSource(piece, legacyOrigin);

      expect(await reconcile(piece)).toBe("migrated");
      expect(getPatternSource(piece)).toBe(PARENT_SOURCE);
    });

    it("leaves the same path on another host unusable", async () => {
      // Re-pointing it at this toolshed would change which host the piece
      // follows, which is a change of source rather than of spelling. It names
      // an endpoint outside this deployment, which is no origin at all, so the
      // piece keeps what it runs and carries a string a person can repair.
      const foreign = `https://elsewhere.test${PARENT_PATH}`;
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, foreign);

      expect(await reconcile(piece)).toBe("unusable");
      expect(getPatternSource(piece)).toBe(foreign);
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });
  });

  describe("a system pattern this deployment serves", () => {
    for (const mode of ["current", "updated", "entry-only host"]) {
      it(`retains attached source roots with a ${mode} origin`, async () => {
        const root = await Deno.makeTempDir({ prefix: "complete-origin-" });
        const attached = "/api/patterns/system/attached%20root.ts";
        const attachment = "export const attached = true;\n";
        const initialProgram = parentProgram(source("v1"));
        initialProgram.sourceRoots = [attached];
        initialProgram.files.push({ name: attached, contents: attachment });
        try {
          await Deno.mkdir(`${root}/system`);
          await Deno.writeTextFile(
            `${root}/system/reconcile-parent.tsx`,
            parentSource,
          );
          await Deno.writeTextFile(
            `${root}/system/reconcile-target.tsx`,
            source(mode === "updated" ? "v2" : "v1"),
          );
          await Deno.writeTextFile(
            `${root}/system/attached root.ts`,
            attachment,
          );
          const route = new PatternsRoute(root);
          createRuntime(async (input, init) => {
            const url = new URL(
              input instanceof Request ? input.url : input.toString(),
            );
            if (mode === "entry-only host") {
              url.searchParams.delete("sourceRoot");
            }
            return await route.serve(new Request(url, init)) ??
              new Response("not found", { status: 404 });
          });
          const space = signer.did();
          const initial = await runtime.patternManager.compilePattern(
            initialProgram,
            { space },
          );
          const piece = runtime.getCell<{ marker?: string }>(
            space,
            `attached-${mode}`,
          );
          await runtime.setup(undefined, initial, {}, piece);
          const originalRef = getPatternIdentityRef(piece)!;
          await stampSource(piece, PARENT_SOURCE);
          expect(await reconcile(piece)).toBe(
            mode === "entry-only host" ? "mismatched" : mode,
          );
          const currentRef = getPatternIdentityRef(piece)!;
          if (mode !== "updated") expect(currentRef).toEqual(originalRef);
          const stored = await runtime.patternManager
            .getPatternSourceProgramByIdentity(currentRef.identity, space);
          expect(stored?.sourceRoots).toEqual([attached]);
          expect(stored?.files.find((file) => file.name === attached)?.contents)
            .toBe(attachment);
          expect(await runtime.start(piece)).toBe(true);
          await runtime.idle();
          expect((await piece.pull())?.marker).toBe(
            mode === "updated" ? "v2" : "v1",
          );
        } finally {
          await Deno.remove(root, { recursive: true });
        }
      });
    }

    it("records an origin that answers for the entry but not for the attached source roots", async () => {
      // The entry's identity alone differs from what the piece runs, which
      // folds in its attached root, so the identity is asked again with the
      // roots named, and that is the request the host does not answer.
      const attached = "/api/patterns/system/attached.ts";
      const program = parentProgram(source("v1"));
      program.sourceRoots = [attached];
      program.files.push({
        name: attached,
        contents: "export const attached = true;\n",
      });
      const requested: string[][] = [];
      createRuntime((input) => {
        const url = new URL(input instanceof Request ? input.url : input);
        const roots = url.searchParams.getAll("sourceRoot");
        requested.push(roots);
        return Promise.resolve(
          roots.length === 0
            ? new Response("an-entry-only-identity")
            : new Response("unavailable", { status: 503 }),
        );
      });
      const initial = await runtime.patternManager.compilePattern(program, {
        space: signer.did(),
      });
      const piece = runtime.getCell<{ marker?: string }>(
        signer.did(),
        `attached-unanswered-${crypto.randomUUID()}`,
      );
      await runtime.setup(undefined, initial, {}, piece);
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unavailable");

      expect(requested).toEqual([[], [attached]]);
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "unreachable",
        origin: PARENT_SOURCE,
        detail: "the origin answered 503",
      });
    });

    it("asks the identity route first, and stops there when nothing moved", async () => {
      const v1Identity = await identityFor(source("v1"));
      const requested: Array<{ href: string; cache?: RequestCache }> = [];
      const piece = await preparePiece(
        servingFetch(
          () => v1Identity,
          () => source("v1"),
          (url, init) => requested.push({ href: url.href, cache: init?.cache }),
        ),
      );
      await stampSource(piece, PARENT_SOURCE);

      using sourceReads = spy(
        runtime.patternManager,
        "getPatternSourceProgramByIdentity",
      );
      expect(await reconcile(piece)).toBe("current");
      expect(sourceReads.calls).toHaveLength(0);
      // One conditional request, and no source downloaded behind it.
      expect(requested).toEqual([{
        href: `http://toolshed.test${PARENT_PATH}?identity=`,
        cache: "no-cache",
      }]);
    });

    it("adopts newer source and stages it over the document", async () => {
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("updated");
      expect(getPatternIdentityRef(piece)).toEqual({
        identity: v2Identity,
        symbol: SYMBOL,
      });
      expect(getPieceSourceRevisions(piece).at(-1)?.operation).toBe(
        "origin-update",
      );
      // The piece was not running, so nothing else would have staged the new
      // pattern over its document: reading it must now produce v2.
      expect(await runtime.start(piece)).toBe(true);
      await runtime.idle();
      expect((await piece.pull())?.marker).toBe("v2");
    });

    describe("a value stamp an earlier attempt left on the piece's result", () => {
      // A release adopted on open is a setup the runtime starts on its own
      // (`runtimeStarted`): its transaction holds none of the reads that
      // chose the release.

      /**
       * Sets up `first` (v1 of the noted pattern unless given), plants a
       * derived value stamp at the root of its result, or of its
       * sub-pattern's result with `nested`, starts the piece with `running`,
       * adopts `next` as the newer release, and returns that root's derived
       * value confidentiality afterward.
       */
      const stampAfterAdopting = async (
        next: string,
        options: { first?: string; nested?: boolean; running?: boolean } = {},
      ): Promise<unknown[]> => {
        const nextIdentity = await identityFor(next);
        createRuntime(servingFetch(() => nextIdentity, () => next));
        const space = signer.did();
        const initial = await runtime.patternManager.compilePattern(
          parentProgram(options.first ?? sourceWithNote("v1")),
          { space },
        );
        const piece = runtime.getCell<{ note?: string; view?: unknown }>(
          space,
          `reconcile-${crypto.randomUUID()}`,
        );
        await runtime.setup(undefined, initial, {}, piece);
        if (options.running) {
          expect(await runtime.start(piece)).toBe(true);
          await runtime.idle();
        }
        const link = options.nested
          ? (() => {
            const tx = runtime.edit();
            try {
              const { space, id, scope } = piece.withTx(tx).key("view")
                .resolveAsCell().getAsNormalizedFullLink();
              return { space, id, scope, path: [] };
            } finally {
              tx.abort("address read");
            }
          })()
          : piece.getAsNormalizedFullLink();
        const document: IMemorySpaceAddress = {
          space: link.space,
          scope: link.scope,
          id: link.id,
          path: [],
        };
        const planted = await runtime.editWithRetry((tx) => {
          writeSeedEnvelopeDoc(tx, space);
          const cfc = (storedFields(tx, document).cfc ?? {
            version: 1,
            schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
            labelMap: { version: 1, entries: [] },
          }) as { labelMap: { entries: FabricValue[] } };
          seedStoredEnvelope(tx, { ...document, path: ["cfc"] }, {
            ...cfc,
            labelMap: {
              ...cfc.labelMap,
              entries: [...cfc.labelMap.entries, {
                path: [],
                label: { confidentiality: ["bob-secret"] },
                origin: "derived",
                observes: "value",
              }],
            },
          } as FabricValue);
        });
        expect(planted.error).toBeUndefined();
        await stampSource(piece, PARENT_SOURCE);

        expect(await reconcile(piece)).toBe("updated");
        expect(getPatternIdentityRef(piece)).toEqual({
          identity: nextIdentity,
          symbol: SYMBOL,
        });
        await runtime.idle();
        const tx = runtime.edit();
        try {
          return (readStoredCfcMetadata(tx, link)?.labelMap.entries ?? [])
            .filter((entry) =>
              entry.origin === "derived" && entry.observes === "value" &&
              entry.path.length === 0
            ).flatMap((entry) => entry.label.confidentiality ?? []);
        } finally {
          tx.abort("label read");
        }
      };

      it("stays where the newer release leaves the result unchanged", async () => {
        expect(await stampAfterAdopting(sourceWithNote("v2"))).toEqual([
          "bob-secret",
        ]);
      });

      it("comes off where the newer release rewrites the result", async () => {
        expect(await stampAfterAdopting(sourceWithNote("v2", "changed")))
          .toEqual([]);
      });

      it("stays where a running piece swaps to a newer release that leaves the result unchanged", async () => {
        // A running piece also takes the release through its pattern
        // watcher's swap.

        expect(
          await stampAfterAdopting(sourceWithNote("v2"), { running: true }),
        ).toEqual(["bob-secret"]);
      });

      it("stays on a running piece's sub-pattern result the newer release leaves unchanged", async () => {
        // The swap sets the sub-pattern up again in a transaction of its own,
        // which carries the adoption's decision and with it that the runtime
        // started it (`#runDecisionOf` in `runner.ts`), so a view an earlier
        // update hid stays hidden there.

        expect(
          await stampAfterAdopting(sourceWithNestedNote("v2"), {
            first: sourceWithNestedNote("v1"),
            nested: true,
            running: true,
          }),
        ).toEqual(["bob-secret"]);
      });
    });

    it("moves a running piece's pointer and lets its watcher re-instantiate", async () => {
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      await stampSource(piece, PARENT_SOURCE);
      expect(await runtime.start(piece)).toBe(true);
      await runtime.idle();
      expect((await piece.pull())?.marker).toBe("v1");

      expect(await reconcile(piece)).toBe("updated");
      await runtime.idle();
      // A `system:` update grants the candidate the running pattern's writer
      // authority, and the watcher reads that grant before it follows the
      // pointer; `idle()` does not cover that read, the pointer maintenance
      // settle does.
      await runtime.runner.idlePointerMaintenance();
      // Staging belongs to the transaction that moves the pointer whether or
      // not the piece is running, so the completion marker names the candidate
      // and the watcher re-instantiates over a document already set up for it.
      expect(getPatternSetupIdentityRef(piece)).toEqual({
        identity: v2Identity,
        symbol: SYMBOL,
      });
      expect((await piece.pull())?.marker).toBe("v2");
    });

    describe("when the space's memory session is replaced", () => {
      /** A running piece following the tracked pattern's system origin, current
       * at v1, with the route's advertised source switchable to v2. */
      async function followingPiece(record?: (url: URL) => void) {
        const v1Identity = await identityFor(source("v1"));
        const v2Identity = await identityFor(source("v2"));
        let served = "v1";
        const piece = await preparePiece(
          servingFetch(
            () => served === "v1" ? v1Identity : v2Identity,
            () => source(served),
            record,
          ),
        );
        await stampSource(piece, PARENT_SOURCE);
        expect(await runtime.start(piece)).toBe(true);
        expect(await reconcile(piece)).toBe("current");
        return { piece, v1Identity, v2Identity, redeploy: () => served = "v2" };
      }

      async function settle() {
        await runtime.sourceReconciler.idle();
        await runtime.idle();
        await runtime.runner.idlePointerMaintenance();
      }

      it("adopts the source the restarted host serves", async () => {
        const replace = captureSessionReplaced();
        const { piece, v2Identity, redeploy } = await followingPiece();

        redeploy();
        replace(piece.space);
        await settle();

        expect(getPatternIdentityRef(piece)).toEqual({
          identity: v2Identity,
          symbol: SYMBOL,
        });
        expect((await piece.pull())?.marker).toBe("v2");
      });

      it("leaves the piece on its source for a replacement in another space", async () => {
        const replace = captureSessionReplaced();
        const { piece, v1Identity, redeploy } = await followingPiece();
        const other = await Identity.fromPassphrase("another reconciled space");

        redeploy();
        replace(other.did());
        await settle();

        expect(getPatternIdentityRef(piece)).toEqual({
          identity: v1Identity,
          symbol: SYMBOL,
        });
      });

      it("revalidates an unchanged piece once per replacement", async () => {
        const replace = captureSessionReplaced();
        const requests: string[] = [];
        const { piece } = await followingPiece((url) => {
          if (url.searchParams.has("identity")) requests.push(url.href);
        });
        requests.length = 0;

        replace(piece.space);
        await settle();

        expect(requests).toHaveLength(1);
      });

      it("leaves a piece stopped while its legacy origin migrated on its source", async () => {
        const replace = captureSessionReplaced();
        const v1Identity = await identityFor(source("v1"));
        const v2Identity = await identityFor(source("v2"));
        let served = "v1";
        const piece = await preparePiece(
          servingFetch(
            () => served === "v1" ? v1Identity : v2Identity,
            () => source(served),
          ),
        );
        await stampSource(piece, PARENT_PATH);
        expect(await runtime.start(piece)).toBe(true);

        const entered = defer<void>();
        const release = defer<void>();
        const read = runtime.patternManager.getPatternSourceProgramByIdentity
          .bind(runtime.patternManager);
        const held = stub(
          runtime.patternManager,
          "getPatternSourceProgramByIdentity",
          async (...args) => {
            entered.resolve();
            await release.promise;
            return await read(...args);
          },
        );
        try {
          const reconciled = reconcile(piece);
          await entered.promise;
          runtime.runner.stop(piece);
          release.resolve();
          await reconciled;
        } finally {
          held.restore();
        }

        served = "v2";
        replace(piece.space);
        await settle();

        expect(getPatternIdentityRef(piece)).toEqual({
          identity: v1Identity,
          symbol: SYMBOL,
        });
      });

      it("leaves the piece on its source once it stopped following", async () => {
        const replace = captureSessionReplaced();
        const { piece, v1Identity, redeploy } = await followingPiece();

        runtime.sourceReconciler.unwatch(piece);
        redeploy();
        replace(piece.space);
        await settle();

        expect(getPatternIdentityRef(piece)).toEqual({
          identity: v1Identity,
          symbol: SYMBOL,
        });
      });
    });

    it("treats a pattern index that errors as an artifact that will not load", async () => {
      // Asking whether the running pattern still loads is a question that can
      // fail rather than answer. A failure is read as "it will not load",
      // which sends the pass on to compile the source again.
      const v1Identity = await identityFor(source("v1"));
      const fetched: string[] = [];
      const piece = await preparePiece(
        servingFetch(
          () => v1Identity,
          () => source("v1"),
          // The identity route and the source download share a pathname, so
          // only a request WITHOUT the identity query proves a download.
          (url) => {
            if (!url.searchParams.has("identity")) fetched.push(url.pathname);
          },
        ),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      const manager = runtime.patternManager;
      const load = manager.loadPatternByIdentity.bind(manager);
      manager.loadPatternByIdentity = (...args: Parameters<typeof load>) =>
        args[0] === originalRef!.identity
          ? Promise.reject(new Error("the pattern index is unreadable"))
          : load(...args);
      try {
        expect(await reconcile(piece)).toBe("current");
      } finally {
        manager.loadPatternByIdentity = load;
      }
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(fetched).toEqual([PARENT_PATH, SOURCE_PATH]);
    });

    it("keeps the running source when the candidate compiles to no identity", async () => {
      // Nothing can point a piece at source that has no identity to point at,
      // so a candidate the compiler produces without one is refused rather
      // than adopted under whatever the piece already records.
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      const manager = runtime.patternManager;
      const entryRef = manager.getArtifactEntryRef.bind(manager);
      manager.getArtifactEntryRef = () => undefined;
      try {
        expect(await reconcile(piece)).toBe("invalid");
      } finally {
        manager.getArtifactEntryRef = entryRef;
      }
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("records the pattern it displaced when its source is gone", async () => {
      // A piece whose own source this space no longer holds has nothing left
      // to protect: it cannot be set up again at all, so the origin's source
      // is a rescue. What the rescue replaced is recorded, because after the
      // pointer moves nothing else names it.
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      const originalRef = getPatternIdentityRef(piece)!;
      await stampSource(piece, PARENT_SOURCE);

      const manager = runtime.patternManager;
      const program = manager.getPatternSourceProgramByIdentity.bind(manager);
      manager.getPatternSourceProgramByIdentity = (
        ...args: Parameters<typeof program>
      ) =>
        args[0] === originalRef.identity
          ? Promise.resolve(undefined)
          : program(...args);
      try {
        expect(await reconcile(piece)).toBe("updated");
      } finally {
        manager.getPatternSourceProgramByIdentity = program;
      }

      expect(getPatternIdentityRef(piece)?.identity).toBe(v2Identity);
      expect(piece.getMetaRaw("displacedPattern")).toMatchObject({
        identity: originalRef.identity,
        symbol: originalRef.symbol,
      });
    });

    it("keeps the running source when the route cannot be reached", async () => {
      const piece = await preparePiece(() =>
        Promise.resolve(new Response("nope", { status: 503 }))
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("keeps the running source when the served source does not compile to the identity it advertises", async () => {
      const v2Identity = await identityFor(source("v2"));
      // Advertises v2 while serving v3: the source is not what the origin says
      // it is, so nothing about it can be trusted.
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v3")),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("mismatched");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("keeps the running source when the identity route names no identity", async () => {
      const piece = await preparePiece(
        servingFetch(() => "", () => source("v2")),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("compiles the advertised source again when the artifact is gone", async () => {
      // The identity route settles only whether the SOURCE moved. A space that
      // no longer holds the compiled artifact for an unchanged identity cannot
      // start the piece, so reconciliation downloads and compiles that source
      // rather than stopping at the identity comparison — which puts the
      // artifact back under the identity the piece already points at.
      const v1Identity = await identityFor(source("v1"));
      const fetched: string[] = [];
      const piece = await preparePiece(
        servingFetch(
          () => v1Identity,
          () => source("v1"),
          // The identity route and the source download share a pathname, so
          // only a request WITHOUT the identity query proves a download.
          (url) => {
            if (!url.searchParams.has("identity")) fetched.push(url.pathname);
          },
        ),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      const manager = runtime.patternManager;
      const load = manager.loadPatternByIdentity.bind(manager);
      manager.loadPatternByIdentity = (...args: Parameters<typeof load>) =>
        args[0] === originalRef!.identity
          ? Promise.resolve(undefined)
          : load(...args);
      try {
        expect(await reconcile(piece)).toBe("current");
      } finally {
        manager.loadPatternByIdentity = load;
      }
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(fetched).toEqual([PARENT_PATH, SOURCE_PATH]);
    });

    it("adopts a candidate that changes the piece contract", async () => {
      // This deployment gates its own patterns where they are released, so a
      // candidate from its own route is taken as it stands.
      const changed = sourceWithChangedContract("v2");
      const changedIdentity = await identityFor(changed);
      const piece = await preparePiece(
        servingFetch(() => changedIdentity, () => changed),
      );
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("updated");
      expect(getPatternIdentityRef(piece)?.identity).toBe(changedIdentity);
    });

    it("keeps a RUNNING piece's pointer when the candidate refuses its data", async () => {
      // Staging the candidate is part of the transition for a running piece
      // too. Were it left to the pattern watcher, the pointer would commit,
      // the watcher's setup would fail, and the next open would find the
      // pointer matching what the origin offers and call the piece current —
      // with the old graph still running and nothing able to undo it.
      const demanding = sourceWithRequiredInput("v2");
      const demandingIdentity = await identityFor(demanding);
      const piece = await preparePiece(
        servingFetch(() => demandingIdentity, () => demanding),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);
      expect(await runtime.start(piece)).toBe(true);
      await runtime.idle();

      expect(await reconcile(piece)).toBe("unapplied");
      await runtime.idle();
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect((await piece.pull())?.marker).toBe("v1");
      expect(getPieceSourceRevisions(piece)).toEqual([]);
    });

    it("keeps the running source when the candidate refuses this piece's data", async () => {
      // Nothing compares the contracts for this origin, so what discovers the
      // problem is staging the candidate over the document: its setup rejects
      // a stored argument the new schema cannot read, the transition fails,
      // and the piece stays on what it has.
      const demanding = sourceWithRequiredInput("v2");
      const demandingIdentity = await identityFor(demanding);
      const piece = await preparePiece(
        servingFetch(() => demandingIdentity, () => demanding),
      );
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unapplied");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(getPieceSourceRevisions(piece)).toEqual([]);
    });

    describe("ordered by the release time its host sends", () => {
      // Each case runs one piece through a sequence of offers, as two hosts
      // serving its space offering different releases would make them, and
      // reads back where the piece settled.

      const EARLIER = "2026-10-16T14:03:00Z";
      const BETWEEN = "2026-10-16T14:33:00Z";
      const LATER = "2026-10-16T15:03:00Z";

      type Offer = {
        marker: "v1" | "v2" | "v3";
        releasedAt?: string;
        moves?: string;
      };

      /**
       * A piece following the tracked pattern's system origin, running v1 with
       * no release time, and a function that makes its host offer `offer` and
       * reconciles the piece against it. Each returns the outcome and the
       * marker of the source the piece then runs. `sourceRequests` lists the
       * path of every request for source rather than for an identity.
       */
      async function followingPiece() {
        const identities = {
          v1: await identityFor(source("v1")),
          v2: await identityFor(source("v2")),
          v3: await identityFor(source("v3")),
        };
        let served: Offer = { marker: "v1" };
        const sourceRequests: string[] = [];
        const piece = await preparePiece(
          servingFetch(
            () => identities[served.marker],
            () => source(served.marker),
            (url) => {
              if (!url.searchParams.has("identity")) {
                sourceRequests.push(url.pathname);
              }
            },
            () => served.releasedAt,
            () => served.moves,
          ),
        );
        await stampSource(piece, PARENT_SOURCE);
        const runningMarker = () => {
          const running = getPatternIdentityRef(piece)?.identity;
          return running === identities.v1
            ? "v1"
            : running === identities.v2
            ? "v2"
            : running === identities.v3
            ? "v3"
            : running;
        };
        const offer = async (next: Offer) => {
          served = next;
          const outcome = await reconcile(piece);
          return { outcome, running: runningMarker() };
        };
        return { piece, identities, offer, sourceRequests };
      }

      function originUpdates(piece: Cell<unknown>) {
        return getPieceSourceRevisions(piece).filter((revision) =>
          revision.operation === "origin-update"
        );
      }

      /**
       * Makes this runtime unable to load `identity` while `when()` returns
       * `true`, as a runtime older than that release is.
       */
      function cannotLoad(
        identity: string,
        when: () => boolean = () => true,
      ) {
        const manager = runtime.patternManager;
        const load = manager.loadPatternByIdentity.bind(manager);
        return stub(
          manager,
          "loadPatternByIdentity",
          (...args: Parameters<typeof load>) =>
            when() && args[0] === identity
              ? Promise.resolve(undefined)
              : load(...args),
        );
      }

      /**
       * Applies to `piece` a transition that leaves the source it runs in
       * place, as a repoint onto that same source does. `alongside` runs in
       * the same transaction, after it.
       */
      async function keepInPlace(
        piece: Cell<unknown>,
        alongside?: (tx: IExtendedStorageTransaction) => void,
      ) {
        const expected = getPieceSourceSnapshot(piece)!;
        const baseline = await preparePieceSourceTransitionBaseline(
          runtime,
          piece,
          expected,
        );
        const kept = await runtime.editWithRetry((tx) => {
          applyPieceSourceTransition(runtime, piece, tx, expected.pattern, {
            revisionId: crypto.randomUUID(),
            baseline,
            timestamp: Date.now(),
            operation: "repoint",
            origin: expected.origin,
            expected,
          });
          alongside?.(tx);
        });
        expect(kept.error).toBeUndefined();
      }

      it("records the release time on the revision that adopts a release", async () => {
        const { piece, offer } = await followingPiece();

        expect(await offer({ marker: "v2", releasedAt: LATER })).toEqual({
          outcome: "updated",
          running: "v2",
        });
        expect(getPieceSourceRevisions(piece).at(-1)?.releasedAt).toBe(
          Date.parse(LATER),
        );
      });

      it("adopts a later release without loading the source it replaces", async () => {
        // Whether this runtime can load the running source decides only an
        // earlier offer, and loading a pattern this runtime has not loaded
        // compiles its whole closure.

        const { identities, offer } = await followingPiece();
        await offer({ marker: "v2", releasedAt: EARLIER });
        using loads = spy(runtime.patternManager, "loadPatternByIdentity");

        expect(await offer({ marker: "v3", releasedAt: LATER })).toEqual({
          outcome: "updated",
          running: "v3",
        });
        expect(
          loads.calls.filter((call) => call.args[0] === identities.v2),
        ).toStrictEqual([]);
      });

      it("keeps a later release when its host offers an earlier one", async () => {
        const { piece, identities, offer } = await followingPiece();
        await offer({ marker: "v2", releasedAt: LATER });

        expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual({
          outcome: "ahead",
          running: "v2",
        });
        expect(originUpdates(piece)).toHaveLength(1);
        // The record says the piece follows its origin, and names the source
        // it runs, which the later release offered.
        expect(getPieceReconciliation(piece)).toMatchObject({
          outcome: "followed",
          offered: { identity: identities.v2, symbol: SYMBOL },
        });
      });

      it("logs at debug level the earlier release it does not adopt, and nothing for the later one it does", async () => {
        const { piece, identities, offer } = await followingPiece();
        using debug = spy(reconcileLogger, "debug");

        await offer({ marker: "v2", releasedAt: LATER });
        expect(debugLogged(debug, "reconcile-earlier-release")).toEqual([]);

        await offer({ marker: "v1", releasedAt: EARLIER });
        expect(debugLogged(debug, "reconcile-earlier-release")).toEqual([[
          "not adopting an earlier release than the one this piece runs",
          piece.space,
          piece.sourceURI,
          { identity: identities.v1, symbol: SYMBOL },
        ]]);
      });

      it("keeps a later release when the revision that last kept it in place records no release time", async () => {
        // A runtime that does not carry the running source's release time onto
        // a revision leaving that source in place writes the revision without
        // one, and the transition clears the record that confirmed it. The
        // revision that adopted the source still records its time.

        const { piece, identities, offer } = await followingPiece();
        await offer({ marker: "v2", releasedAt: LATER });
        await keepInPlace(piece, (tx) => {
          const history = piece.withTx(tx).getMetaRaw(
            "pieceSourceHistory",
          ) as Record<string, unknown>[];
          const { releasedAt: _carried, ...untimed } = history.at(-1)!;
          piece.withTx(tx).setMetaRaw(
            "pieceSourceHistory",
            [...history.slice(0, -1), untimed] as FabricValue,
            rawMetaWriteAuthorization,
          );
        });
        expect(
          getPieceSourceRevisions(piece).map(({ pattern, releasedAt }) => ({
            identity: pattern.identity,
            releasedAt,
          })).slice(-2),
        ).toEqual([
          { identity: identities.v2, releasedAt: Date.parse(LATER) },
          { identity: identities.v2, releasedAt: undefined },
        ]);
        expect(getPieceReconciliation(piece)).toBeUndefined();

        expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual({
          outcome: "ahead",
          running: "v2",
        });
        expect(originUpdates(piece)).toHaveLength(1);
        expect(getPieceReconciliation(piece)?.confirmed).toEqual({
          identity: identities.v2,
          releasedAt: Date.parse(LATER),
        });
      });

      it("settles on the later of two releases its hosts offer in turn", async () => {
        const { piece, offer } = await followingPiece();
        const outcomes: string[] = [];
        const round = async () => {
          outcomes.push(
            (await offer({ marker: "v2", releasedAt: LATER })).outcome,
            (await offer({ marker: "v1", releasedAt: EARLIER })).outcome,
          );
        };
        await round();
        // Once the piece has settled, the alternation is a read: the record
        // an earlier offer leaves is the one the later offer leaves.
        using writes = spy(runtime, "editWithRetry");
        await round();
        await round();

        expect(writes.calls).toHaveLength(0);
        expect(outcomes).toEqual([
          "updated",
          "ahead",
          "current",
          "ahead",
          "current",
          "ahead",
        ]);
        expect(originUpdates(piece)).toHaveLength(1);
      });

      it("adopts a later release of the source an earlier release replaced", async () => {
        // Deploying an earlier commit again, to roll a bad release back, is a
        // later release than the one it rolls back.

        const { offer } = await followingPiece();
        await offer({ marker: "v2", releasedAt: EARLIER });

        expect(await offer({ marker: "v1", releasedAt: LATER })).toEqual({
          outcome: "updated",
          running: "v1",
        });
      });

      it("keeps a stated release when its host states no release time", async () => {
        const { offer } = await followingPiece();
        await offer({ marker: "v2", releasedAt: LATER });

        expect(await offer({ marker: "v1" })).toEqual({
          outcome: "ahead",
          running: "v2",
        });
      });

      it("adopts a stated release over source adopted without one, and keeps it", async () => {
        const { piece, offer } = await followingPiece();
        expect(await offer({ marker: "v2" })).toEqual({
          outcome: "updated",
          running: "v2",
        });
        expect(getPieceSourceRevisions(piece).at(-1)?.releasedAt)
          .toBeUndefined();

        expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual({
          outcome: "updated",
          running: "v1",
        });
        expect(await offer({ marker: "v2" })).toEqual({
          outcome: "ahead",
          running: "v1",
        });
      });

      it("adopts different source offered at the same release time", async () => {
        const { offer } = await followingPiece();
        await offer({ marker: "v2", releasedAt: LATER });

        expect(await offer({ marker: "v1", releasedAt: LATER })).toEqual({
          outcome: "updated",
          running: "v1",
        });
      });

      it("reports a later release of the running source as current", async () => {
        const { piece, offer } = await followingPiece();
        await offer({ marker: "v2", releasedAt: EARLIER });

        expect(await offer({ marker: "v2", releasedAt: LATER })).toEqual({
          outcome: "current",
          running: "v2",
        });
        expect(originUpdates(piece)).toHaveLength(1);
      });

      describe("when a later release offers the source the piece runs", () => {
        // A release between the one the piece adopted and the one that later
        // offered the same source again is earlier than what the piece runs:
        // still served by an instance a deploy left behind, it is the release
        // a rollback replaced.

        it("keeps that source against a release between the two", async () => {
          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: EARLIER });

          expect(await offer({ marker: "v2", releasedAt: LATER })).toEqual({
            outcome: "current",
            running: "v2",
          });
          expect(getPieceReconciliation(piece)?.confirmed).toEqual({
            identity: identities.v2,
            releasedAt: Date.parse(LATER),
          });
          expect(await offer({ marker: "v1", releasedAt: BETWEEN })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
          expect(originUpdates(piece)).toHaveLength(1);
        });

        it("gives a source adopted with no release time the time that confirms it", async () => {
          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2" });

          expect(await offer({ marker: "v2", releasedAt: LATER })).toEqual({
            outcome: "current",
            running: "v2",
          });
          expect(getPieceReconciliation(piece)?.confirmed).toEqual({
            identity: identities.v2,
            releasedAt: Date.parse(LATER),
          });
          expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
        });

        it("carries the time that confirms a source adopted with no release time onto a revision that leaves it in place", async () => {
          // The record is the only place that time is kept, and the
          // transition clears the record.

          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2" });
          await offer({ marker: "v2", releasedAt: LATER });
          expect(
            getPieceSourceRevisions(piece).map(({ releasedAt }) => releasedAt),
          ).not.toContain(Date.parse(LATER));

          await keepInPlace(piece);

          expect(getPieceReconciliation(piece)).toBeUndefined();
          expect(getPieceSourceRevisions(piece).at(-1)).toMatchObject({
            pattern: { identity: identities.v2 },
            releasedAt: Date.parse(LATER),
          });
          expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
        });

        it("keeps the later release time across an attempt that cannot read one", async () => {
          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: EARLIER });
          await offer({ marker: "v2", releasedAt: LATER });

          expect(
            (await offer({ marker: "v2", releasedAt: "yesterday" })).outcome,
          )
            .toBe("unavailable");
          expect(getPieceReconciliation(piece)?.confirmed).toEqual({
            identity: identities.v2,
            releasedAt: Date.parse(LATER),
          });
          expect(await offer({ marker: "v1", releasedAt: BETWEEN })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
        });

        it("keeps the later release time when an earlier release offers the same source", async () => {
          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: EARLIER });
          await offer({ marker: "v2", releasedAt: LATER });

          expect(await offer({ marker: "v2", releasedAt: BETWEEN })).toEqual({
            outcome: "current",
            running: "v2",
          });
          expect(getPieceReconciliation(piece)?.confirmed).toEqual({
            identity: identities.v2,
            releasedAt: Date.parse(LATER),
          });
        });
      });

      describe("when another runtime confirms a later release meanwhile", () => {
        // Another runtime reconciling the same piece can confirm the running
        // source at a later release while this one is part way through. The
        // order is read again where this one writes, so it neither adopts the
        // release that confirmation overtook nor moves the confirmed time
        // back.

        /** Records, as another runtime would, `identity` confirmed at `at`. */
        async function confirmElsewhere(
          piece: Cell<unknown>,
          identity: string,
          at: string,
        ) {
          const written = await runtime.editWithRetry((tx) => {
            setPieceReconciliation(piece, tx, {
              outcome: "followed",
              at: Date.now(),
              origin: PARENT_SOURCE,
              offered: { identity, symbol: SYMBOL },
              confirmed: { identity, releasedAt: Date.parse(at) },
            });
          });
          expect(written.error).toBeUndefined();
        }

        it("does not adopt a release that confirmation makes earlier", async () => {
          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: EARLIER });
          const sync = runtime.runner.syncStoredPieceCells.bind(runtime.runner);
          using _overtaken = stub(
            runtime.runner,
            "syncStoredPieceCells",
            async (...args: Parameters<typeof sync>) => {
              await confirmElsewhere(piece, identities.v2, LATER);
              return sync(...args);
            },
          );

          expect(await offer({ marker: "v1", releasedAt: BETWEEN })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
          expect(originUpdates(piece)).toHaveLength(1);
          expect(getPieceReconciliation(piece)?.confirmed).toEqual({
            identity: identities.v2,
            releasedAt: Date.parse(LATER),
          });
        });

        it("loads the source it runs once to decide an offer that confirmation makes earlier only at its commit", async () => {
          // The confirmation lands after the pass has read the history and
          // before its commit, so the pass has not asked whether this runtime
          // can load the running source. The commit that finds the offer
          // earlier declines, and is made again with the answer.

          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: EARLIER });
          let prepared = false;
          let confirmed = false;
          const sync = runtime.runner.syncStoredPieceCells.bind(runtime.runner);
          using _prepared = stub(
            runtime.runner,
            "syncStoredPieceCells",
            async (...args: Parameters<typeof sync>) => {
              await sync(...args);
              prepared = true;
            },
          );
          const edit = runtime.editWithRetry.bind(runtime);
          using _overtaken = stub(
            runtime,
            "editWithRetry",
            async (...args: Parameters<typeof edit>) => {
              if (prepared && !confirmed) {
                confirmed = true;
                await confirmElsewhere(piece, identities.v2, LATER);
              }
              return edit(...args);
            },
          );
          using loads = spy(runtime.patternManager, "loadPatternByIdentity");

          expect(await offer({ marker: "v1", releasedAt: BETWEEN })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
          expect(confirmed).toBe(true);
          expect(
            loads.calls.filter((call) => call.args[0] === identities.v2),
          ).toHaveLength(1);
          expect(originUpdates(piece)).toHaveLength(1);
        });

        it("keeps that later time when this one confirms the same source earlier", async () => {
          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: EARLIER });
          const load = runtime.patternManager.loadPatternByIdentity.bind(
            runtime.patternManager,
          );
          let confirmed = false;
          using _confirming = stub(
            runtime.patternManager,
            "loadPatternByIdentity",
            async (...args: Parameters<typeof load>) => {
              if (!confirmed) {
                confirmed = true;
                await confirmElsewhere(piece, identities.v2, LATER);
              }
              return load(...args);
            },
          );

          expect(await offer({ marker: "v2", releasedAt: BETWEEN })).toEqual({
            outcome: "current",
            running: "v2",
          });
          expect(confirmed).toBe(true);
          expect(getPieceReconciliation(piece)?.confirmed).toEqual({
            identity: identities.v2,
            releasedAt: Date.parse(LATER),
          });
        });

        it("does not adopt a release that confirmation makes earlier than a running source this runtime cannot load but moved to", async () => {
          // The offer is later than the running source when this pass begins,
          // so only the commit can find it earlier, and only the history the
          // commit reads can say this runtime is behind what the piece runs.

          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: EARLIER });
          using _unloadable = cannotLoad(identities.v2);
          const sync = runtime.runner.syncStoredPieceCells.bind(runtime.runner);
          using _overtaken = stub(
            runtime.runner,
            "syncStoredPieceCells",
            async (...args: Parameters<typeof sync>) => {
              await confirmElsewhere(piece, identities.v2, LATER);
              return sync(...args);
            },
          );

          expect(await offer({ marker: "v1", releasedAt: BETWEEN })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
          expect(originUpdates(piece)).toHaveLength(1);
        });
      });

      describe("when this runtime cannot load the running pattern", () => {
        // A runtime cannot load a pattern every runtime has lost, and cannot
        // load a release newer than itself either. Only the piece's history
        // tells the two apart: a recorded move to the running source means
        // some runtime loaded it, so this one is behind it.

        it("adopts an earlier release the history records no move from", async () => {
          // Nothing says any runtime can load the running source, so the piece
          // has nothing it can start, and the earlier release is a rescue.

          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: LATER });
          using _unloadable = cannotLoad(identities.v2);

          expect(await offer({ marker: "v3", releasedAt: EARLIER })).toEqual({
            outcome: "updated",
            running: "v3",
          });
          expect(originUpdates(piece)).toHaveLength(2);
        });

        it("leaves the rescue unapplied when the host's table records more moves than this runtime's", async () => {
          // A rescue records succession as any adoption does, so it waits for
          // a runtime that knows the host's moves, as any release does.

          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: LATER });
          using _unloadable = cannotLoad(identities.v2);

          expect(
            await offer({
              marker: "v3",
              releasedAt: EARLIER,
              moves: String(PATTERN_KEY_MOVE_COUNT + 1),
            }),
          ).toEqual({ outcome: "behind", running: "v2" });
          expect(originUpdates(piece)).toHaveLength(1);
          expect(getPieceReconciliation(piece)).toMatchObject({
            outcome: "unapplied",
            offered: { identity: identities.v3, symbol: SYMBOL },
          });
        });

        it("keeps a later release whose move from the earlier one the history records", async () => {
          const { piece, identities, offer, sourceRequests } =
            await followingPiece();
          await offer({ marker: "v2", releasedAt: LATER });
          using _unloadable = cannotLoad(identities.v2);
          sourceRequests.length = 0;

          expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual({
            outcome: "ahead",
            running: "v2",
          });
          // The identity's answer settles it: the earlier source is not fetched.
          expect(sourceRequests).toEqual([]);
          expect(originUpdates(piece)).toHaveLength(1);
          expect(getPieceReconciliation(piece)).toMatchObject({
            outcome: "followed",
            offered: { identity: identities.v2, symbol: SYMBOL },
          });
        });

        it("stays on the later release while a runtime that can load it shares the piece", async () => {
          // Partway through a deploy, a host still serving the earlier release
          // offers it to a runtime too old to load the later one, and a host
          // serving the later release offers that to a runtime that can.

          const { piece, identities, offer } = await followingPiece();
          await offer({ marker: "v2", releasedAt: LATER });
          let stale = false;
          using _unloadable = cannotLoad(identities.v2, () => stale);
          const outcomes: unknown[] = [];
          for (let cycle = 0; cycle < 2; cycle++) {
            stale = true;
            outcomes.push(await offer({ marker: "v1", releasedAt: EARLIER }));
            stale = false;
            outcomes.push(await offer({ marker: "v2", releasedAt: LATER }));
          }

          expect(outcomes).toEqual([
            { outcome: "ahead", running: "v2" },
            { outcome: "current", running: "v2" },
            { outcome: "ahead", running: "v2" },
            { outcome: "current", running: "v2" },
          ]);
          expect(originUpdates(piece)).toHaveLength(1);
        });

        describe("when no offer states a release time", () => {
          // Without release times nothing orders the offer against what the
          // piece runs. A host a deploy has not restarted yet and a deliberate
          // rollback across a runtime too old to load the later source offer
          // the same thing, the source the history records moving from, and
          // only the rollback leaves no runtime that can start the later one.

          it("adopts the source its history records moving from, as a rollback", async () => {
            const { piece, identities, offer } = await followingPiece();
            await offer({ marker: "v2" });
            using _unloadable = cannotLoad(identities.v2);

            expect(await offer({ marker: "v1" })).toEqual({
              outcome: "updated",
              running: "v1",
            });
            expect(originUpdates(piece)).toHaveLength(2);
          });
        });

        describe("when the move to it displaced the earlier release without a baseline", () => {
          // A transition whose predecessor's source is not retained records no
          // baseline revision for it. It names the predecessor in
          // `displacedPattern`, stamped with the transition's own timestamp.

          /**
           * Rewrites `piece`'s history as such a transition leaves it: the
           * adopting revision alone, and `displacedPattern` naming `displaced`
           * at `displacedAt`, which defaults to that revision's timestamp.
           */
          async function displaceWithoutBaseline(
            piece: Cell<unknown>,
            displaced: string,
            displacedAt = getPieceSourceRevisions(piece).at(-1)!.timestamp,
          ) {
            const written = await runtime.editWithRetry((tx) => {
              const history = piece.withTx(tx).getMetaRaw(
                "pieceSourceHistory",
              ) as unknown[];
              piece.withTx(tx).setMetaRaw(
                "pieceSourceHistory",
                history.slice(-1) as FabricValue,
                rawMetaWriteAuthorization,
              );
              piece.withTx(tx).setMetaRaw("displacedPattern", {
                identity: displaced,
                symbol: SYMBOL,
                displacedAt,
              }, rawMetaWriteAuthorization);
            });
            expect(written.error).toBeUndefined();
          }

          it("keeps a later release whose transition displaced the earlier one", async () => {
            const { piece, identities, offer } = await followingPiece();
            await offer({ marker: "v2", releasedAt: LATER });
            await displaceWithoutBaseline(piece, identities.v1);
            expect(
              getPieceSourceRevisions(piece).map(({ pattern }) =>
                pattern.identity
              ),
            ).toEqual([identities.v2]);
            using _unloadable = cannotLoad(identities.v2);

            expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual(
              { outcome: "ahead", running: "v2" },
            );
          });

          it("adopts the earlier release when the displacement matches no recorded revision", async () => {
            const { piece, identities, offer } = await followingPiece();
            await offer({ marker: "v2", releasedAt: LATER });
            await displaceWithoutBaseline(
              piece,
              identities.v1,
              getPieceSourceRevisions(piece).at(-1)!.timestamp - 1,
            );
            using _unloadable = cannotLoad(identities.v2);

            expect(await offer({ marker: "v1", releasedAt: EARLIER })).toEqual(
              { outcome: "updated", running: "v1" },
            );
          });
        });
      });

      it("keeps the running source when its host's release time is not a time", async () => {
        const { piece, offer } = await followingPiece();

        expect(await offer({ marker: "v2", releasedAt: "yesterday" }))
          .toEqual({ outcome: "unavailable", running: "v1" });
        expect(getPieceReconciliation(piece)).toMatchObject({
          outcome: "unreachable",
          detail: 'the origin\'s release time is not a time: `"yesterday"`',
        });
      });
    });

    describe("offered by a host that counts the pattern moves it knows", () => {
      /**
       * A piece following the tracked pattern's system origin, running v1, and
       * a function that makes its host offer `marker` (v2 unless it says)
       * beside the move count `moves` and reconciles the piece against it,
       * returning the outcome and whether the piece then runs v2.
       * `sourceRequests` lists the path of every request for source rather
       * than for an identity.
       */
      async function offeredFromHost() {
        const identities = {
          v1: await identityFor(source("v1")),
          v2: await identityFor(source("v2")),
        };
        let served: { marker: "v1" | "v2"; moves?: string } = {
          marker: "v1",
        };
        const sourceRequests: string[] = [];
        const piece = await preparePiece(
          servingFetch(
            () => identities[served.marker],
            () => source(served.marker),
            (url) => {
              if (!url.searchParams.has("identity")) {
                sourceRequests.push(url.pathname);
              }
            },
            undefined,
            () => served.moves,
          ),
        );
        await stampSource(piece, PARENT_SOURCE);
        const offer = async (
          moves: string | undefined,
          marker: "v1" | "v2" = "v2",
        ) => {
          served = { marker, moves };
          const outcome = await reconcile(piece);
          return {
            outcome,
            updated: getPatternIdentityRef(piece)?.identity === identities.v2,
          };
        };
        return { piece, identities, offer, sourceRequests };
      }

      it("keeps the running source, recording the release unapplied, when the host's table records more moves than this runtime's", async () => {
        const { piece, identities, offer, sourceRequests } =
          await offeredFromHost();

        expect(await offer(String(PATTERN_KEY_MOVE_COUNT + 1))).toEqual({
          outcome: "behind",
          updated: false,
        });
        expect(sourceRequests).toEqual([]);
        expect(getPieceReconciliation(piece)).toMatchObject({
          outcome: "unapplied",
          offered: { identity: identities.v2, symbol: SYMBOL },
          detail:
            `the origin knows ${
              PATTERN_KEY_MOVE_COUNT + 1
            } pattern moves and this runtime ${PATTERN_KEY_MOVE_COUNT}, so a ` +
            "runtime that knows them adopts its release",
        });
      });

      it("compiles the running source again when its artifact is gone, though the host's table records more moves", async () => {
        // Compiling again the source the piece already runs puts its artifact
        // back and adopts nothing, so it records no succession that a move
        // missing from this runtime's table could leave out.

        const { identities, offer, sourceRequests } = await offeredFromHost();
        const manager = runtime.patternManager;
        const load = manager.loadPatternByIdentity.bind(manager);
        manager.loadPatternByIdentity = (...args: Parameters<typeof load>) =>
          args[0] === identities.v1
            ? Promise.resolve(undefined)
            : load(...args);
        try {
          expect(await offer(String(PATTERN_KEY_MOVE_COUNT + 1), "v1"))
            .toEqual({ outcome: "current", updated: false });
        } finally {
          manager.loadPatternByIdentity = load;
        }
        expect(sourceRequests).toEqual([PARENT_PATH, SOURCE_PATH]);
      });

      it("adopts the release when the host's table records as many moves as this runtime's", async () => {
        const { offer } = await offeredFromHost();

        expect(await offer(String(PATTERN_KEY_MOVE_COUNT))).toEqual({
          outcome: "updated",
          updated: true,
        });
      });

      it("adopts the release when the host sends no move count", async () => {
        const { offer } = await offeredFromHost();

        expect(await offer(undefined)).toEqual({
          outcome: "updated",
          updated: true,
        });
      });

      it("keeps the running source when the host's move count is not a count", async () => {
        const { piece, offer } = await offeredFromHost();

        expect(await offer("-1")).toEqual({
          outcome: "unavailable",
          updated: false,
        });
        expect(getPieceReconciliation(piece)).toMatchObject({
          outcome: "unreachable",
          detail: 'the origin\'s pattern move count is not a count: `"-1"`',
        });
      });
    });
  });

  describe("what a reconciliation leaves behind", () => {
    it("records reaching an origin that offers what the piece runs", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = await preparePiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("current");

      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "followed",
        origin: PARENT_SOURCE,
        offered: { identity: v1Identity, symbol: SYMBOL },
      });
    });

    it("reaching the same conclusion again rewrites nothing", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = await preparePiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      await stampSource(piece, PARENT_SOURCE);
      expect(await reconcile(piece)).toBe("current");
      const first = getPieceReconciliation(piece);

      expect(await reconcile(piece)).toBe("current");

      // Opening a piece that is up to date stays a read.
      expect(getPieceReconciliation(piece)).toEqual(first);
    });

    it("rewrites nothing on the first follow of a piece created from its origin that finds it current", async () => {
      // Creating a piece from its origin is its first follow, and records
      // what it concluded. A later follow that finds the same source writes
      // nothing, so a reader of the result document sees no new revision.
      const v1Identity = await identityFor(source("v1"));
      const piece = await createPieceFrom(
        servingFetch(() => v1Identity, () => source("v1")),
        PARENT_SOURCE,
      );
      const created = getPieceReconciliation(piece);
      expect(created).toMatchObject({
        outcome: "followed",
        origin: PARENT_SOURCE,
        offered: { identity: v1Identity, symbol: SYMBOL },
      });

      expect(await reconcile(piece)).toBe("current");

      expect(getPieceReconciliation(piece)).toEqual(created);
    });

    it("records a first follow of a piece created from its origin that concludes otherwise", async () => {
      const piece = await createPieceFrom(
        () => Promise.resolve(new Response("nope", { status: 503 })),
        PARENT_SOURCE,
      );

      expect(await reconcile(piece)).toBe("unavailable");

      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "unreachable",
        origin: PARENT_SOURCE,
        detail: "the origin answered 503",
      });
    });

    it("records an origin it could not reach, and what it answered", async () => {
      const piece = await preparePiece(() =>
        Promise.resolve(new Response("nope", { status: 503 }))
      );
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unavailable");

      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "unreachable",
        origin: PARENT_SOURCE,
        detail: "the origin answered 503",
      });
    });

    it("records a refusal, its reason, and what was offered", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const changed = await runtime.patternManager.compilePattern(
        parentProgram(sourceWithChangedContract("v2")),
        { space: piece.space },
      );
      const changedRef = runtime.patternManager.getArtifactEntryRef(changed)!;
      const origin = `cf:pattern:${changedRef.identity}`;
      await stampSource(piece, origin);

      expect(await reconcile(piece)).toBe("incompatible");

      // A refusal leaves no revision, so without this record it would look
      // exactly like a piece running what its origin offers.
      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "refused",
        reason: "incompatible-schema",
        origin,
        offered: changedRef,
      });
      expect(getPieceReconciliation(piece)?.detail).toContain("schema differs");
    });

    it("records an origin whose route refused the connection", async () => {
      // The commonest way an origin is out of reach is a request that throws
      // rather than answering. Its caller turns that into `unavailable`, so
      // recording has to happen before it gets there.
      const piece = await preparePiece(() =>
        Promise.reject(new Error("connection refused"))
      );
      await stampSource(piece, PARENT_SOURCE);

      // The caller reports it as unavailable, which is what a reader of the
      // outcome sees; the record is what survives past this call.
      expect(await reconcile(piece)).toBe("unavailable");

      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "unreachable",
        origin: PARENT_SOURCE,
        detail: "connection refused",
      });
    });

    it("records as a refusal source that does not compile to the identity its origin advertised", async () => {
      // The host says one thing and serves another, so what it serves is not
      // the source that origin names. Serving it again changes nothing, so it
      // is a refusal with its reason, not an origin out of reach.
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v1")),
      );
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("mismatched");

      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "refused",
        reason: "identity-mismatch",
        origin: PARENT_SOURCE,
        detail: "the source did not match the version its origin advertised",
      });
    });

    it("records why the write that adopts the origin's source did not commit", async () => {
      // The origin answered and its source compiled, so a record saying it
      // could not be reached would point a reader at the network. The write
      // that adopts the source is what did not land, and the commit's own
      // reason is what says where the update stopped.
      const demanding = sourceWithRequiredInput("v2");
      const demandingIdentity = await identityFor(demanding);
      const piece = await preparePiece(
        servingFetch(() => demandingIdentity, () => demanding),
      );
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unapplied");

      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "unapplied",
        origin: PARENT_SOURCE,
        offered: { identity: demandingIdentity, symbol: SYMBOL },
      });
      expect(getPieceReconciliation(piece)?.detail).toContain(
        "updated arguments do not match the candidate schema",
      );
    });

    it("records that the piece changed while its write was being prepared", async () => {
      // A stored argument that moves between the snapshot and the commit
      // declines the write, which the store never sees.
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      await stampSource(piece, PARENT_SOURCE);
      const moved = stub(
        runtime,
        "syncStoredSetupArgument",
        () => Promise.resolve(() => false),
      );
      try {
        expect(await reconcile(piece)).toBe("unapplied");
      } finally {
        moved.restore();
      }

      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "unapplied",
        origin: PARENT_SOURCE,
        offered: { identity: v2Identity, symbol: SYMBOL },
        detail: "the piece changed while its write was being prepared",
      });
    });

    it("settles on a failure that arrives without a message", async () => {
      // An empty reason is dropped when the record is read, so recording one
      // would leave every later attempt rewriting the same conclusion.
      const piece = await preparePiece(() => Promise.reject(new Error()));
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unavailable");
      const first = getPieceReconciliation(piece);
      expect(first).toMatchObject({ outcome: "unreachable" });
      expect(first?.detail).toBe("Error");

      expect(await reconcile(piece)).toBe("unavailable");
      expect(getPieceReconciliation(piece)).toEqual(first);
    });

    it("names a failure that is not an Error at all", async () => {
      const piece = await preparePiece(() => Promise.reject("nope"));
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unavailable");

      expect(getPieceReconciliation(piece)?.detail).toBe("nope");
    });

    it("falls back to a phrase when a failure says nothing at all", async () => {
      // An error with neither message nor name, and nothing else to read.
      const silent = new Error();
      silent.name = "";
      const piece = await preparePiece(() => Promise.reject(silent));
      await stampSource(piece, PARENT_SOURCE);

      expect(await reconcile(piece)).toBe("unavailable");

      // Non-empty, so it survives being read back and the record settles.
      expect(getPieceReconciliation(piece)?.detail).toBe(
        "the origin could not be reached",
      );
    });

    it("names what a fabric origin holds even when nothing moved", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const runningRef = getPatternIdentityRef(piece)!;
      await stampSource(piece, `cf:pattern:${runningRef.identity}`);

      expect(await reconcile(piece)).toBe("current");

      // Nothing moved, and the record still says which source was weighed.
      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "followed",
        offered: runningRef,
      });
    });

    it("says nothing about a piece that records no origin", async () => {
      const piece = await preparePiece(refuseEveryFetch);

      expect(await reconcile(piece)).toBe("detached");

      // The absent origin already says it; a record would only restate it.
      expect(getPieceReconciliation(piece)).toBeUndefined();
    });

    it("says nothing about an origin nothing can follow", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      await stampSource(piece, "not a url");

      expect(await reconcile(piece)).toBe("unusable");

      expect(getPieceReconciliation(piece)).toBeUndefined();
    });
  });

  describe("a write the store refuses for good", () => {
    // Each case refuses the write that adopts the origin's source, and only
    // that write. The adoption is the commit that follows the reconciler
    // loading the piece's stored argument; every other write — the record a
    // pass leaves, a case's own edits — reaches the store.

    const tooLarge = {
      name: "MessageTooLargeError",
      message: "Memory message stands for more than 100000 array slots " +
        "and record members",
      transaction: { marker: "the-whole-refused-transaction" },
    };

    const policyChanged = {
      name: "CfcCommitRefusalError",
      message: "CFC enforcement rejected commit: relevant transaction was " +
        "not prepared: writePolicyAnyOf must remain stable at /messages/*",
      reasons: [
        "cfc-envelope-stability: writePolicyAnyOf must remain stable at " +
        "/messages/*",
      ],
    };

    /**
     * Refuses every adoption with `error`, and counts the refusals.
     * `onRefusal` runs as each refusal is made, before the reconciler sees it.
     */
    function refuseAdoptions(
      error: Record<string, unknown>,
      onRefusal?: () => void,
    ) {
      let adopting = false;
      const counted = { refusals: 0 };
      const loadArgument = runtime.syncStoredSetupArgument.bind(runtime);
      const write = runtime.editWithRetry.bind(runtime);
      const argumentStub = stub(
        runtime,
        "syncStoredSetupArgument",
        (piece) => {
          adopting = true;
          return loadArgument(piece);
        },
      );
      const writeStub = stub(
        runtime,
        "editWithRetry",
        ((fn, maxRetries, options) => {
          if (!adopting) return write(fn, maxRetries, options);
          adopting = false;
          counted.refusals++;
          onRefusal?.();
          return Promise.resolve({ error });
        }) as Runtime["editWithRetry"],
      );
      return {
        get refusals() {
          return counted.refusals;
        },
        [Symbol.dispose]() {
          writeStub.restore();
          argumentStub.restore();
        },
      };
    }

    /** A piece running v1 and following an origin that serves `contents`. */
    async function pieceOffered(contents: string) {
      const identity = await identityFor(contents);
      const piece = await preparePiece(
        servingFetch(() => identity, () => contents),
      );
      await stampSource(piece, PARENT_SOURCE);
      return piece;
    }

    /** The schema hash of the envelope the piece's argument document stores. */
    function argumentEnvelope(piece: Cell<unknown>): string | undefined {
      const tx = runtime.edit();
      try {
        const { space, id, scope } = piece.getArgumentCell()!
          .getAsNormalizedFullLink();
        return readStoredCfcSchemaHash(tx, { space, id, scope });
      } finally {
        tx.abort();
      }
    }

    for (const refusal of [tooLarge, policyChanged]) {
      it(`records a \`${refusal.name}\`, and builds nothing for the same source again`, async () => {
        const v1Identity = await identityFor(source("v1"));
        const v2Identity = await identityFor(source("v2"));
        const piece = await pieceOffered(source("v2"));
        using adoptions = refuseAdoptions(refusal);
        using compiles = spy(runtime.patternManager, "compilePattern");

        expect(await reconcile(piece)).toBe("rejected");
        expect(adoptions.refusals).toBe(1);
        expect(compiles.calls).toHaveLength(1);
        const recorded = getPieceReconciliation(piece);
        // The store refused the source rather than the origin failing to
        // answer, so the piece says it refused what was offered.
        expect(recorded).toMatchObject({
          outcome: "refused",
          reason: "apply-failed",
          origin: PARENT_SOURCE,
          offered: { identity: v2Identity, symbol: SYMBOL },
          detail: refusal.message,
        });

        expect(await reconcile(piece)).toBe("rejected");
        expect(adoptions.refusals).toBe(1);
        expect(compiles.calls).toHaveLength(1);
        expect(getPieceReconciliation(piece)).toEqual(recorded);
        expect(getPatternIdentityRef(piece)?.identity).toBe(v1Identity);
      });
    }

    it("builds nothing again for a piece stopped and started since", async () => {
      // A host that keeps a piece running stops and starts it again, and
      // reconciles it on each start. A refusal forgotten when the piece stops
      // would be built and sent again on every cycle.

      const piece = await pieceOffered(source("v2"));
      using adoptions = refuseAdoptions(tooLarge);
      expect(await reconcile(piece)).toBe("rejected");

      expect(await runtime.start(piece)).toBe(true);
      runtime.runner.stop(piece);
      expect(await runtime.start(piece)).toBe(true);
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(1);
    });

    it("builds nothing again for a fabric origin's same source", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const v2 = await compileMarkerPattern("v2");
      const v2Ref = runtime.patternManager.getArtifactEntryRef(v2)!;
      await stampSource(piece, `cf:pattern:${v2Ref.identity}`);
      using adoptions = refuseAdoptions(tooLarge);
      using sourceReads = spy(
        runtime.patternManager,
        "getPatternSourceProgramByIdentity",
      );

      expect(await reconcile(piece)).toBe("rejected");
      expect(adoptions.refusals).toBe(1);
      const reads = sourceReads.calls.length;
      expect(reads).toBeGreaterThan(0);

      expect(await reconcile(piece)).toBe("rejected");
      expect(adoptions.refusals).toBe(1);
      expect(sourceReads.calls).toHaveLength(reads);
      expect(getPieceReconciliation(piece)).toMatchObject({
        outcome: "refused",
        reason: "apply-failed",
        offered: v2Ref,
      });
    });

    it("proposes again once the origin offers different source", async () => {
      let served = source("v2");
      let servedIdentity = await identityFor(served);
      const piece = await preparePiece(
        servingFetch(() => servedIdentity, () => served),
      );
      await stampSource(piece, PARENT_SOURCE);
      using adoptions = refuseAdoptions(tooLarge);
      expect(await reconcile(piece)).toBe("rejected");

      served = source("v3");
      servedIdentity = await identityFor(served);
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(2);
      expect(getPieceReconciliation(piece)?.offered).toEqual({
        identity: servedIdentity,
        symbol: SYMBOL,
      });
    });

    for (const refusal of [tooLarge, policyChanged]) {
      it(`builds nothing again after a \`${refusal.name}\` once the piece's stored argument changes`, async () => {
        // A write refused as too large grows with what the piece holds, so a
        // change to its data rarely makes it fit. A write under the schema
        // the piece runs leaves the envelopes a stored envelope's refusal
        // answered for as they were. A piece taking writes keeps either one.

        const piece = await pieceOffered(source("v2"));
        using adoptions = refuseAdoptions(refusal);
        expect(await reconcile(piece)).toBe("rejected");
        const envelope = argumentEnvelope(piece);

        const argument = piece.getArgumentCell<Record<string, string>>()!;
        const edited = await runtime.editWithRetry((tx) => {
          argument.withTx(tx).setRaw({ note: "changed" });
        });
        expect(edited.error).toBeUndefined();
        expect(argument.getRaw()).toEqual({ note: "changed" });
        expect(argumentEnvelope(piece)).toBe(envelope);
        expect(await reconcile(piece)).toBe("rejected");

        expect(adoptions.refusals).toBe(1);
      });
    }

    it("proposes again after a stored envelope's refusal once the envelope the piece's argument stores changes", async () => {
      // A migration that rewrites what the piece stores is what can change
      // the merge's answer.

      const piece = await pieceOffered(sourceWithChangedContract("v2"));
      using adoptions = refuseAdoptions(policyChanged);
      expect(await reconcile(piece)).toBe("rejected");
      const before = argumentEnvelope(piece);

      const labeled = await runtime.editWithRetry((tx) => {
        const argument = piece.withTx(tx).getArgumentCell()!;
        runtime.getCellFromLink(
          {
            ...argument.getAsNormalizedFullLink(),
            schema: {
              type: "object",
              properties: {
                optional: {
                  type: "string",
                  ifc: { confidentiality: ["migrated"] },
                },
              },
            },
          },
          undefined,
          tx,
        ).set({ optional: "migrated" });
      });
      expect(labeled.error).toBeUndefined();
      expect(argumentEnvelope(piece)).not.toBe(before);
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(2);
    });

    it("proposes again once the piece's source state changes", async () => {
      const piece = await pieceOffered(source("v2"));
      using adoptions = refuseAdoptions(tooLarge);
      expect(await reconcile(piece)).toBe("rejected");

      // A revision that keeps both the pattern and the origin, so the source
      // state is all that moves.
      const expected = getPieceSourceSnapshot(piece)!;
      const baseline = await preparePieceSourceTransitionBaseline(
        runtime,
        piece,
        expected,
        { allowUnavailable: true },
      );
      const revised = await runtime.editWithRetry((tx) => {
        applyPieceSourceTransition(runtime, piece, tx, expected.pattern, {
          revisionId: crypto.randomUUID(),
          baseline,
          timestamp: Date.now(),
          operation: "origin-update",
          origin: expected.origin,
          expected,
        });
      });
      expect(revised.error).toBeUndefined();
      expect(getPieceSourceSnapshot(piece)?.revisionId).not.toBe(
        expected.revisionId,
      );
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(2);
    });

    const notForGood = [
      {
        name: "ConflictError",
        message: "stale confirmed read: of:doc at seq 1 conflicted with seq 2",
      },
      {
        name: "SpeculativeBasisError",
        message: "commit read basis names a speculative layer",
      },
      // A flow-control refusal other than a stored envelope's, which a grant
      // can lift.
      {
        name: "CfcCommitRefusalError",
        message: "the write would carry data where policy forbids it",
        reasons: ["the write would carry data where policy forbids it"],
      },
      {
        name: "RowLabelCommitError",
        message: "a row's label forbids the write",
      },
    ];

    for (const refusal of notForGood) {
      it(`proposes again after a \`${refusal.name}\``, async () => {
        const piece = await pieceOffered(source("v2"));
        using adoptions = refuseAdoptions(refusal);

        expect(await reconcile(piece)).toBe("unapplied");
        expect(await reconcile(piece)).toBe("unapplied");

        expect(adoptions.refusals).toBe(2);
        expect(getPieceReconciliation(piece)).toMatchObject({
          outcome: "unapplied",
        });
      });
    }

    it("proposes again after a `CfcCommitRefusalError` that names a stored envelope's refusal only in prose", async () => {
      // The class is read off the reason the boundary tagged, never off the
      // words of one it did not.

      const prose = "writePolicyAnyOf must remain stable at /messages/*";
      const piece = await pieceOffered(source("v2"));
      using adoptions = refuseAdoptions({
        name: "CfcCommitRefusalError",
        message: prose,
        reasons: [prose],
      });

      expect(await reconcile(piece)).toBe("unapplied");
      expect(await reconcile(piece)).toBe("unapplied");

      expect(adoptions.refusals).toBe(2);
    });

    it("proposes again once the space's memory session is replaced", async () => {
      const replace = captureSessionReplaced();
      const piece = await pieceOffered(source("v2"));
      using adoptions = refuseAdoptions(tooLarge);
      expect(await reconcile(piece)).toBe("rejected");

      // The replacement is itself what reconciles a piece following a
      // system origin again.
      replace(piece.space);
      await runtime.sourceReconciler.idle();
      expect(adoptions.refusals).toBe(2);

      expect(await reconcile(piece)).toBe("rejected");
      expect(adoptions.refusals).toBe(2);
    });

    it("proposes again after a refusal received while the space's memory session was replaced", async () => {
      // The refusal answered for the store the session was replaced away
      // from, so the pass the replacement starts proposes again.

      const replace = captureSessionReplaced();
      const piece = await pieceOffered(source("v2"));
      let replaced = false;
      using adoptions = refuseAdoptions(tooLarge, () => {
        if (replaced) return;
        replaced = true;
        replace(piece.space);
      });

      expect(await reconcile(piece)).toBe("rejected");
      await runtime.sourceReconciler.idle();

      expect(adoptions.refusals).toBe(2);
    });

    it("builds nothing again after a refusal received while another space's memory session was replaced", async () => {
      // A replacement stands for the store of its own space only.

      const replace = captureSessionReplaced();
      const other = await Identity.fromPassphrase("another space");
      const piece = await pieceOffered(source("v2"));
      using adoptions = refuseAdoptions(tooLarge, () => replace(other.did()));

      expect(await reconcile(piece)).toBe("rejected");
      await runtime.sourceReconciler.idle();
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(1);
    });

    it("logs a summary of the refusal once, and never the transaction", async () => {
      const v2Identity = await identityFor(source("v2"));
      const piece = await pieceOffered(source("v2"));
      using adoptions = refuseAdoptions(tooLarge);
      using warnings = spy(console, "warn");

      expect(await reconcile(piece)).toBe("rejected");
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(1);
      const refused = warnings.calls.filter((call) =>
        call.args.includes("reconcile-commit-failed")
      );
      expect(refused).toHaveLength(1);
      const logged = refused[0].args
        .map((arg) => typeof arg === "string" ? arg : Deno.inspect(arg))
        .join(" ");
      expect(logged).toContain(
        "refused a source reconciliation's write for good",
      );
      expect(logged).toContain("MessageTooLargeError");
      expect(logged).toContain(tooLarge.message);
      expect(logged).toContain(piece.space);
      expect(logged).toContain(piece.sourceURI);
      expect(logged).toContain(v2Identity);
      expect(logged).not.toContain(tooLarge.transaction.marker);
    });

    it("logs the whole refused failure at debug level once, and then that it proposes nothing", async () => {
      const v2Identity = await identityFor(source("v2"));
      const piece = await pieceOffered(source("v2"));
      using _adoptions = refuseAdoptions(tooLarge);
      using debug = spy(reconcileLogger, "debug");

      expect(await reconcile(piece)).toBe("rejected");
      expect(debugLogged(debug, "reconcile-commit-failed-detail")).toEqual([[
        "the failure the line above summarizes, whole",
        piece.space,
        piece.sourceURI,
        tooLarge,
      ]]);
      expect(debugLogged(debug, "reconcile-refusal-remembered")).toEqual([]);

      expect(await reconcile(piece)).toBe("rejected");
      expect(debugLogged(debug, "reconcile-commit-failed-detail"))
        .toHaveLength(1);
      expect(debugLogged(debug, "reconcile-refusal-remembered")).toEqual([[
        "not proposing source whose adoption was refused for good",
        piece.space,
        piece.sourceURI,
        { identity: v2Identity, symbol: SYMBOL },
      ]]);
    });

    it("proposes again after a stored envelope's refusal when the envelopes cannot be read", async () => {
      // The refusal is remembered by the envelopes the piece stores, so one
      // whose envelopes cannot be read is not remembered at all. The read
      // that follows the refusal is made through an aborted transaction,
      // which refuses it.

      const piece = await pieceOffered(source("v2"));
      const edit = runtime.edit.bind(runtime);
      using adoptions = refuseAdoptions(policyChanged, () => {
        const unreadable = stub(
          runtime,
          "edit",
          (...args: Parameters<typeof edit>) => {
            unreadable.restore();
            const tx = edit(...args);
            tx.abort();
            return tx;
          },
        );
      });

      expect(await reconcile(piece)).toBe("rejected");
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(2);
    });

    it("builds nothing again after a stored envelope's refusal for a piece that records no argument", async () => {
      const piece = await pieceOffered(source("v2"));
      const detached = await runtime.editWithRetry((tx) => {
        piece.withTx(tx).setMetaRaw(
          "argument",
          undefined,
          rawMetaWriteAuthorization,
        );
      });
      expect(detached.error).toBeUndefined();
      expect(piece.getArgumentCell()).toBeUndefined();
      using adoptions = refuseAdoptions(policyChanged);

      expect(await reconcile(piece)).toBe("rejected");
      expect(await reconcile(piece)).toBe("rejected");

      expect(adoptions.refusals).toBe(1);
    });

    describe("a send to a stream only the refused source has", () => {
      // The piece keeps running v1 once its adoption of v2 is refused, and
      // only v2 has the `ping` stream, so a send to it finds no handler.

      /** A piece running v1 whose adoption of v2 was refused by `error`. */
      async function pieceRefusing(error: Record<string, unknown>) {
        const piece = await pieceOffered(sourceWithStream("v2"));
        using _adoptions = refuseAdoptions(error);
        expect(await reconcile(piece)).toBe("rejected");
        return piece;
      }

      /** The drop reason for a piece whose record names `offered`. */
      function refusedDrop(
        piece: Cell<unknown>,
        offered: string,
      ): string {
        return "Event dropped: no handler registered for " +
          `${piece.getAsNormalizedFullLink().id} after starting its piece, ` +
          "which still runs its previous program because its update to " +
          `\`${offered}\` was refused (\`apply-failed\`); the piece's ` +
          "`pieceReconciliation` record has the detail";
      }

      /** Sends `1` to the piece's `ping` stream, as a served event. */
      async function sendServed(piece: Cell<unknown>) {
        const outcomes: unknown[] = [];
        runtime.scheduler.queueEvent(
          piece.key("ping").getAsNormalizedFullLink(),
          1,
          true,
          undefined,
          false,
          { served: { onFailure: (outcome) => outcomes.push(outcome) } },
        );
        await runtime.idle();
        return outcomes;
      }

      it("names the refused update and its reason in a served drop, without its detail", async () => {
        const v1Identity = await identityFor(source("v1"));
        const v2Identity = await identityFor(sourceWithStream("v2"));
        const piece = await pieceRefusing(policyChanged);
        expect(getPatternIdentityRef(piece)?.identity).toBe(v1Identity);
        expect(getPieceReconciliation(piece)?.detail).toContain(
          "writePolicyAnyOf",
        );

        const outcomes = await sendServed(piece);

        expect(outcomes).toEqual([{
          kind: "dropped",
          message: refusedDrop(piece, v2Identity),
        }]);
      });

      it("reads the refused update without loading a document", async () => {
        // The drop reads the record off the document the start walk synced.
        // A read through any other cell for it would start a load of its own.

        const v2Identity = await identityFor(sourceWithStream("v2"));
        const piece = await pieceRefusing(policyChanged);
        using syncs = spy(runtime.storageManager, "syncCell");
        const probed: { refused: unknown; syncs: number }[] = [];
        Object.assign(
          runtime.scheduler.accessForTestingOnly.eventQueueState,
          {
            loadPieceForEvent: async (
              _runtime: Runtime,
              link: NormalizedFullLink,
            ) => {
              const verdict = await ensurePieceRunningVerdict(runtime, link);
              return {
                ...verdict,
                refusedUpdate: () => {
                  const before = syncs.calls.length;
                  const refused = verdict.refusedUpdate?.();
                  probed.push({
                    refused,
                    syncs: syncs.calls.length - before,
                  });
                  return refused;
                },
              };
            },
          },
        );

        await sendServed(piece);

        expect(probed).toEqual([{
          refused: {
            offered: { identity: v2Identity, symbol: SYMBOL },
            reason: "apply-failed",
          },
          syncs: 0,
        }]);
      });

      it("names the refused update in the error a client's own drop reports", async () => {
        const v2Identity = await identityFor(sourceWithStream("v2"));
        const piece = await pieceRefusing(tooLarge);
        const errors: Error[] = [];
        runtime.scheduler.onError((error) => errors.push(error));

        runtime.scheduler.queueEvent(
          piece.key("ping").getAsNormalizedFullLink(),
          1,
        );
        await runtime.idle();

        expect(errors).toHaveLength(1);
        expect(errors[0]).toMatchObject({
          name: "EventDroppedError",
          reason: refusedDrop(piece, v2Identity),
        });
      });

      it("says nothing of a refusal whose offered program is the one the piece runs", async () => {
        const piece = await pieceRefusing(policyChanged);
        const running = getPatternIdentityRef(piece)!;
        const recorded = getPieceReconciliation(piece)!;
        const rewritten = await runtime.editWithRetry((tx) => {
          setPieceReconciliation(piece, tx, { ...recorded, offered: running });
        });
        expect(rewritten.error).toBeUndefined();
        expect(getPieceReconciliation(piece)).toMatchObject({
          outcome: "refused",
          offered: running,
        });

        expect(await sendServed(piece)).toEqual([{
          kind: "dropped",
          message: "Event dropped: no handler registered for " +
            `${piece.getAsNormalizedFullLink().id} after starting its piece`,
        }]);
      });

      it("says nothing of an offer whose adoption did not land, short of a refusal", async () => {
        // The next open proposes the offered program again, so the piece has
        // not refused it.

        const v2Identity = await identityFor(sourceWithStream("v2"));
        const piece = await pieceRefusing(policyChanged);
        const { reason: _reason, ...recorded } = getPieceReconciliation(piece)!;
        const rewritten = await runtime.editWithRetry((tx) => {
          setPieceReconciliation(piece, tx, {
            ...recorded,
            outcome: "unapplied",
          });
        });
        expect(rewritten.error).toBeUndefined();
        expect(getPieceReconciliation(piece)).toMatchObject({
          outcome: "unapplied",
          offered: { identity: v2Identity, symbol: SYMBOL },
        });

        expect(await sendServed(piece)).toEqual([{
          kind: "dropped",
          message: "Event dropped: no handler registered for " +
            `${piece.getAsNormalizedFullLink().id} after starting its piece`,
        }]);
      });
    });
  });

  describe("an external endpoint", () => {
    it("is no origin at all, so the piece keeps what it runs", async () => {
      // A piece follows what this deployment serves and what the fabric
      // holds. An endpoint outside both names no origin, so nothing is
      // fetched on the piece's behalf and it carries the string unresolved.
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      const origin = `https://programs.test${PARENT_PATH}`;
      await stampSource(piece, origin);

      expect(await reconcile(piece)).toBe("unusable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(getPatternSource(piece)).toBe(origin);

      // An unusable origin is read off the recorded string itself, so a
      // record would only restate what the piece already says.
      expect(getPieceReconciliation(piece)).toBeUndefined();
    });
  });

  describe("source inside the fabric", () => {
    it("adopts the pattern another piece currently runs", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const upstream = await compileMarkerPattern("v2");
      const upstreamRef = runtime.patternManager.getArtifactEntryRef(upstream)!;
      const upstreamPiece = runtime.getCell(
        piece.space,
        `reconcile-upstream-${crypto.randomUUID()}`,
      );
      await runtime.setup(undefined, upstream, {}, upstreamPiece);
      await stampSource(
        piece,
        `cf:/${piece.space}/${upstreamPiece.getAsNormalizedFullLink().id}`,
      );

      expect(await reconcile(piece)).toBe("updated");
      expect(getPatternIdentityRef(piece)).toEqual(upstreamRef);
    });

    it("follows a later change made by the piece it is following", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const upstreamPiece = runtime.getCell(
        piece.space,
        `reconcile-upstream-${crypto.randomUUID()}`,
      );
      await runtime.setup(
        undefined,
        await compileMarkerPattern("v1"),
        {},
        upstreamPiece,
      );
      await stampSource(
        piece,
        `cf:/${piece.space}/${upstreamPiece.getAsNormalizedFullLink().id}`,
      );
      expect(await reconcile(piece)).toBe("current");

      // The subscription the reconciliation installed is what carries this.
      const moved = await compileMarkerPattern("v2");
      const movedRef = runtime.patternManager.getArtifactEntryRef(moved)!;
      const reached = defer<void>();
      const cancel = piece.sinkMeta("patternIdentity", (value) => {
        const ref = value as { identity?: string } | undefined;
        if (ref?.identity === movedRef.identity) reached.resolve();
      });
      try {
        await runtime.setup(undefined, moved, {}, upstreamPiece);
        await reached.promise;
      } finally {
        cancel();
      }
      await runtime.sourceReconciler.idle();
      expect(getPatternIdentityRef(piece)).toEqual(movedRef);
    });

    it("follows the new target when the piece's own origin is repointed", async () => {
      // Changing where a piece looks is a change the piece's own watcher
      // carries, so the update lands without anyone opening the piece again.
      const piece = await preparePiece(refuseEveryFetch);
      const first = runtime.getCell(
        piece.space,
        `reconcile-upstream-${crypto.randomUUID()}`,
      );
      await runtime.setup(
        undefined,
        await compileMarkerPattern("v1"),
        {},
        first,
      );
      await stampSource(
        piece,
        `cf:/${piece.space}/${first.getAsNormalizedFullLink().id}`,
      );
      expect(await reconcile(piece)).toBe("current");

      const second = runtime.getCell(
        piece.space,
        `reconcile-upstream-${crypto.randomUUID()}`,
      );
      const moved = await compileMarkerPattern("v2");
      const movedRef = runtime.patternManager.getArtifactEntryRef(moved)!;
      await runtime.setup(undefined, moved, {}, second);

      const reached = defer<void>();
      const cancel = piece.sinkMeta("patternIdentity", (value) => {
        const ref = value as { identity?: string } | undefined;
        if (ref?.identity === movedRef.identity) reached.resolve();
      });
      try {
        await stampSource(
          piece,
          `cf:/${piece.space}/${second.getAsNormalizedFullLink().id}`,
        );
        await reached.promise;
      } finally {
        cancel();
      }
      await runtime.sourceReconciler.idle();
      expect(getPatternIdentityRef(piece)).toEqual(movedRef);
    });

    it("picks up a source that moves while a pass is running", async () => {
      // A pass reads its target once. A move that lands after that read could
      // not have been seen by it, so another pass has to follow the one in
      // flight rather than the move being lost.
      const piece = await preparePiece(refuseEveryFetch);
      const upstream = runtime.getCell(
        piece.space,
        `reconcile-upstream-${crypto.randomUUID()}`,
      );
      await runtime.setup(
        undefined,
        await compileMarkerPattern("v1"),
        {},
        upstream,
      );
      await stampSource(
        piece,
        `cf:/${piece.space}/${upstream.getAsNormalizedFullLink().id}`,
      );
      expect(await reconcile(piece)).toBe("current");

      const entered = defer<void>();
      const held = defer<void>();
      const manager = runtime.patternManager;
      const program = manager.getPatternSourceProgramByIdentity.bind(manager);
      manager.getPatternSourceProgramByIdentity = async (
        ...args: Parameters<typeof program>
      ) => {
        entered.resolve();
        await held.promise;
        return await program(...args);
      };

      const third = await compileMarkerPattern("v3");
      const thirdRef = runtime.patternManager.getArtifactEntryRef(third)!;
      const reached = defer<void>();
      const cancel = piece.sinkMeta("patternIdentity", (value) => {
        const ref = value as { identity?: string } | undefined;
        if (ref?.identity === thirdRef.identity) reached.resolve();
      });
      try {
        // The watcher starts a pass, which blocks in its source lookup.
        await runtime.setup(
          undefined,
          await compileMarkerPattern("v2"),
          {},
          upstream,
        );
        await entered.promise;
        // The source moves again while that pass is held.
        await runtime.setup(undefined, third, {}, upstream);
        held.resolve();
        await reached.promise;
      } finally {
        cancel();
        manager.getPatternSourceProgramByIdentity = program;
      }
      await runtime.sourceReconciler.idle();
      expect(getPatternIdentityRef(piece)).toEqual(thirdRef);
    });

    it("installs no follower when the piece stops while its source is read", async () => {
      // Reading a fabric source is where the follower is installed. A stop
      // landing during that read has to leave the piece following nothing, or
      // it would keep taking updates after it stopped.
      const piece = await preparePiece(refuseEveryFetch);
      const upstream = runtime.getCell(
        piece.space,
        `reconcile-upstream-${crypto.randomUUID()}`,
      );
      await runtime.setup(
        undefined,
        await compileMarkerPattern("v1"),
        {},
        upstream,
      );
      await stampSource(
        piece,
        `cf:/${piece.space}/${upstream.getAsNormalizedFullLink().id}`,
      );
      const originalRef = getPatternIdentityRef(piece);

      const pass = reconcile(piece);
      runtime.sourceReconciler.unwatch(piece);
      expect(await pass).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);

      // Nothing is following, so moving the upstream leaves the piece alone.
      await runtime.setup(
        undefined,
        await compileMarkerPattern("v2"),
        {},
        upstream,
      );
      await runtime.idle();
      await runtime.sourceReconciler.idle();
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("stops following once the piece stops", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const upstreamPiece = runtime.getCell(
        piece.space,
        `reconcile-upstream-${crypto.randomUUID()}`,
      );
      await runtime.setup(
        undefined,
        await compileMarkerPattern("v1"),
        {},
        upstreamPiece,
      );
      await stampSource(
        piece,
        `cf:/${piece.space}/${upstreamPiece.getAsNormalizedFullLink().id}`,
      );
      expect(await reconcile(piece)).toBe("current");
      const followingRef = getPatternIdentityRef(piece);

      runtime.sourceReconciler.unwatch(piece);
      await runtime.setup(
        undefined,
        await compileMarkerPattern("v2"),
        {},
        upstreamPiece,
      );
      await runtime.sourceReconciler.idle();
      await runtime.idle();

      expect(getPatternIdentityRef(piece)).toEqual(followingRef);
    });

    it("adopts exact pinned source once, and never reports a move again", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const target = await compileMarkerPattern("v2");
      const targetRef = runtime.patternManager.getArtifactEntryRef(target)!;
      await stampSource(piece, `cf:pattern:${targetRef.identity}`);

      expect(await reconcile(piece)).toBe("updated");
      expect(getPatternIdentityRef(piece)).toEqual(targetRef);
      // The URL names one content identity, so resolving it again can only
      // find the same one.
      expect(await reconcile(piece)).toBe("current");
    });

    it("refuses a candidate that moves the piece's contract", async () => {
      // Nobody gated the release behind this origin, so an unattended update
      // requires the contract not to move.
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      const changed = await runtime.patternManager.compilePattern(
        parentProgram(sourceWithChangedContract("v2")),
        { space: piece.space },
      );
      const changedRef = runtime.patternManager.getArtifactEntryRef(changed)!;
      await stampSource(piece, `cf:pattern:${changedRef.identity}`);

      expect(await reconcile(piece)).toBe("incompatible");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(getPieceSourceRevisions(piece)).toEqual([]);
    });

    it("refuses a candidate whose result grows past the accepted one", async () => {
      // The argument the piece already stores still fits, so only the reads
      // its result promises have moved — which is a contract change like any
      // other where nobody gated the release.
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      const grown = await runtime.patternManager.compilePattern(
        parentProgram(sourceWithExtraResult("v2")),
        { space: piece.space },
      );
      const grownRef = runtime.patternManager.getArtifactEntryRef(grown)!;
      await stampSource(piece, `cf:pattern:${grownRef.identity}`);

      expect(await reconcile(piece)).toBe("incompatible");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("adopts a contract-moving candidate when the running pattern is gone", async () => {
      // The comparison an ungated origin has to satisfy is made against the
      // pattern the piece runs. A piece whose own pattern can no longer be
      // loaded has nothing left to protect — it cannot run at all — so the
      // origin's source is a rescue and is taken without a comparison there
      // is no way to make.
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece)!;
      const changed = await runtime.patternManager.compilePattern(
        parentProgram(sourceWithChangedContract("v2")),
        { space: piece.space },
      );
      const changedRef = runtime.patternManager.getArtifactEntryRef(changed)!;
      await stampSource(piece, `cf:pattern:${changedRef.identity}`);

      const manager = runtime.patternManager;
      const load = manager.loadPatternByIdentity.bind(manager);
      manager.loadPatternByIdentity = (...args: Parameters<typeof load>) =>
        args[0] === originalRef.identity
          ? Promise.reject(new Error("the running pattern is gone"))
          : load(...args);
      try {
        expect(await reconcile(piece)).toBe("updated");
      } finally {
        manager.loadPatternByIdentity = load;
      }
      expect(getPatternIdentityRef(piece)).toEqual(changedRef);
    });

    it("adopts a contract-moving candidate when the running pattern is absent", async () => {
      // The same waiver as above, for a pattern index that answers rather than
      // fails: no pattern to compare against is no comparison either way.
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece)!;
      const changed = await runtime.patternManager.compilePattern(
        parentProgram(sourceWithChangedContract("v2")),
        { space: piece.space },
      );
      const changedRef = runtime.patternManager.getArtifactEntryRef(changed)!;
      await stampSource(piece, `cf:pattern:${changedRef.identity}`);

      const manager = runtime.patternManager;
      const load = manager.loadPatternByIdentity.bind(manager);
      manager.loadPatternByIdentity = (...args: Parameters<typeof load>) =>
        args[0] === originalRef.identity
          ? Promise.resolve(undefined)
          : load(...args);
      try {
        expect(await reconcile(piece)).toBe("updated");
      } finally {
        manager.loadPatternByIdentity = load;
      }
      expect(getPatternIdentityRef(piece)).toEqual(changedRef);
    });

    it("keeps the running source when the target runs no pattern", async () => {
      // An entity is only a source while it names a pattern. One that holds
      // ordinary data names nothing to adopt, so the piece keeps what it has
      // and the entity is not followed.
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      const plain = runtime.getCell<{ note: string }>(
        piece.space,
        `reconcile-plain-${crypto.randomUUID()}`,
      );
      const { error } = await runtime.editWithRetry((tx) => {
        plain.withTx(tx).set({ note: "not a pattern" });
      });
      expect(error).toBeUndefined();
      await stampSource(
        piece,
        `cf:/${piece.space}/${plain.getAsNormalizedFullLink().id}`,
      );

      expect(await reconcile(piece)).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("keeps the running source when a pinned target is unavailable", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(
        piece,
        "cf:pattern:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
      );

      expect(await reconcile(piece)).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("refuses a reference that names no update authority", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      const originalRef = getPatternIdentityRef(piece);
      const target = await compileMarkerPattern("v2");
      const targetRef = runtime.patternManager.getArtifactEntryRef(target)!;
      const upstreamPiece = runtime.getCell(
        piece.space,
        `reconcile-unauthorized-${crypto.randomUUID()}`,
      );
      await runtime.setup(undefined, target, {}, upstreamPiece);
      const upstreamId = upstreamPiece.getAsNormalizedFullLink().id;
      expect(targetRef).not.toEqual(originalRef);

      for (
        const [origin, outcome] of [
          // A subpath names a file inside a program, not a program.
          [`cf:pattern:${targetRef.identity}/nested.ts`, "unusable"],
          // A name is not a stable identifier.
          [`cf:/friendly-space/${upstreamId}`, "unusable"],
          // A host that does not serve the space it claims to route to.
          [`cf://other.test/${piece.space}/${upstreamId}`, "unavailable"],
        ] as const
      ) {
        await stampSource(piece, origin);
        expect(await reconcile(piece)).toBe(outcome);
        expect(getPatternIdentityRef(piece)).toEqual(originalRef);
        expect(getPatternSource(piece)).toBe(origin);
      }
    });
  });

  describe("a piece the runtime supplies", () => {
    /** A cell for a piece that does not exist yet. */
    function emptyPiece(fetch: RuntimeFetch) {
      createRuntime(fetch);
      return runtime.getCell<{ marker?: string }>(
        signer.did(),
        `supplied-${crypto.randomUUID()}`,
      );
    }

    function open(piece: Cell<unknown>, origin = PARENT_SOURCE) {
      return runtime.sourceReconciler.open(piece, origin);
    }

    it("repairs a stamped closure it supplies, so the creation that records its origin commits", async () => {
      // A wish's sidecar is created in a transaction of the wish's own, so
      // its closure is repaired when the supplied source is compiled into
      // the space, ahead of that transaction.

      const contents = sourceWithConfidentialArgument("v1");
      const identity = await identityFor(contents);
      // Each runtime stays open to the end: disposing one closes the storage
      // the next one shares.
      const opened: Runtime[] = [];
      const strict = () => {
        const next = new Runtime({
          apiUrl: new URL("http://toolshed.test"),
          storageManager,
          fetch: servingFetch(() => identity, () => contents),
          cfcEnforcementMode: "enforce-strict",
          cfcFlowLabels: "persist",
        });
        opened.push(next);
        return next;
      };
      // A space of its own, whose residency covers its owner and not the
      // reader whose label an earlier source update left.
      const reader = (await Identity.fromPassphrase("supplied stamp reader"))
        .did();
      const first = strict();
      const space = await first.createSpace();
      try {
        expect(
          await first.sourceReconciler.open(
            first.getCell(space, `supplied-${crypto.randomUUID()}`),
            PARENT_SOURCE,
          ),
        ).toBeDefined();
        await first.patternManager.flushCompileCacheWrites();
        await first.storageManager.synced();
        const planter = strict();
        const record: IMemorySpaceAddress = {
          space,
          scope: "space",
          id: planter.getCell(space, sourceDocKey(identity))
            .getAsNormalizedFullLink().id,
          path: [],
        };
        await planter.getCell(space, sourceDocKey(identity)).sync();
        const planted = await planter.editWithRetry((tx) => {
          writeSeedEnvelopeDoc(tx, space);
          const stored = storedFields(tx, record) as {
            cfc?: { labelMap: { entries: FabricValue[] } };
          };
          const cfc = stored.cfc ?? {
            version: 1,
            schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
            labelMap: { version: 1, entries: [] },
          };
          seedStoredEnvelope(tx, record, {
            ...stored,
            cfc: {
              ...cfc,
              labelMap: {
                ...cfc.labelMap,
                entries: [
                  ...cfc.labelMap.entries,
                  ...[
                    ["shape", []],
                    ["value", [{
                      type: "https://commonfabric.org/cfc/atom/TransformedBy",
                      identity: { kind: "builtin", builtinId: "compile-cache" },
                    }]],
                  ].map(([observes, integrity]) => ({
                    path: [],
                    origin: "derived",
                    observes,
                    label: {
                      confidentiality: [reader],
                      ...((integrity as unknown[]).length > 0
                        ? { integrity }
                        : {}),
                    },
                  })),
                ],
              },
            },
          } as unknown as FabricValue);
        });
        expect(planted.error).toBeUndefined();
        await planter.storageManager.synced();

        runtime = strict();
        await runtime.getCell(space, sourceDocKey(identity)).sync();
        const stamped = runtime.edit();
        try {
          expect(
            (readStoredCfcMetadata(stamped, record)?.labelMap.entries ?? [])
              .flatMap((entry) => entry.label.confidentiality ?? []),
          ).toEqual([reader, reader]);
        } finally {
          stamped.abort();
        }
        const piece = runtime.getCell(space, `supplied-${crypto.randomUUID()}`);
        const pattern = await runtime.sourceReconciler.open(
          piece,
          PARENT_SOURCE,
        );
        expect(pattern).toBeDefined();
        const tx = runtime.edit();
        runtime.runner.run(tx, pattern!, { seed: "c" }, piece.withTx(tx), {
          sourceOrigin: PARENT_SOURCE,
        });
        runtime.prepareTxForCommit(tx);
        const { error } = await tx.commit().settled;

        expect(error).toBeUndefined();
        expect(getPieceSourceRevisions(piece).map((r) => r.origin)).toEqual([
          PARENT_SOURCE,
        ]);
        const read = runtime.edit();
        try {
          expect(
            (readStoredCfcMetadata(read, record)?.labelMap.entries ?? [])
              .flatMap((entry) => entry.label.confidentiality ?? []),
          ).toEqual([]);
        } finally {
          read.abort();
        }
      } finally {
        for (const other of opened) {
          if (other !== runtime) await other.dispose();
        }
      }
    });

    it("shares supplied source across slots while compiling into each destination", async () => {
      const identity = await identityFor(source("v1"));
      let identityRequests = 0;
      let sourceRequests = 0;
      createRuntime(servingFetch(() => identity, () => source("v1"), (url) => {
        if (url.searchParams.has("identity")) identityRequests++;
        else sourceRequests++;
      }));
      const compile = runtime.patternManager.compilePattern.bind(
        runtime.patternManager,
      );
      const compiledSpaces: string[] = [];
      runtime.patternManager.compilePattern = (...args) => {
        compiledSpaces.push(args[1]!.space!);
        return compile(...args);
      };
      const spaces = [
        signer.did(),
        signer.did(),
        signer.did(),
        (await Identity.fromPassphrase("supplied source destination")).did(),
      ];
      try {
        for (const [index, space] of spaces.entries()) {
          const pattern = await open(
            runtime.getCell(space, `source-slot-${index}`),
          );
          expect(pattern).toBeDefined();
          expect(runtime.patternManager.getArtifactEntryRef(pattern!)?.identity)
            .toBe(identity);
          await runtime.patternManager.flushCompileCacheWrites();
          const retained = await runtime.patternManager
            .getPatternSourceProgramByIdentity(identity, space);
          expect(retained).toBeDefined();
          expect(retained!.files.some((file) => file.contents === source("v1")))
            .toBe(true);
        }
        expect(identityRequests).toBe(4);
        // The later slots in the first space reuse the pattern its first slot
        // verified there.
        expect(compiledSpaces).toEqual([spaces[0], spaces[3]]);
        // The supplied closure has two files; each destination resolves it once.
        expect(sourceRequests).toBe(4);
      } finally {
        runtime.patternManager.compilePattern = compile;
      }
    });

    it("shares an in-flight supplied closure between concurrent slots", async () => {
      const identity = await identityFor(source("v1"));
      const bothIdentities = defer<void>();
      const sourceEntered = defer<void>();
      const releaseSource = defer<void>();
      let identities = 0;
      let resolutions = 0;
      const fetch = servingFetch(() => identity, () => source("v1"), (url) => {
        if (url.searchParams.has("identity") && ++identities === 2) {
          bothIdentities.resolve();
        }
      });
      createRuntime(async (input, init) => {
        const url = new URL(
          input instanceof Request ? input.url : String(input),
        );
        if (url.pathname === PARENT_PATH && !url.searchParams.has("identity")) {
          resolutions++;
          sourceEntered.resolve();
          await releaseSource.promise;
        }
        return await fetch(input, init);
      });
      const first = open(runtime.getCell(signer.did(), "concurrent-first"));
      await sourceEntered.promise;
      const second = open(runtime.getCell(signer.did(), "concurrent-second"));
      try {
        await bothIdentities.promise;
        releaseSource.resolve();
        const patterns = await Promise.all([first, second]);
        expect(patterns.every((pattern) => pattern !== undefined)).toBe(true);
        expect(identities).toBe(2);
        expect(resolutions).toBe(1);
      } finally {
        releaseSource.resolve();
        await Promise.all([first, second]);
      }
    });

    it("compiles and evaluates repeated opens once per destination", async () => {
      const identity = await identityFor(source("v1"));
      createRuntime(servingFetch(() => identity, () => source("v1")));
      const harness = runtime.harness;
      const compileToRecordGraph = harness.compileToRecordGraph.bind(harness);
      const evaluateRecordGraph = harness.evaluateRecordGraph.bind(harness);
      let compiles = 0;
      let evaluations = 0;
      harness.compileToRecordGraph = (...args) => {
        compiles++;
        return compileToRecordGraph(...args);
      };
      harness.evaluateRecordGraph = (...args) => {
        evaluations++;
        return evaluateRecordGraph(...args);
      };
      const spaces = [
        signer.did(),
        (await Identity.fromPassphrase("repeated open destination")).did(),
      ];
      try {
        for (const space of spaces) {
          const answers = new Set<unknown>();
          for (let slot = 0; slot < 5; slot++) {
            const pattern = await open(
              runtime.getCell(space, `repeated-slot-${slot}`),
            );
            expect(pattern).toBeDefined();
            expect(
              runtime.patternManager.getArtifactEntryRef(pattern!)?.identity,
            ).toBe(identity);
            answers.add(pattern);
          }
          expect(answers.size).toBe(1);
        }
        expect(compiles).toBe(2);
        expect(evaluations).toBe(2);
        await runtime.patternManager.flushCompileCacheWrites();
        for (const space of spaces) {
          expect(
            await runtime.patternManager.getPatternSourceProgramByIdentity(
              identity,
              space,
            ),
            `${space} was served the surface without holding its source`,
          ).toBeDefined();
        }
      } finally {
        harness.compileToRecordGraph = compileToRecordGraph;
        harness.evaluateRecordGraph = evaluateRecordGraph;
      }
    });

    it("compiles concurrent opens into one destination once", async () => {
      // Every open is held at the source download until all of them have
      // asked for the advertised identity, so they reach the compile
      // together.
      const identity = await identityFor(source("v1"));
      const opens = 3;
      const allIdentities = defer<void>();
      let identities = 0;
      const fetch = servingFetch(() => identity, () => source("v1"), (url) => {
        if (url.searchParams.has("identity") && ++identities === opens) {
          allIdentities.resolve();
        }
      });
      createRuntime(async (input, init) => {
        const url = new URL(
          input instanceof Request ? input.url : String(input),
        );
        if (url.pathname === PARENT_PATH && !url.searchParams.has("identity")) {
          await allIdentities.promise;
        }
        return await fetch(input, init);
      });
      const harness = runtime.harness;
      const compileToRecordGraph = harness.compileToRecordGraph.bind(harness);
      let compiles = 0;
      harness.compileToRecordGraph = (...args) => {
        compiles++;
        return compileToRecordGraph(...args);
      };
      try {
        const patterns = await Promise.all(
          Array.from(
            { length: opens },
            (_, slot) =>
              open(runtime.getCell(signer.did(), `concurrent-slot-${slot}`)),
          ),
        );
        expect(new Set(patterns).size).toBe(1);
        expect(
          runtime.patternManager.getArtifactEntryRef(patterns[0]!)?.identity,
        ).toBe(identity);
        expect(compiles).toBe(1);
      } finally {
        allIdentities.resolve();
        harness.compileToRecordGraph = compileToRecordGraph;
      }
    });

    it("refuses mismatched source in a destination that keeps a verified pattern", async () => {
      const v1 = await identityFor(source("v1"));
      const v2 = await identityFor(source("v2"));
      let advertised = v1;
      createRuntime(servingFetch(() => advertised, () => source("v1")));
      const verified = await open(runtime.getCell(signer.did(), "kept-first"));
      expect(verified).toBeDefined();
      advertised = v2;
      expect(await open(runtime.getCell(signer.did(), "kept-mismatch")))
        .toBeUndefined();
      advertised = v1;
      expect(await open(runtime.getCell(signer.did(), "kept-again")))
        .toBe(verified);
    });

    it("compiles again once the registry epoch that verified a pattern ends", async () => {
      await storageManager.close();
      const server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
      storageManager = EmulatedStorageManager.connectTo(server, { as: signer });
      const identity = await identityFor(source("v1"));
      createRuntime(servingFetch(() => identity, () => source("v1")));
      const compile = runtime.patternManager.compilePattern.bind(
        runtime.patternManager,
      );
      let calls = 0;
      runtime.patternManager.compilePattern = (...args) => {
        calls++;
        return compile(...args);
      };
      try {
        const verified = await open(
          runtime.getCell(signer.did(), "epoch-verified"),
        );
        expect(verified).toBeDefined();
        expect(await open(runtime.getCell(signer.did(), "epoch-reused")))
          .toBe(verified);
        await runtime.patternManager.flushCompileCacheWrites();
        await storageManager.synced();
        await storageManager.close();
        const recompiled = await open(
          runtime.getCell(signer.did(), "epoch-recompiled"),
        );
        expect(recompiled).toBeDefined();
        expect(recompiled).not.toBe(verified);
        expect(
          runtime.patternManager.getArtifactEntryRef(recompiled!)?.identity,
        ).toBe(identity);
        expect(calls).toBe(2);
      } finally {
        runtime.patternManager.compilePattern = compile;
        await runtime.dispose();
        await server.close();
      }
    });

    it("revalidates deployment identity before reusing supplied source", async () => {
      const v1 = await identityFor(source("v1"));
      const v2 = await identityFor(source("v2"));
      let advertised = v1;
      let contents = source("v1");
      let identities = 0;
      let downloads = 0;
      createRuntime(servingFetch(() => advertised, () => contents, (url) => {
        if (url.searchParams.has("identity")) identities++;
        else downloads++;
      }));
      const first = await open(
        runtime.getCell(signer.did(), "deployment-first"),
      );
      expect(first).toBeDefined();
      expect(runtime.patternManager.getArtifactEntryRef(first!)?.identity).toBe(
        v1,
      );
      advertised = v2;
      contents = source("v2");
      for (const slot of ["deployment-next", "deployment-warm"]) {
        const pattern = await open(runtime.getCell(signer.did(), slot));
        expect(pattern).toBeDefined();
        expect(runtime.patternManager.getArtifactEntryRef(pattern!)?.identity)
          .toBe(v2);
      }
      expect(identities).toBe(3);
      expect(downloads).toBe(4);
    });

    it("retries a failed source download without retaining its rejection", async () => {
      const identity = await identityFor(source("v1"));
      let unavailable = true;
      let downloads = 0;
      const fetch = servingFetch(() => identity, () => source("v1"));
      createRuntime((input, init) => {
        const url = new URL(
          input instanceof Request ? input.url : String(input),
        );
        if (url.pathname === PARENT_PATH && !url.searchParams.has("identity")) {
          downloads++;
          if (unavailable) {
            return Promise.reject(new Error("source unavailable"));
          }
        }
        return fetch(input, init);
      });
      expect(await open(runtime.getCell(signer.did(), "failed-download")))
        .toBeUndefined();
      unavailable = false;
      expect(await open(runtime.getCell(signer.did(), "retry-download")))
        .toBeDefined();
      expect(await open(runtime.getCell(signer.did(), "warm-download")))
        .toBeDefined();
      expect(downloads).toBe(2);
    });

    it("retries corrected source after an advertised-identity mismatch", async () => {
      const identity = await identityFor(source("v2"));
      let contents = source("v1");
      let downloads = 0;
      createRuntime(servingFetch(() => identity, () => contents, (url) => {
        if (!url.searchParams.has("identity")) downloads++;
      }));
      expect(await open(runtime.getCell(signer.did(), "mismatched-source")))
        .toBeUndefined();
      contents = source("v2");
      for (const slot of ["corrected-source", "warm-corrected-source"]) {
        const pattern = await open(runtime.getCell(signer.did(), slot));
        expect(pattern).toBeDefined();
        expect(runtime.patternManager.getArtifactEntryRef(pattern!)?.identity)
          .toBe(identity);
      }
      expect(downloads).toBe(4);
    });

    it("compiles once for an open that arrives during the compile after its source was retired", async () => {
      // The retained source is retired while the first open compiles, as
      // eviction or the retention limit retires it, so the second open finds
      // no retained entry to answer from, and joins the compile in flight
      // without resolving the source again. The first compile is released as
      // the second open asks for the advertised identity, and runs on well
      // past the second's arrival.
      const identity = await identityFor(source("v1"));
      const release = defer<void>();
      let identities = 0;
      createRuntime(servingFetch(() => identity, () => source("v1"), (url) => {
        if (url.searchParams.has("identity") && ++identities === 2) {
          release.resolve();
        }
      }));
      const compile = runtime.patternManager.compilePattern.bind(
        runtime.patternManager,
      );
      const resolve = runtime.harness.resolve.bind(runtime.harness);
      const entered = defer<void>();
      let calls = 0;
      runtime.patternManager.compilePattern = async (...args) => {
        if (calls++ === 0) {
          entered.resolve();
          await release.promise;
        }
        return await compile(...args);
      };
      let resolutions = 0;
      runtime.harness.resolve = async (...args) => {
        resolutions++;
        return await resolve(...args);
      };
      const first = open(runtime.getCell(signer.did(), "retired-first"));
      let second: Promise<unknown> | undefined;
      try {
        await entered.promise;
        runtime.sourceReconciler.accessForTestingOnly.suppliedSources.clear();
        second = open(runtime.getCell(signer.did(), "retired-second"));
        const [firstPattern, secondPattern] = await Promise.all([
          first,
          second,
        ]);
        expect(firstPattern).toBeDefined();
        expect(secondPattern).toBe(firstPattern);
        expect(resolutions).toBe(1);
        expect(calls).toBe(1);
      } finally {
        release.resolve();
        await Promise.all([first, second]);
        runtime.harness.resolve = resolve;
        runtime.patternManager.compilePattern = compile;
      }
    });

    it("shares a concurrent open's failed compile, and compiles again for the next open", async () => {
      // Both opens are held at the source download until both have asked for
      // the advertised identity, so they reach the compile together.
      const identity = await identityFor(source("v1"));
      const bothIdentities = defer<void>();
      let identities = 0;
      let downloads = 0;
      const fetch = servingFetch(() => identity, () => source("v1"), (url) => {
        if (!url.searchParams.has("identity")) downloads++;
        else if (++identities === 2) bothIdentities.resolve();
      });
      createRuntime(async (input, init) => {
        const url = new URL(
          input instanceof Request ? input.url : String(input),
        );
        if (url.pathname === PARENT_PATH && !url.searchParams.has("identity")) {
          await bothIdentities.promise;
        }
        return await fetch(input, init);
      });
      const compile = runtime.patternManager.compilePattern.bind(
        runtime.patternManager,
      );
      let calls = 0;
      runtime.patternManager.compilePattern = async (...args) => {
        if (calls++ === 0) throw new Error("controlled compile failure");
        return await compile(...args);
      };
      try {
        expect(
          await Promise.all([
            open(runtime.getCell(signer.did(), "failure-first")),
            open(runtime.getCell(signer.did(), "failure-second")),
          ]),
        ).toEqual([undefined, undefined]);
        expect(calls).toBe(1);
        expect(await open(runtime.getCell(signer.did(), "failure-retry")))
          .toBeDefined();
        // The supplied closure has two files, downloaded once for the shared
        // attempt and once again for the retry.
        expect(downloads).toBe(4);
        expect(await open(runtime.getCell(signer.did(), "after-retry")))
          .toBeDefined();
        expect(downloads).toBe(4);
        // The last open reuses the pattern the retry verified.
        expect(calls).toBe(2);
      } finally {
        bothIdentities.resolve();
        runtime.patternManager.compilePattern = compile;
      }
    });

    it("isolates retained source containers from compiler-owned inputs", async () => {
      // The second compile is reached through the end of the registry epoch
      // that verified the first, which leaves the retained source in place.
      await storageManager.close();
      const server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
      storageManager = EmulatedStorageManager.connectTo(server, { as: signer });
      const dataFiles = ["/attached.txt"];
      const sourceRoots = ["/retained.ts"];
      const attached = [
        { name: dataFiles[0], contents: "attached source data" },
        { name: sourceRoots[0], contents: "export const retained = true;" },
      ];
      const files = new Map(
        [...parentProgram(source("v1")).files, ...attached].map((
          file,
        ) => [file.name, file.contents]),
      );
      const identity = await resolveEntryIdentity(
        PARENT_PATH,
        (name) => Promise.resolve(files.get(name)!),
        { dataFiles, sourceRoots },
      );
      let downloads = 0;
      createRuntime(servingFetch(() => identity, () => source("v1"), (url) => {
        if (!url.searchParams.has("identity")) downloads++;
      }));
      const resolve = runtime.harness.resolve.bind(runtime.harness);
      runtime.harness.resolve = async (...args) => {
        const program = await resolve(...args);
        return {
          ...program,
          files: [...program.files, ...attached],
          dataFiles: [...dataFiles],
          sourceRoots: [...sourceRoots],
        };
      };
      const compile = runtime.patternManager.compilePattern.bind(
        runtime.patternManager,
      );
      let calls = 0;
      runtime.patternManager.compilePattern = async (...args) => {
        calls++;
        if (typeof args[0] === "string") {
          throw new Error("supplied source must carry its resolved program");
        }
        expect(args[0].files.map((file) => file.contents)).toContain(
          source("v1"),
        );
        expect(args[0].dataFiles).toEqual(dataFiles);
        expect(args[0].sourceRoots).toEqual(sourceRoots);
        const pattern = await compile(...args);
        args[0].files[0].contents = "changed by compiler owner";
        args[0].files.pop();
        args[0].dataFiles!.push("owner-data.txt");
        args[0].sourceRoots!.push("owner-root.tsx");
        return pattern;
      };
      try {
        expect(await open(runtime.getCell(signer.did(), "containers-first")))
          .toBeDefined();
        await runtime.patternManager.flushCompileCacheWrites();
        await storageManager.synced();
        await storageManager.close();
        expect(await open(runtime.getCell(signer.did(), "containers-next")))
          .toBeDefined();
        expect(calls).toBe(2);
        expect(downloads).toBe(2);
        const stored = await runtime.patternManager
          .getPatternSourceProgramByIdentity(identity, signer.did());
        expect(stored?.dataFiles).toEqual(dataFiles);
        expect(stored?.sourceRoots).toEqual(sourceRoots);
        expect(stored?.files).toEqual(expect.arrayContaining(attached));
      } finally {
        runtime.harness.resolve = resolve;
        runtime.patternManager.compilePattern = compile;
        await runtime.dispose();
        await server.close();
      }
    });

    it("separates full source targets and retires the least recently used entry", async () => {
      const identity = await identityFor(source("v1"));
      const downloads: string[] = [];
      createRuntime(servingFetch(() => identity, () => source("v1"), (url) => {
        if (url.pathname === PARENT_PATH && !url.searchParams.has("identity")) {
          downloads.push(url.host);
        }
      }));
      const hostForSpace = runtime.hostForSpace.bind(runtime);
      let host = "source-0.test";
      runtime.hostForSpace = () => new URL(`http://${host}`);
      const atHost = async (index: number) => {
        host = `source-${index}.test`;
        expect(
          await open(
            runtime.getCell(signer.did(), `target-${crypto.randomUUID()}`),
          ),
        )
          .toBeDefined();
      };
      try {
        for (let index = 0; index < 32; index++) await atHost(index);
        expect(downloads.length).toBe(32);
        await atHost(0);
        expect(downloads.length).toBe(32);
        await atHost(32);
        await atHost(0);
        expect(downloads.length).toBe(33);
        await atHost(1);
        expect(downloads.at(-1)).toBe("source-1.test");
        expect(downloads.length).toBe(34);
      } finally {
        runtime.hostForSpace = hostForSpace;
      }
    });

    for (const sourceLength of [2_200_000, 4_200_000]) {
      it(`bounds retention of ${sourceLength} source code units`, async () => {
        const contents = source("v1") + "\n/*" + " ".repeat(sourceLength) +
          "*/";
        const identity = await identityFor(contents);
        let downloads = 0;
        createRuntime(servingFetch(() => identity, () => contents, (url) => {
          if (
            url.pathname === PARENT_PATH && !url.searchParams.has("identity")
          ) downloads++;
        }));
        const hostForSpace = runtime.hostForSpace.bind(runtime);
        let host = "weighted-first.test";
        runtime.hostForSpace = () => new URL(`http://${host}`);
        try {
          for (
            const target of [
              "weighted-first.test",
              "weighted-second.test",
              "weighted-first.test",
            ]
          ) {
            host = target;
            expect(
              await open(
                runtime.getCell(
                  signer.did(),
                  `weighted-${crypto.randomUUID()}`,
                ),
              ),
            )
              .toBeDefined();
          }
          expect(downloads).toBe(3);
          expect(
            await open(runtime.getCell(signer.did(), "weighted-same-target")),
          ).toBeDefined();
          // A source larger than the budget is never retained, even alone.
          expect(downloads).toBe(sourceLength > 4 * 1024 * 1024 ? 4 : 3);
        } finally {
          runtime.hostForSpace = hostForSpace;
        }
      });
    }

    it("retries failed destination persistence before reusing supplied source", async () => {
      const identity = await identityFor(source("v1"));
      let downloads = 0;
      createRuntime(servingFetch(() => identity, () => source("v1"), (url) => {
        if (!url.searchParams.has("identity")) downloads++;
      }));
      const manager = runtime.patternManager.accessForTestingOnly;
      let failedWrites = 0;
      manager.compileCacheWriter = () => {
        failedWrites++;
        return Promise.reject(new Error("controlled closure write failure"));
      };
      try {
        expect(await open(runtime.getCell(signer.did(), "closure-failure")))
          .toBeUndefined();
        await runtime.patternManager.flushCompileCacheWrites();
        expect(failedWrites).toBeGreaterThan(0);
        expect(
          await runtime.patternManager.getPatternSourceProgramByIdentity(
            identity,
            signer.did(),
          ),
        )
          .toBeUndefined();
        manager.compileCacheWriter = undefined;
        expect(await open(runtime.getCell(signer.did(), "closure-repair")))
          .toBeDefined();
        await runtime.patternManager.flushCompileCacheWrites();
        const retained = await runtime.patternManager
          .getPatternSourceProgramByIdentity(identity, signer.did());
        expect(retained).toBeDefined();
        expect(retained!.files.some((file) => file.contents === source("v1")))
          .toBe(true);
        expect(downloads).toBe(4);
        expect(await open(runtime.getCell(signer.did(), "closure-warm")))
          .toBeDefined();
        expect(downloads).toBe(4);
      } finally {
        manager.compileCacheWriter = undefined;
      }
    });

    it("recompiles shared source when the registry epoch ends during a sidecar open", async () => {
      await storageManager.close();
      const server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
      storageManager = EmulatedStorageManager.connectTo(server, { as: signer });
      const identity = await identityFor(source("v1"));
      let identities = 0;
      let downloads = 0;
      createRuntime(servingFetch(() => identity, () => source("v1"), (url) => {
        if (url.searchParams.has("identity")) identities++;
        else downloads++;
      }));
      const entered = defer<void>();
      const release = defer<void>();
      const compile = runtime.patternManager.compilePattern.bind(
        runtime.patternManager,
      );
      let calls = 0;
      runtime.patternManager.compilePattern = async (...args) => {
        const first = ++calls === 1;
        const pattern = await compile(...args);
        if (first) {
          entered.resolve();
          await release.promise;
        }
        return pattern;
      };
      const slot: SidecarSurfaceState = {};
      const piece = runtime.getCell(signer.did(), "epoch-sidecar");
      const opening = openSidecarSurface(runtime, slot, piece, {
        name: "reconcile-parent.tsx",
        origin: PARENT_SOURCE,
      });
      try {
        await entered.promise;
        await runtime.patternManager.flushCompileCacheWrites();
        await storageManager.synced();
        await storageManager.close();
        release.resolve();
        const pattern = await opening;
        expect(pattern).toBeDefined();
        expect(runtime.patternManager.getArtifactEntryRef(pattern!)?.identity)
          .toBe(identity);
        expect(calls).toBe(2);
        expect(identities).toBe(2);
        expect(downloads).toBe(2);
        const result = runtime.getCell<{ marker: string }>(
          signer.did(),
          "epoch-sidecar-result",
        );
        await runtime.setup(undefined, pattern!, {}, result);
        expect(await runtime.start(result)).toBe(true);
        const cancel = result.sink(() => {});
        try {
          await runtime.idle();
          expect(result.get().marker).toBe("v1");
        } finally {
          cancel();
        }
        await runtime.patternManager.flushCompileCacheWrites();
        expect(
          await runtime.patternManager.getPatternSourceProgramByIdentity(
            identity,
            signer.did(),
          ),
        )
          .toBeDefined();
      } finally {
        release.resolve();
        await opening;
        runtime.patternManager.compilePattern = compile;
        await runtime.dispose();
        await server.close();
      }
    });

    it("abandons a shared download on disposal before any caller compiles", async () => {
      const identity = await identityFor(source("v1"));
      const entered = defer<void>();
      const bothIdentities = defer<void>();
      const release = defer<void>();
      let identities = 0;
      let compilations = 0;
      const fetch = servingFetch(() => identity, () => source("v1"), (url) => {
        if (url.searchParams.has("identity") && ++identities === 2) {
          bothIdentities.resolve();
        }
      });
      createRuntime(async (input, init) => {
        const url = new URL(
          input instanceof Request ? input.url : String(input),
        );
        if (url.pathname === PARENT_PATH && !url.searchParams.has("identity")) {
          entered.resolve();
          await release.promise;
        }
        return await fetch(input, init);
      });
      const compile = runtime.patternManager.compilePattern.bind(
        runtime.patternManager,
      );
      runtime.patternManager.compilePattern = (...args) => {
        compilations++;
        return compile(...args);
      };
      const first = open(
        runtime.getCell(signer.did(), "disposed-download-first"),
      );
      await entered.promise;
      const second = open(
        runtime.getCell(signer.did(), "disposed-download-second"),
      );
      try {
        await bothIdentities.promise;
        await runtime.sourceReconciler.dispose();
        expect(await Promise.all([first, second])).toEqual([
          undefined,
          undefined,
        ]);
        release.resolve();
        expect(
          await open(runtime.getCell(signer.did(), "disposed-download-later")),
        )
          .toBeUndefined();
        expect(identities).toBe(2);
        expect(compilations).toBe(0);
      } finally {
        release.resolve();
        await Promise.all([first, second]);
        runtime.patternManager.compilePattern = compile;
      }
    });

    it("starts no rescue after disposal during source-closure loading", async () => {
      const identity = await identityFor(source("v1"));
      let requests = 0;
      createRuntime(servingFetch(() => identity, () => source("v1"), () => {
        requests++;
      }));
      const elsewhere = (await Identity.fromPassphrase("rescue source space"))
        .did();
      const pattern = await runtime.patternManager.compilePattern(
        parentProgram(source("v1")),
        { space: elsewhere },
      );
      const piece = runtime.getCell(signer.did(), "disposed-rescue");
      await runtime.setup(undefined, pattern, {}, piece);
      await runtime.patternManager.flushCompileCacheWrites();
      const originalRef = getPatternIdentityRef(piece);
      const load = runtime.patternManager.getPatternSourceProgramByIdentity
        .bind(
          runtime.patternManager,
        );
      expect(await load(identity, piece.space)).toBeUndefined();
      const entered = defer<void>();
      const release = defer<void>();
      let hold = true;
      runtime.patternManager.getPatternSourceProgramByIdentity = async (
        ...args
      ) => {
        const program = await load(...args);
        if (hold) {
          hold = false;
          expect(program).toBeUndefined();
          entered.resolve();
          await release.promise;
        }
        return program;
      };
      const opening = open(piece);
      try {
        await Promise.race([
          entered.promise,
          opening.then(() => {
            throw new Error("open did not reach source-closure loading");
          }),
        ]);
        await runtime.sourceReconciler.dispose();
        release.resolve();
        await opening;
        expect(requests).toBe(0);
        expect(getPatternIdentityRef(piece)).toEqual(originalRef);
        expect(getPatternSource(piece)).toBeUndefined();
        expect(getPieceSourceRevisions(piece)).toEqual([]);
        expect(await load(identity, piece.space)).toBeUndefined();
      } finally {
        release.resolve();
        await opening;
        runtime.patternManager.getPatternSourceProgramByIdentity = load;
      }
    });

    it("tracks a pass before its fetch can initiate disposal", async () => {
      const identity = await identityFor(source("v1"));
      let disposing: Promise<void> | undefined;
      let requests = 0;
      const fetch = servingFetch(() => identity, () => source("v1"));
      createRuntime((input, init) => {
        requests++;
        disposing ??= runtime.sourceReconciler.dispose();
        return fetch(input, init);
      });
      const result = await open(
        runtime.getCell(signer.did(), "fetch-disposal"),
      );
      expect(disposing).toBeDefined();
      await disposing;
      expect(result).toBeUndefined();
      expect(requests).toBe(1);
    });

    it("answers undefined when disposal lands as a kept pattern is found", async () => {
      const identity = await identityFor(source("v1"));
      createRuntime(servingFetch(() => identity, () => source("v1")));
      expect(await open(runtime.getCell(signer.did(), "kept-before-disposal")))
        .toBeDefined();
      const { suppliedSources } = runtime.sourceReconciler.accessForTestingOnly;
      const get = suppliedSources.get.bind(suppliedSources);
      let disposing: Promise<void> | undefined;
      suppliedSources.get = (key) => {
        const kept = get(key);
        disposing ??= runtime.sourceReconciler.dispose();
        return kept;
      };
      try {
        expect(
          await open(runtime.getCell(signer.did(), "kept-during-disposal")),
        ).toBeUndefined();
        expect(disposing).toBeDefined();
        await disposing;
      } finally {
        suppliedSources.get = get;
      }
    });

    for (const phase of ["initial sync", "compilation"] as const) {
      it(`supplies nothing after disposal during ${phase}`, async () => {
        const identity = await identityFor(source("v1"));
        let identityRequests = 0;
        const piece = emptyPiece(
          servingFetch(() => identity, () => source("v1"), (url) => {
            if (url.searchParams.has("identity")) identityRequests++;
          }),
        );
        const entered = defer<void>();
        const release = defer<void>();
        const storageManager = runtime.storageManager;
        const syncCell = storageManager.syncCell;
        const compile = runtime.patternManager.compilePattern.bind(
          runtime.patternManager,
        );
        if (phase === "initial sync") {
          // A cell syncs through the storage manager, which holds the piece's.
          const pieceId = piece.getAsNormalizedFullLink().id;
          storageManager.syncCell = async function <T>(
            cell: Cell<T>,
            ...rest: unknown[]
          ): Promise<Cell<T>> {
            if (cell.getAsNormalizedFullLink().id === pieceId) {
              entered.resolve();
              await release.promise;
            }
            return await Reflect.apply(syncCell, storageManager, [
              cell,
              ...rest,
            ]);
          };
        } else {
          runtime.patternManager.compilePattern = async (...args) => {
            const pattern = await compile(...args);
            entered.resolve();
            await release.promise;
            return pattern;
          };
        }
        const opening = open(piece);
        try {
          await Promise.race([
            entered.promise,
            opening.then(() => {
              throw new Error("open did not enter the controlled phase");
            }),
          ]);
          const disposing = runtime.sourceReconciler.dispose();
          if (phase === "initial sync") await disposing;
          release.resolve();
          await disposing;
          expect(await opening).toBeUndefined();
          expect(identityRequests).toBe(phase === "initial sync" ? 0 : 1);
          expect(
            runtime.sourceReconciler.accessForTestingOnly.suppliedSources.size,
          ).toBe(0);
        } finally {
          release.resolve();
          await opening;
          storageManager.syncCell = syncCell;
          runtime.patternManager.compilePattern = compile;
        }
      });
    }

    it("answers with the source its origin names, for a piece not yet there", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = emptyPiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );

      const pattern = await open(piece);
      expect(pattern).toBeDefined();
      // The identity is what the origin advertises. The export is whichever
      // one compiling the file selects, which this fixture reaches under two
      // names for one pattern object.
      expect(runtime.patternManager.getArtifactEntryRef(pattern!)?.identity)
        .toBe(v1Identity);
    });

    it("records the supplied origin with the piece's creation revision", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = emptyPiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      const pattern = await open(piece);

      const result = await runtime.editWithRetry((tx) => {
        runtime.runner.run(tx, pattern!, {}, piece.withTx(tx), {
          sourceOrigin: PARENT_SOURCE,
        });
      });
      expect(result.error).toBeUndefined();

      expect(getPatternSource(piece)).toBe(PARENT_SOURCE);
      expect(getPieceSourceRevisions(piece).map((entry) => entry.operation))
        .toEqual(["create"]);
      expect(getPieceSourceRevisions(piece).at(-1)?.origin).toBe(PARENT_SOURCE);
    });

    it("gives an origin to a piece the runtime made before it claimed one", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = await preparePiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      const originalRef = getPatternIdentityRef(piece);

      const pattern = await open(piece);

      expect(getPatternSource(piece)).toBe(PARENT_SOURCE);
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(getPieceSourceRevisions(piece).map((entry) => entry.operation))
        .toEqual(["baseline", "follow"]);
      expect(runtime.patternManager.getArtifactEntryRef(pattern!))
        .toEqual(originalRef);
    });

    it("answers with what a piece runs when recording the supplied origin fails, and logs the failure", async () => {
      const v1Identity = await identityFor(source("v1"));
      const piece = await preparePiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      const originalRef = getPatternIdentityRef(piece);
      const failure = new Error("the store went away");
      using _write = stub(
        runtime,
        "editWithRetry",
        () => Promise.reject(failure),
      );
      using warnings = spy(console, "warn");

      const pattern = await open(piece);

      expect(pattern && runtime.patternManager.getArtifactEntryRef(pattern))
        .toEqual(originalRef);
      expect(getPatternSource(piece)).toBeUndefined();
      const claims = warnings.calls.filter((call) =>
        call.args.includes("claim-origin-failed")
      );
      expect(claims).toHaveLength(1);
      expect(claims[0].args).toEqual(expect.arrayContaining([
        "a piece the runtime supplies could not record its origin",
        piece.space,
        PARENT_SOURCE,
        failure,
      ]));
    });

    it("gives the origin and its source to a piece whose space holds no source for what it runs", async () => {
      // A piece the runtime made before it claimed an origin, running a
      // pattern its own space retains no source for: what the origin names
      // now is the only code that space can give it, so it takes that in the
      // same revision that records the origin, and keeps the identity it
      // displaced. The pattern stays live in this runtime's index, because
      // the index answers by identity alone and an answer from there is not
      // this space holding the source. It is compiled into no space at all:
      // a closure this runtime had written into another space it would copy
      // into the piece's space on that load, and the space would then hold
      // the source.
      const v1Identity = await identityFor(source("v1"));
      const v2Identity = await identityFor(source("v2"));
      createRuntime(servingFetch(() => v2Identity, () => source("v2")));
      const v1 = await runtime.patternManager.compilePattern(
        parentProgram(source("v1")),
      );
      const piece = runtime.getCell<{ marker?: string }>(
        signer.did(),
        `supplied-${crypto.randomUUID()}`,
      );
      await runtime.setup(undefined, v1, {}, piece);
      await runtime.patternManager.flushCompileCacheWrites();
      const originalRef = getPatternIdentityRef(piece)!;
      expect(originalRef.identity).toBe(v1Identity);
      expect(
        await runtime.patternManager.getPatternSourceProgramByIdentity(
          v1Identity,
          piece.space,
        ),
        "the piece's space must hold no source for what it runs",
      ).toBeUndefined();
      expect(
        await runtime.patternManager.loadPatternByIdentity(
          v1Identity,
          SYMBOL,
          piece.space,
        ),
        "the pattern must stay live in the runtime's index",
      ).toBeDefined();

      const pattern = await open(piece);

      expect(runtime.patternManager.getArtifactEntryRef(pattern!)).toEqual({
        identity: v2Identity,
        symbol: SYMBOL,
      });
      expect(getPatternSource(piece)).toBe(PARENT_SOURCE);
      expect(getPatternIdentityRef(piece)).toEqual({
        identity: v2Identity,
        symbol: SYMBOL,
      });
      expect(piece.getMetaRaw("displacedPattern")).toMatchObject(originalRef);
      expect(getPieceSourceRevisions(piece).map((entry) => entry.operation))
        .toEqual(["follow"]);
      expect(getPieceSourceRevisions(piece).at(-1)?.origin).toBe(PARENT_SOURCE);
    });

    it("adopts what the origin now names, and answers with that", async () => {
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      await stampSource(piece, PARENT_SOURCE);

      const pattern = await open(piece);

      expect(getPatternIdentityRef(piece)).toEqual({
        identity: v2Identity,
        symbol: SYMBOL,
      });
      expect(runtime.patternManager.getArtifactEntryRef(pattern!)).toEqual({
        identity: v2Identity,
        symbol: SYMBOL,
      });
      expect(getPieceSourceRevisions(piece).at(-1)?.operation).toBe(
        "origin-update",
      );
    });

    it("follows an owner-selected origin while supplied source is cached", async () => {
      const suppliedIdentity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => suppliedIdentity, () => source("v2")),
      );
      expect(await open(runtime.getCell(signer.did(), "cached-supplied-slot")))
        .toBeDefined();
      const selected = await compileMarkerPattern("v3");
      const selectedRef = runtime.patternManager.getArtifactEntryRef(selected)!;
      expect(selectedRef.identity).not.toBe(suppliedIdentity);
      const chosen = `cf:pattern:${selectedRef.identity}`;
      await stampSource(piece, chosen);

      const pattern = await open(piece);

      expect(pattern).toBeDefined();
      expect(runtime.patternManager.getArtifactEntryRef(pattern!)).toEqual(
        selectedRef,
      );
      expect(getPatternIdentityRef(piece)).toEqual(selectedRef);
      expect(getPatternSource(piece)).toBe(chosen);
    });

    it("leaves an origin its owner chose alone", async () => {
      // A surface the runtime supplies is still the space owner's piece. Once
      // they have pointed it somewhere else, the runtime supplying it is no
      // longer what decides where its code comes from.
      const piece = await preparePiece(refuseEveryFetch);
      const chosen = `https://programs.test${PARENT_PATH}`;
      await stampSource(piece, chosen);

      await open(piece);

      expect(getPatternSource(piece)).toBe(chosen);
      expect(getPieceSourceRevisions(piece).map((entry) => entry.operation))
        .toEqual([]);
    });

    it("supplies nothing for an origin that is not a system pattern", async () => {
      const piece = emptyPiece(refuseEveryFetch);
      expect(await open(piece, "https://programs.test/main.tsx"))
        .toBeUndefined();
    });

    it("records nothing for a supplied origin it cannot supply", async () => {
      // The origin the runtime may supply is settled before either path uses
      // it, so a piece that already exists is not stamped with one that a
      // piece not yet there would have been refused.
      const piece = await preparePiece(refuseEveryFetch);

      expect(await open(piece, "https://programs.test/main.tsx"))
        .toBeUndefined();

      expect(getPatternSource(piece)).toBeUndefined();
      expect(getPieceSourceRevisions(piece).map((entry) => entry.operation))
        .toEqual([]);
    });

    it("leaves the space holding the source behind what it answers with", async () => {
      // What a supplied open owes its caller is not a pattern object: it is
      // this space holding the source closure behind it, which the creation
      // revision retains and a later cross-space child replicates out of. An
      // identity this runtime already holds in memory is held under that
      // identity alone, with no space attached, so answering from there would
      // hand back a pattern whose closure this space never received.
      const v1Identity = await identityFor(source("v1"));
      const piece = emptyPiece(
        servingFetch(() => v1Identity, () => source("v1")),
      );
      // Live in this runtime's index, and compiled into another space, so the
      // only way this space ends up with the closure is by getting it here.
      const elsewhere = await Identity.fromPassphrase("another space");
      await runtime.patternManager.compilePattern(
        parentProgram(source("v1")),
        { space: elsewhere.did() },
      );

      const pattern = await open(piece);

      expect(runtime.patternManager.getArtifactEntryRef(pattern!)?.identity)
        .toBe(v1Identity);
      await runtime.patternManager.flushCompileCacheWrites();
      expect(
        await runtime.patternManager.getPatternSourceProgramByIdentity(
          v1Identity,
          signer.did(),
        ),
        "the space the surface is being created in must hold its source",
      ).toBeDefined();
    });

    it("leaves every space it opens a surface in holding that source", async () => {
      // One runtime serving many spaces is the case a process-global cache
      // could not answer: it compiles once, and every space after the first is
      // served a pattern whose closure was never persisted there. Opening per
      // surface piece has no first space — each one compiles into the space
      // its own piece lives in.
      const v1Identity = await identityFor(source("v1"));
      createRuntime(servingFetch(() => v1Identity, () => source("v1")));
      const spaces = [
        signer.did(),
        (await Identity.fromPassphrase("second served space")).did(),
      ];

      for (const space of spaces) {
        const piece = runtime.getCell<{ marker?: string }>(
          space,
          `supplied-${crypto.randomUUID()}`,
        );
        expect(await runtime.sourceReconciler.open(piece, PARENT_SOURCE))
          .toBeDefined();
      }

      await runtime.patternManager.flushCompileCacheWrites();
      for (const space of spaces) {
        expect(
          await runtime.patternManager.getPatternSourceProgramByIdentity(
            v1Identity,
            space,
          ),
          `${space} was served the surface without being given its source`,
        ).toBeDefined();
      }
    });

    it("supplies nothing when the origin's source cannot be resolved", async () => {
      // The host advertises an identity and then fails to serve the source
      // behind it. Nothing is left to run, and the failure is the pass's.
      const v1Identity = await identityFor(source("v1"));
      const piece = emptyPiece((input) => {
        const url = new URL(
          input instanceof Request
            ? input.url
            : input instanceof URL
            ? input.href
            : input,
        );
        return Promise.resolve(
          url.searchParams.has("identity")
            ? new Response(v1Identity)
            : new Response("gone", { status: 500 }),
        );
      });

      expect(await open(piece)).toBeUndefined();
    });

    it("abandons an in-flight supplied resolve on disposal", async () => {
      identityGate = defer();
      const requested = defer();
      const v1Identity = await identityFor(source("v1"));
      const piece = emptyPiece(async (input) => {
        const url = new URL(
          input instanceof Request
            ? input.url
            : input instanceof URL
            ? input.href
            : input,
        );
        if (url.searchParams.has("identity")) {
          requested.resolve();
          await identityGate!.promise;
          return new Response(v1Identity);
        }
        return new Response(parentSource);
      });

      const opening = open(piece);
      // The request is the witness that the pass is registered: disposal has
      // to have something in flight to abandon.
      await requested.promise;
      const disposing = runtime.sourceReconciler.dispose();
      identityGate.resolve();

      await disposing;
      expect(await opening).toBeUndefined();
    });

    it("answers rather than rejecting when nothing about the open works", async () => {
      // Opening a surface runs from a launch nothing awaits for its value, so
      // a rejection escaping it would surface as an unhandled one rather than
      // as a surface that did not come up. A runtime that cannot even say
      // which host serves the space is the shortest way to a throw before any
      // of the paths that answer for themselves.
      const piece = await preparePiece(refuseEveryFetch);
      const hostForSpace = runtime.hostForSpace;
      (runtime as unknown as { hostForSpace: () => URL }).hostForSpace = () => {
        throw new Error("no route for this space");
      };
      try {
        expect(await open(piece)).toBeUndefined();
      } finally {
        (runtime as unknown as { hostForSpace: typeof hostForSpace })
          .hostForSpace = hostForSpace;
      }
      expect(getPatternSource(piece)).toBeUndefined();
    });

    it("answers nothing for a piece it cannot even read", async () => {
      // Opening starts by reading the piece, which is what says whether it
      // exists at all. A read that fails outright — storage closing under a
      // launch is the ordinary way — leaves nothing to answer with, and the
      // caller is told so rather than handed a rejection.
      const piece = emptyPiece(refuseEveryFetch);
      await storageManager.close();

      expect(await open(piece)).toBeUndefined();
    });

    it("refuses source that does not compile to the advertised identity", async () => {
      // The host says one thing and serves another, so what it serves is not
      // the source that origin names.
      const v2Identity = await identityFor(source("v2"));
      const piece = emptyPiece(
        servingFetch(() => v2Identity, () => source("v1")),
      );
      expect(await open(piece)).toBeUndefined();
    });

    describe("a surface whose modules a runtime on the same host compiled", () => {
      // Two runtimes stand for two serving workers on one host: each holds
      // storage of its own, and they share one module byte cache. The first
      // opens the surface, compiling its source, and the second then opens
      // the same surface in the same space in its own storage.

      let byteCache: ProcessModuleByteCache;
      let restoreVersion: () => void;
      let secondStorage: ReturnType<typeof StorageManager.emulate>;
      let second: Runtime | undefined;

      const runtimeOver = (
        storage: ReturnType<typeof StorageManager.emulate>,
        fetch: RuntimeFetch,
      ): Runtime =>
        new Runtime({
          apiUrl: new URL("http://toolshed.test"),
          storageManager: storage,
          fetch,
          moduleByteCache: byteCache,
        });

      beforeEach(() => {
        byteCache = new ProcessModuleByteCache();
        restoreVersion = setCompileCacheRuntimeVersionForTesting(
          "supplied-source-open-test",
        );
        secondStorage = StorageManager.emulate({ as: signer });
        second = undefined;
      });

      afterEach(async () => {
        await second?.sourceReconciler.idle();
        await second?.patternManager.flushCompileCacheWrites();
        await second?.dispose();
        await secondStorage.close();
        restoreVersion();
      });

      /**
       * Opens the surface in a new piece of `target`, and returns the pattern
       * the open answers with and how many calls asked for the compiler stack
       * meanwhile.
       */
      const openCountingDemands = async (target: Runtime) => {
        let demands = 0;
        const stop = observeCompilerStackDemandsForTestingOnly(() => demands++);
        try {
          const pattern = await target.sourceReconciler.open(
            target.getCell(signer.did(), `supplied-${crypto.randomUUID()}`),
            PARENT_SOURCE,
          );
          await target.patternManager.flushCompileCacheWrites();
          return { pattern, demands };
        } finally {
          stop();
        }
      };

      /**
       * What `target` holds and stores for `pattern`: its entry, the program
       * it carries, and the compiled and source documents of its modules in
       * the space.
       */
      const surfaceState = async (target: Runtime, pattern: Pattern) => {
        const ref = target.patternManager.getArtifactEntryRef(pattern)!;
        const runtimeVersion = await target.patternManager
          .compileCacheRuntimeVersion({ patternCoverage: false });
        const tx = target.edit();
        try {
          return {
            ref,
            program: getPatternProgram(pattern),
            compiled: await loadCompiledClosure(
              target,
              signer.did(),
              ref.identity,
              { runtimeVersion: runtimeVersion! },
              tx,
            ),
            sources: await loadSourceClosure(
              target,
              signer.did(),
              ref.identity,
              tx,
            ),
          };
        } finally {
          tx.abort();
        }
      };

      it("opens the surface without asking for the compiler stack", async () => {
        const identity = await identityFor(source("v1"));
        const fetch = servingFetch(() => identity, () => source("v1"));
        runtime = runtimeOver(storageManager, fetch);
        expect((await openCountingDemands(runtime)).pattern).toBeDefined();

        second = runtimeOver(secondStorage, fetch);
        const opened = await openCountingDemands(second);
        expect(opened.pattern).toBeDefined();
        expect(opened.demands).toBe(0);
      });

      it("creates the surface's piece, recording its origin, without asking for the compiler stack", async () => {
        // A wish runs the pattern an open answers with in a transaction of its
        // own, which records the piece's creation revision and so verifies
        // the source closure the open saved.
        const identity = await identityFor(source("v1"));
        const fetch = servingFetch(() => identity, () => source("v1"));
        runtime = runtimeOver(storageManager, fetch);
        await openCountingDemands(runtime);

        second = runtimeOver(secondStorage, fetch);
        const target = second;
        const piece = target.getCell(
          signer.did(),
          `supplied-${crypto.randomUUID()}`,
        );
        let demands = 0;
        const stop = observeCompilerStackDemandsForTestingOnly(() => demands++);
        try {
          const pattern = await target.sourceReconciler.open(
            piece,
            PARENT_SOURCE,
          );
          const tx = target.edit();
          target.runner.run(tx, pattern!, {}, piece.withTx(tx), {
            sourceOrigin: PARENT_SOURCE,
          });
          target.prepareTxForCommit(tx);
          const { error } = await tx.commit().settled;
          expect(error).toBeUndefined();
          await target.idle();
        } finally {
          stop();
        }

        expect(demands).toBe(0);
        expect(getPieceSourceRevisions(piece).map((r) => r.origin)).toEqual([
          PARENT_SOURCE,
        ]);
      });

      it("opens the surface the compile opens", async () => {
        const identity = await identityFor(source("v1"));
        const fetch = servingFetch(() => identity, () => source("v1"));
        runtime = runtimeOver(storageManager, fetch);
        const compiled = (await openCountingDemands(runtime)).pattern!;

        second = runtimeOver(secondStorage, fetch);
        const cached = (await openCountingDemands(second)).pattern!;

        const expected = await surfaceState(runtime, compiled);
        expect(expected.ref).toEqual({ identity, symbol: SYMBOL });
        expect(expected.program).toBeDefined();
        expect(expected.compiled).toBeDefined();
        expect(expected.sources).toBeDefined();
        expect(await surfaceState(second, cached)).toEqual(expected);
      });

      it("answers a later open with the pattern it kept, reading no source", async () => {
        const identity = await identityFor(source("v1"));
        let sourceRequests = 0;
        const fetch = servingFetch(
          () => identity,
          () => source("v1"),
          (url) => {
            if (!url.searchParams.has("identity")) sourceRequests++;
          },
        );
        runtime = runtimeOver(storageManager, fetch);
        await openCountingDemands(runtime);

        second = runtimeOver(secondStorage, fetch);
        const first = (await openCountingDemands(second)).pattern;
        const requestsAfterFirst = sourceRequests;
        const later = await openCountingDemands(second);

        expect(later.pattern).toBe(first);
        expect(later.demands).toBe(0);
        expect(sourceRequests).toBe(requestsAfterFirst);
      });

      it("compiles a source the cache holds no program for", async () => {
        const v1Identity = await identityFor(source("v1"));
        runtime = runtimeOver(
          storageManager,
          servingFetch(() => v1Identity, () => source("v1")),
        );
        await openCountingDemands(runtime);

        const v2Identity = await identityFor(source("v2"));
        second = runtimeOver(
          secondStorage,
          servingFetch(() => v2Identity, () => source("v2")),
        );
        const opened = await openCountingDemands(second);

        expect(opened.demands).toBeGreaterThan(0);
        expect(second.patternManager.getArtifactEntryRef(opened.pattern!))
          .toEqual({ identity: v2Identity, symbol: SYMBOL });
      });
    });
  });

  describe("guarding the write", () => {
    it("shares one reconciliation between concurrent openings", async () => {
      const v1Identity = await identityFor(source("v1"));
      let identityRequests = 0;
      identityGate = defer();
      const piece = await preparePiece(
        servingFetch(() => v1Identity, () => source("v1"), (url) => {
          if (url.searchParams.has("identity")) identityRequests++;
        }),
      );
      await stampSource(piece, PARENT_SOURCE);

      const both = Promise.all([reconcile(piece), reconcile(piece)]);
      identityGate.resolve();
      expect(await both).toEqual(["current", "current"]);
      expect(identityRequests).toBe(1);
    });

    it("starts a fresh pass for a piece reopened as its abandoned one unwinds", async () => {
      // Stopping a piece abandons the pass in flight for it. Opening it again
      // before that pass has finished unwinding must not be answered by the
      // abandoned one: the piece would start on source its origin had already
      // replaced, which is the whole thing reconciling before a start prevents.
      const v2Identity = await identityFor(source("v2"));
      const identityRequested = defer<void>();
      identityGate = defer();
      let identityRequests = 0;
      const piece = await preparePiece(async (input) => {
        const url = new URL(
          input instanceof Request
            ? input.url
            : input instanceof URL
            ? input.href
            : input,
        );
        if (url.searchParams.has("identity")) {
          identityRequests++;
          identityRequested.resolve();
          await identityGate!.promise;
          return new Response(v2Identity);
        }
        return new Response(
          url.pathname === SOURCE_PATH ? source("v2") : parentSource,
        );
      });
      await stampSource(piece, PARENT_SOURCE);

      const abandoned = reconcile(piece);
      await identityRequested.promise;
      runtime.sourceReconciler.unwatch(piece);
      const reopened = reconcile(piece);
      identityGate.resolve();
      await abandoned;
      await reopened;
      await runtime.sourceReconciler.idle();

      expect(identityRequests).toBe(2);
      expect(getPatternIdentityRef(piece)?.identity).toBe(v2Identity);
    });

    it("does not apply an update once the recorded origin has changed", async () => {
      const v2Identity = await identityFor(source("v2"));
      const identityRequested = defer();
      identityGate = defer();
      const piece = await preparePiece(async (input) => {
        const url = new URL(
          input instanceof Request
            ? input.url
            : input instanceof URL
            ? input.href
            : input,
        );
        if (url.searchParams.has("identity")) {
          identityRequested.resolve();
          await identityGate!.promise;
          return new Response(v2Identity);
        }
        return new Response(
          url.pathname === SOURCE_PATH ? source("v2") : parentSource,
        );
      });
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      const running = reconcile(piece);
      await identityRequested.promise;
      // A detach lands while the update is resolving. The transition it was
      // going to write names an origin the piece no longer follows.
      await runtime.editWithRetry((tx) => {
        piece.withTx(tx).setMetaRaw(
          "patternSource",
          undefined,
          rawMetaWriteAuthorization,
        );
      });
      identityGate.resolve();

      expect(await running).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
      expect(getPieceSourceRevisions(piece)).toEqual([]);
    });

    it("does not apply an update once the piece's pattern has moved", async () => {
      // The candidate was compared against the pattern the piece was running
      // when the pass began. A piece that has moved to a different pattern
      // since is not the piece that comparison was about, so the transition
      // is dropped rather than applied over it.
      const v2Identity = await identityFor(source("v2"));
      const identityRequested = defer<void>();
      identityGate = defer();
      const piece = await preparePiece(async (input) => {
        const url = new URL(
          input instanceof Request
            ? input.url
            : input instanceof URL
            ? input.href
            : input,
        );
        if (url.searchParams.has("identity")) {
          identityRequested.resolve();
          await identityGate!.promise;
          return new Response(v2Identity);
        }
        return new Response(
          url.pathname === SOURCE_PATH ? source("v2") : parentSource,
        );
      });
      await stampSource(piece, PARENT_SOURCE);

      const pass = reconcile(piece);
      await identityRequested.promise;
      const moved = await compileMarkerPattern("v3");
      const movedRef = runtime.patternManager.getArtifactEntryRef(moved)!;
      const { error } = await runtime.editWithRetry((tx) => {
        piece.withTx(tx).setMetaRaw(
          "patternIdentity",
          movedRef,
          rawMetaWriteAuthorization,
        );
      });
      expect(error).toBeUndefined();
      identityGate.resolve();

      expect(await pass).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(movedRef);
    });

    it("does not apply an update once the piece has moved under the write", async () => {
      // The candidate was compared against the pattern the piece ran when the
      // pass read it, and the write is proved against that same pattern. A
      // move landing after the comparison but before the write drops the
      // transition rather than applying it over a piece it was never about.
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      await stampSource(piece, PARENT_SOURCE);
      const moved = await compileMarkerPattern("v3");
      const movedRef = runtime.patternManager.getArtifactEntryRef(moved)!;

      // The last await the pass takes before opening its write transaction.
      const sync = runtime.syncStoredSetupArgument.bind(runtime);
      runtime.syncStoredSetupArgument = async (
        ...args: Parameters<typeof sync>
      ) => {
        const unchanged = await sync(...args);
        const { error } = await runtime.editWithRetry((tx) => {
          piece.withTx(tx).setMetaRaw(
            "patternIdentity",
            movedRef,
            rawMetaWriteAuthorization,
          );
        });
        expect(error).toBeUndefined();
        return unchanged;
      };
      try {
        expect(await reconcile(piece)).toBe("unapplied");
      } finally {
        runtime.syncStoredSetupArgument = sync;
      }
      expect(getPatternIdentityRef(piece)).toEqual(movedRef);
      expect(getPatternSource(piece)).toBe(PARENT_SOURCE);
    });

    it("reports no update when the piece stops while the write is in flight", async () => {
      // The write transaction re-checks the abort signal on entry, so a stop
      // landing after that check still commits. What it must not do is report
      // an update: the piece is no longer running, and a caller told the
      // source moved would resync and start a piece that was just stopped.
      const v2Identity = await identityFor(source("v2"));
      const piece = await preparePiece(
        servingFetch(() => v2Identity, () => source("v2")),
      );
      await stampSource(piece, PARENT_SOURCE);

      // Setup runs inside the write callback, after the entry check.
      const setup = runtime.setup.bind(runtime);
      runtime.setup = ((...args: Parameters<typeof setup>) => {
        runtime.sourceReconciler.unwatch(piece);
        return setup(...args);
      }) as typeof runtime.setup;
      try {
        expect(await reconcile(piece)).toBe("unapplied");
      } finally {
        runtime.setup = setup;
      }
    });

    describe("on a runtime whose seals commit later", () => {
      it("adopts the update once the seals have committed", async () => {
        const v2Identity = await identityFor(source("v2"));
        const piece = await preparePiece(
          servingFetch(() => v2Identity, () => source("v2")),
        );
        await stampSource(piece, PARENT_SOURCE);
        let waited = 0;
        runtime.sealsCommitted = () => {
          waited++;
          return Promise.resolve();
        };

        expect(await reconcile(piece)).toBe("updated");
        expect(waited).toBe(1);
        expect(getPatternIdentityRef(piece)?.identity).toBe(v2Identity);
      });

      it("reports no update and records nothing when the piece stops while the seals commit", async () => {
        const v2Identity = await identityFor(source("v2"));
        const piece = await preparePiece(
          servingFetch(() => v2Identity, () => source("v2")),
        );
        const originalRef = getPatternIdentityRef(piece);
        await stampSource(piece, PARENT_SOURCE);
        runtime.sealsCommitted = () => {
          runtime.sourceReconciler.unwatch(piece);
          return Promise.resolve();
        };

        expect(await reconcile(piece)).toBe("unavailable");
        expect(getPatternIdentityRef(piece)).toEqual(originalRef);
        expect(getPieceReconciliation(piece)).toBeUndefined();
      });
    });

    it("abandons an in-flight reconciliation on disposal", async () => {
      const identityRequested = defer();
      identityGate = defer();
      const piece = await preparePiece(async () => {
        identityRequested.resolve();
        await identityGate!.promise;
        return new Response(await identityFor(source("v2")));
      });
      const originalRef = getPatternIdentityRef(piece);
      await stampSource(piece, PARENT_SOURCE);

      const running = reconcile(piece);
      await identityRequested.promise;
      const disposed = runtime.sourceReconciler.dispose();
      identityGate.resolve();
      await disposed;

      expect(await running).toBe("unavailable");
      expect(getPatternIdentityRef(piece)).toEqual(originalRef);
    });

    it("reports a reconciliation requested after disposal as detached", async () => {
      const piece = await preparePiece(refuseEveryFetch);
      await stampSource(piece, PARENT_SOURCE);
      await runtime.sourceReconciler.dispose();
      expect(await reconcile(piece)).toBe("detached");
    });
  });
});
