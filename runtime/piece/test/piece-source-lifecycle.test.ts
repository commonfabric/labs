import { expect } from "@std/expect";
import { createSession, Identity } from "@commonfabric/identity";
import { defer } from "@commonfabric/async/defer";
import { terminateWorker } from "@commonfabric/platform/worker-lifetime";
import { linkRefFrom } from "@commonfabric/data-model/cell-rep";
import {
  type Cell,
  getPatternIdentityRef,
  getPatternSource,
  getPieceReconciliation,
  getPieceSourceRevisions,
  getPieceSourceSnapshot,
  PATTERN_KEY_MOVE_COUNT,
  Runtime,
  type RuntimeProgram,
  setPatternSource,
  setPieceReconciliation,
} from "@commonfabric/runner";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { ExtendedStorageTransaction } from "../../runner/src/storage/extended-storage-transaction.ts";
import { patchableCell } from "../../runner/test/support/patchable-cell.ts";
import { watchMetaReads } from "../../runner/test/support/watch-meta-reads.ts";
import {
  readPieceSourceRevision,
  readPieceSourceState,
  reconcilePieceSource,
} from "../src/ops/piece-origin.ts";
import {
  isPieceSourceCompatibilityRefusal,
  PieceController,
  PieceSourceChangedError,
} from "../src/ops/piece-controller.ts";
import { PiecesController } from "../src/ops/pieces-controller.ts";
import { rawMetaWriteAuthorization } from "@commonfabric/runner/meta-seam";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const signer = await Identity.fromPassphrase("piece source lifecycle");

/**
 * Runs the fixture module `fixture` in a worker of its own, and returns the
 * outcome it posts once that worker has been torn down.
 */
async function fixtureOutcome<T>(fixture: string): Promise<T> {
  const worker = new Worker(
    new URL(`./fixtures/${fixture}`, import.meta.url).href,
    { type: "module" },
  );
  const posted = defer<T & { lifetimeLock: string | undefined }>();
  worker.onmessage = (event) => posted.resolve(event.data);
  worker.onerror = (event) =>
    posted.reject(event.error ?? new Error(event.message));

  let lifetimeLock: string | undefined;
  try {
    const outcome = await posted.promise;
    lifetimeLock = outcome.lifetimeLock;
    return outcome;
  } finally {
    await terminateWorker(worker, lifetimeLock);
  }
}

function versionProgram(version: string): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { NAME, pattern } from 'commonfabric';",
        "export default pattern<{ seed?: string }>(() => ({",
        "  [NAME]: 'Source lifecycle',",
        `  version: ${JSON.stringify(version)},`,
        "}));",
        "",
      ].join("\n"),
    }],
  };
}

// `versionProgram(version)` with its entry at `route`, as a program fetched
// from the deployment's patterns route names it.
function routedVersionProgram(route: string, version: string): RuntimeProgram {
  const [file] = versionProgram(version).files;
  return { main: route, files: [{ ...file, name: route }] };
}

// A module whose default export and `other` export each take an optional
// `seed` of the type named, selected by `mainExport`.
function twoExportProgram(
  seeds: { default: "string" | "number"; other: "string" | "number" },
  version: string,
  mainExport = "default",
): RuntimeProgram {
  return {
    main: "/main.tsx",
    mainExport,
    files: [{
      name: "/main.tsx",
      contents: [
        "import { pattern } from 'commonfabric';",
        `export default pattern<{ seed?: ${seeds.default} }>(() => ({`,
        `  version: ${JSON.stringify(`default-${version}`)},`,
        "}));",
        `export const other = pattern<{ seed?: ${seeds.other} }>(() => ({`,
        `  version: ${JSON.stringify(`other-${version}`)},`,
        "}));",
        "",
      ].join("\n"),
    }],
  };
}

// A pattern that reads a data file, with the file attached and classified as
// data. What the source state and a revision say about it is what a writer
// built on either would need to put the package back the way it came.
function dataFileProgram(): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [
      {
        name: "/main.tsx",
        contents: [
          "import { dataFile, NAME, pattern } from 'commonfabric';",
          "export default pattern(() => ({",
          "  [NAME]: 'Reads a data file',",
          "  cities: JSON.parse(dataFile('/data/cities.json')).cities,",
          "}));",
          "",
        ].join("\n"),
      },
      { name: "/data/cities.json", contents: '{ "cities": ["Oslo"] }\n' },
    ],
    dataFiles: ["/data/cities.json"],
  };
}

function incompatibleProgram(): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { pattern } from 'commonfabric';",
        "export default pattern<{ required: number }>(({ required }) => ({",
        "  required: required ?? 0,",
        "}));",
        "",
      ].join("\n"),
    }],
  };
}

function incompatibleSeedProgram(version: string): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { pattern } from 'commonfabric';",
        "export default pattern<{ seed?: number }>(() => ({",
        `  version: ${JSON.stringify(version)},`,
        "}));",
        "",
      ].join("\n"),
    }],
  };
}

function optionalModeProgram(version: 1 | 2): RuntimeProgram {
  const input = version === 1
    ? "interface Input { value: number; }"
    : "interface Input { value: number; mode?: number; }";
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { pattern } from 'commonfabric';",
        input,
        "export default pattern<Input>(({ value }) => ({ value }));",
        "",
      ].join("\n"),
    }],
  };
}

function incompatibleOptionalModeProgram(): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { pattern } from 'commonfabric';",
        "interface Input { value: number; mode?: number; }",
        "export default pattern<Input, { value: string }>(() => ({",
        "  value: 'changed',",
        "}));",
        "",
      ].join("\n"),
    }],
  };
}

function unionValueProgram(): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { pattern } from 'commonfabric';",
        "interface Output { value: number | string; }",
        "export default pattern<{}, Output>(() => ({ value: 1 }));",
        "",
      ].join("\n"),
    }],
  };
}

function numberValueProgram(): RuntimeProgram {
  return {
    main: "/main.tsx",
    files: [{
      name: "/main.tsx",
      contents: [
        "import { pattern } from 'commonfabric';",
        "interface Output { value: number; }",
        "export default pattern<{}, Output>(() => ({ value: 1 }));",
        "",
      ].join("\n"),
    }],
  };
}

function installFetchStub(
  sources: Record<string, RuntimeProgram>,
  onFetch: () => void = () => {},
  releases: Record<string, string> = {},
  identities: Record<string, string> = {},
  moves: Record<string, string> = {},
  sourceMoves: Record<string, string> = {},
): () => void {
  const original = globalThis.fetch;
  globalThis.fetch = ((input: string | URL | Request) => {
    const url = new URL(
      typeof input === "string"
        ? input
        : input instanceof URL
        ? input.href
        : input.url,
    );
    onFetch();
    // As the patterns route answers: `?identity` with the identity the
    // program compiles to, and the release time and the pattern move count
    // beside it, and the source itself with the move count `sourceMoves`
    // gives, apart from the other, as a host that serves the two from
    // different releases would.
    if (url.searchParams.has("identity")) {
      const identity = identities[url.pathname];
      const releasedAt = releases[url.pathname];
      const counted = moves[url.pathname];
      return Promise.resolve(
        identity === undefined
          ? new Response("not found", { status: 404 })
          : new Response(identity, {
            status: 200,
            headers: {
              "content-type": "text/plain",
              ...(releasedAt === undefined
                ? {}
                : { "CF-Released-At": releasedAt }),
              ...(counted === undefined
                ? {}
                : { "CF-Pattern-Key-Moves": counted }),
            },
          }),
      );
    }
    const program = sources[url.pathname];
    if (program === undefined) {
      return Promise.resolve(new Response("not found", { status: 404 }));
    }
    const entry = program.files.find((file) => file.name === program.main);
    const sourceCount = sourceMoves[url.pathname];
    return Promise.resolve(
      new Response(entry?.contents ?? "not found", {
        status: entry === undefined ? 404 : 200,
        headers: {
          "content-type": "text/typescript-jsx",
          ...(sourceCount === undefined
            ? {}
            : { "CF-Pattern-Key-Moves": sourceCount }),
        },
      }),
    );
  }) as typeof globalThis.fetch;
  return () => {
    globalThis.fetch = original;
  };
}

describe("piece source lifecycle", () => {
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;
  let pieces: PiecesController;
  let webSources: Record<string, RuntimeProgram>;
  let webReleases: Record<string, string>;
  let webIdentities: Record<string, string>;
  let webMoves: Record<string, string>;
  let webSourceMoves: Record<string, string>;
  let webFetches: number;
  let restoreFetch: () => void;

  beforeEach(async () => {
    webSources = {};
    webReleases = {};
    webIdentities = {};
    webMoves = {};
    webSourceMoves = {};
    webFetches = 0;
    restoreFetch = installFetchStub(
      webSources,
      () => webFetches++,
      webReleases,
      webIdentities,
      webMoves,
      webSourceMoves,
    );
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager,
    });
    pieces = new PiecesController(
      createSession({
        identity: signer,
        spaceDid: await runtime.createSpace(),
      }),
      runtime,
    );
    await pieces.synced();
  });

  afterEach(async () => {
    await runtime?.dispose();
    await storageManager?.close();
    restoreFetch();
  });

  /**
   * A piece whose user-scoped instance runs `program`, its space instance
   * holding none, opened at that scope.
   */
  async function userScopedPiece(
    program: RuntimeProgram,
  ): Promise<{ piece: PieceController; id: string }> {
    const space = pieces.getSpace();
    const pattern = await runtime.patternManager.compilePattern(program, {
      space,
    });
    const id = runtime.getCell(space, `user-scoped-${crypto.randomUUID()}`)
      .getAsNormalizedFullLink().id;
    await runtime.runSynced(
      runtime.getCellFromEntityId(space, id, [], undefined, undefined, "user"),
      pattern,
      {},
    );
    return { piece: await pieces.get(id, false, undefined, "user"), id };
  }

  async function stampOrigin(
    piece: Awaited<ReturnType<PiecesController["create"]>>,
    origin: string,
  ): Promise<void> {
    const { error } = await runtime.editWithRetry((tx) => {
      setPatternSource(piece.getCell(), tx, origin);
    });
    if (error !== undefined) throw error;
  }

  /**
   * Empties `piece`'s source log, leaving it as a piece made by a path that
   * records no creation revision.
   */
  async function clearSourceLog(
    piece: Awaited<ReturnType<PiecesController["create"]>>,
  ): Promise<void> {
    const { error } = await runtime.editWithRetry((tx) => {
      piece.getCell().withTx(tx).setMetaRaw(
        "pieceSourceHistory",
        undefined,
        rawMetaWriteAuthorization,
      );
    });
    if (error !== undefined) throw error;
  }

  it("preloads source verification before creating a piece", async () => {
    const result = await fixtureOutcome<{
      history?: string[];
      error?: string;
    }>("piece-source-compiler-preload.ts");

    expect(result.error).toBeUndefined();
    expect(result.history).toEqual(["create"]);
  });

  it("preloads source verification before an unavailable-baseline transition", async () => {
    const result = await fixtureOutcome<{
      baseline?: string;
      history?: string[];
      error?: string;
    }>("piece-source-transition-compiler-preload.ts");

    expect(result.error).toBeUndefined();
    expect(result.baseline).toBe("unavailable");
    expect(result.history).toEqual(["repoint"]);
  });

  it("keeps a directly-created same-host piece detached", async () => {
    // A module's authored filename says nothing about where its code came
    // from, even when it is spelled like a route this deployment serves.
    const path = "/api/patterns/system/manual-piece.tsx";
    const program = {
      ...versionProgram("local"),
      main: path,
      files: [{
        ...versionProgram("local").files[0],
        name: path,
      }],
    };
    webSources[path] = versionProgram("remote");

    const piece = await pieces.create(program, { input: {} });
    expect(await reconcilePieceSource(runtime, piece.getCell()))
      .toBe("detached");

    expect(webFetches).toBe(0);
    expect(getPatternSource(piece.getCell())).toBeUndefined();
    const sourceState = await readPieceSourceState(runtime, piece.getCell());
    expect(sourceState.history.map((revision) => revision.operation)).toEqual([
      "create",
    ]);
    const revisionSource = await readPieceSourceRevision(
      runtime,
      piece.getCell(),
      sourceState.history[0].revisionId,
    );
    expect(revisionSource.files).toEqual(program.files);
    await expect(
      readPieceSourceRevision(runtime, piece.getCell(), "missing-revision"),
    ).rejects.toThrow("source revision missing-revision was not found");
    expect(await piece.result.get(["version"])).toBe("local");
  });

  it("says which of a piece's source files carry data", async () => {
    const program = dataFileProgram();
    const piece = await pieces.create(program, { input: {} });
    const sourceState = await readPieceSourceState(runtime, piece.getCell());
    expect(sourceState.files.map((file) => file.name).sort()).toEqual([
      "/data/cities.json",
      "/main.tsx",
    ]);
    // Without this the two entries are indistinguishable, and rebuilding the
    // package from them compiles the JSON as TypeScript.
    expect(sourceState.dataFiles).toEqual(["/data/cities.json"]);
    const revisionSource = await readPieceSourceRevision(
      runtime,
      piece.getCell(),
      sourceState.history[0].revisionId,
    );
    expect(revisionSource.dataFiles).toEqual(["/data/cities.json"]);
  });

  it("says which of a piece's source files are further entries, such as its tests", async () => {
    const piece = await pieces.create({
      main: "/main.tsx",
      files: [
        ...versionProgram("rooted").files,
        {
          name: "/main.test.tsx",
          contents: "import main from './main.tsx';\nexport default main;\n",
        },
      ],
      sourceRoots: ["/main.test.tsx"],
    }, { input: {} });
    const sourceState = await readPieceSourceState(runtime, piece.getCell());
    expect(sourceState.sourceRoots).toEqual(["/main.test.tsx"]);
    const revisionSource = await readPieceSourceRevision(
      runtime,
      piece.getCell(),
      sourceState.history[0].revisionId,
    );
    expect(revisionSource.sourceRoots).toEqual(["/main.test.tsx"]);
  });

  it("rejects malformed actions and actions that do not apply", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    const state = await readPieceSourceState(runtime, piece.getCell());

    await expect(
      piece.changeSource(null as never),
    ).rejects.toThrow("unsupported piece source action");
    await expect(
      piece.changeSource({ kind: "unsupported" } as never),
    ).rejects.toThrow("unsupported piece source action");
    await expect(
      piece.changeSource({ kind: "detach" }),
    ).rejects.toThrow("piece is not following a source");
    await expect(
      piece.changeSource({ kind: "restore", revisionId: "missing" }),
    ).rejects.toThrow("source revision missing does not exist");
    await expect(
      piece.changeSource({
        kind: "follow",
        revisionId: state.history[0].revisionId,
      }),
    ).rejects.toThrow("has no origin to follow");
    await expect(
      piece.changeSource({ kind: "repoint", url: "   " } as never),
    ).rejects.toThrow("unsupported piece source action");
    await expect(
      piece.changeSource({ kind: "adopt" }),
    ).rejects.toThrow("piece is not following a source");
  });

  it("refuses to prepare a malformed action or a detach, and leaves the source as it was", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, "system:current.tsx");
    const before = getPieceSourceSnapshot(piece.getCell());

    await expect(
      piece.prepareSourceChange({ kind: "unsupported" } as never),
    ).rejects.toThrow("unsupported piece source action");
    await expect(
      piece.prepareSourceChange({ kind: "detach" }),
    ).rejects.toThrow("a detach adopts no candidate to prepare");
    expect(getPieceSourceSnapshot(piece.getCell())).toEqual(before);
  });

  it("refuses a served change that names no prepared change, and leaves the source as it was", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, "system:current.tsx");
    const before = getPieceSourceSnapshot(piece.getCell());

    await expect(
      piece.changeSource({ kind: "detach" }, {
        served: { actingUser: signer.did() },
      }),
    ).rejects.toThrow("a served source change applies a prepared change");
    expect(getPieceSourceSnapshot(piece.getCell())).toEqual(before);
  });

  it("refuses an entered origin the source URL policy does not allow", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });

    await expect(
      piece.changeSource({ kind: "repoint", url: "../pattern.tsx" }),
    ).rejects.toThrow("is not an absolute URL");
    await expect(
      piece.changeSource({ kind: "repoint", url: "ftp://source.test/p.tsx" }),
    ).rejects.toThrow("names no program");
    await expect(
      piece.changeSource({
        kind: "repoint",
        url: "https://source.test/p.tsx",
      }),
    ).rejects.toThrow("is an external endpoint");
    // A URL's origin excludes its user information, so the patterns route
    // spelled with credentials still resolves to this host and is followable
    // but for them. The credentials guard is what refuses it.
    await expect(
      piece.changeSource({
        kind: "repoint",
        url: "http://user:secret@toolshed.test/api/patterns/p.tsx",
      }),
    ).rejects.toThrow("may not carry credentials");
    // A protocol-relative string reads as a path on this host and resolves to
    // another authority, and nothing follows one, so a piece that accepted it
    // would report an origin as fine that no reconciliation can ever reach.
    await expect(
      piece.changeSource({ kind: "repoint", url: "//evil.example/p.tsx" }),
    ).rejects.toThrow("resolves to http://evil.example");
    // A backslash is a separator to the URL parser, so this one swaps hosts
    // too while looking even more like a local path.
    await expect(
      piece.changeSource({ kind: "repoint", url: "/\\evil.example/p.tsx" }),
    ).rejects.toThrow("resolves to http://evil.example");
    expect(getPatternSource(piece.getCell())).toBeUndefined();
    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.map((revision) => revision.operation)).toEqual([
      "create",
    ]);
  });

  it("follows the origin a direct edit names, and takes what it serves when reconciled", async () => {
    // The route serves a release and advertises the identity it compiles to
    // there, which is what reconciliation asks for first.
    const route = "/api/patterns/entered.tsx";
    webSources[route] = versionProgram("entered-v2");
    webIdentities[route] = runtime.patternManager.getArtifactEntryRef(
      await runtime.patternManager.compilePattern(
        routedVersionProgram(route, "entered-v2"),
        { space: pieces.getSpace(), persist: false },
      ),
    )!.identity;
    const piece = await pieces.create(versionProgram("v1"), { input: {} });

    const edit = await piece.setPattern(versionProgram("vendored"), {
      origin: "system:entered.tsx",
    });
    expect(edit).toMatchObject({
      status: "committed",
      origin: "system:entered.tsx",
      detachedOrigin: null,
    });
    // The edit runs what it was given; the origin is not read for it.
    expect(webFetches).toBe(0);
    expect(await piece.result.get(["version"])).toBe("vendored");
    expect(getPatternSource(piece.getCell())).toBe("system:entered.tsx");
    expect(getPieceSourceRevisions(piece.getCell()).at(-1)).toMatchObject({
      operation: "edit",
      origin: "system:entered.tsx",
      pattern: edit.ref,
    });

    expect(await reconcilePieceSource(runtime, piece.getCell())).toBe(
      "updated",
    );
    expect(await piece.result.get(["version"])).toBe("entered-v2");
    expect(getPatternSource(piece.getCell())).toBe("system:entered.tsx");
  });

  it("says what a direct edit did to the origin: kept, replaced, or detached", async () => {
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await piece.setPattern(versionProgram("v2"), {
      origin: "system:entered.tsx",
    });

    const kept = await piece.setPattern(versionProgram("v3"), {
      origin: "system:entered.tsx",
    });
    expect(kept.detachedOrigin).toBeNull();
    expect(kept.origin).toBe("system:entered.tsx");

    const replaced = await piece.setPattern(versionProgram("v4"), {
      origin: "system:other.tsx",
    });
    expect(replaced.detachedOrigin).toBe("system:entered.tsx");
    expect(replaced.origin).toBe("system:other.tsx");

    const detached = await piece.setPattern(versionProgram("v5"));
    expect(detached.detachedOrigin).toBe("system:other.tsx");
    expect(detached.origin).toBeUndefined();
    expect(getPatternSource(piece.getCell())).toBeUndefined();

    // A rooted path is stored as the URL it names, and the receipt says so:
    // naming it again keeps the origin rather than detaching it.
    const rooted = await piece.setPattern(versionProgram("v6"), {
      origin: "/api/patterns/entered.tsx",
    });
    expect(rooted.origin).toBe("http://toolshed.test/api/patterns/entered.tsx");
    expect(getPatternSource(piece.getCell())).toBe(rooted.origin);
    const rootedAgain = await piece.setPattern(versionProgram("v7"), {
      origin: "/api/patterns/entered.tsx",
    });
    expect(rootedAgain.detachedOrigin).toBeNull();
  });

  it("refuses a direct edit naming an origin no follow can take, writing nothing", async () => {
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    const before = getPatternIdentityRef(piece.getCell());

    await expect(
      piece.setPattern(versionProgram("v2"), {
        origin: "https://source.test/pattern.tsx",
      }),
    ).rejects.toThrow("not a source origin");
    // A fabric origin of a shape no follow takes is refused without being
    // read, rather than recorded as one the piece could never adopt from.
    const hash = "A".repeat(43);
    const space = pieces.getSpace();
    for (
      const [origin, refusal] of [
        [`cf:/${space}/friendly-name`, "stable fabric entity or pattern"],
        [`cf:pattern:${hash}/schemas`, "subpaths are not supported"],
        [`cf:/friendly-space/of:fid1:${hash}`, "explicit space DID"],
        [`cf:/${space}/${piece.id}`, "a piece cannot follow itself"],
      ]
    ) {
      await expect(
        piece.setPattern(versionProgram("v2"), { origin }),
      ).rejects.toThrow(refusal);
    }

    expect(getPatternIdentityRef(piece.getCell())).toEqual(before);
    expect(getPatternSource(piece.getCell())).toBeUndefined();
    expect(await piece.result.get(["version"])).toBe("v1");
  });

  it("changes the source of a piece addressed at a scope on that scope's instance", async () => {
    const { piece, id } = await userScopedPiece(versionProgram("v1"));

    const receipt = await piece.setPattern(versionProgram("v2"));

    expect(await piece.result.get(["version"])).toBe("v2");
    const reopened = await pieces.get(id, false, undefined, "user");
    expect(getPatternIdentityRef(reopened.getCell())).toEqual(receipt.ref);
    expect(getPieceSourceRevisions(reopened.getCell()).at(-1)?.revisionId)
      .toBe(receipt.revisionId);
    // The space instance of the same id is a different piece, left alone.
    const spaceInstance = runtime.getCellFromEntityId(pieces.getSpace(), id);
    await spaceInstance.sync();
    expect(getPatternIdentityRef(spaceInstance)).toBeUndefined();
  });

  it("reloads a scoped controller's schema from its instance after a refused update, as for a space piece", async () => {
    const program = versionProgram("v1");
    const { id } = await userScopedPiece(program);
    // As a serving runtime opens a requester's piece: a schemaless cell, and
    // the identity whose instance the controller reads and writes.
    const cell = runtime.getCellFromEntityId(
      pieces.getSpace(),
      id,
      [],
      undefined,
      undefined,
      "user",
    );
    await cell.sync();
    const piece = new PieceController(pieces, cell, {
      scopeKeyIdentity: runtime.scopeKeyIdentity,
    });
    expect(piece.getCell().getAsNormalizedFullLink().schema).toBeUndefined();

    // Refused before it writes anything; the controller then reloads the
    // schema the durable pattern declares.
    await expect(
      piece.setPattern(versionProgram("v2"), {
        expectedPattern: { identity: "elsewhere", symbol: "default" },
      }),
    ).rejects.toThrow(PieceSourceChangedError);

    const pattern = await runtime.patternManager.compilePattern(program, {
      space: pieces.getSpace(),
    });
    expect(piece.getCell().getAsNormalizedFullLink().schema).toEqual(
      pattern.resultSchema,
    );
  });

  it("points a piece addressed at a scope at an origin on that scope's instance", async () => {
    webSources["/api/patterns/entered.tsx"] = versionProgram("entered-v1");
    const { piece, id } = await userScopedPiece(versionProgram("v1"));

    expect(
      await piece.changeSource({ kind: "repoint", url: "system:entered.tsx" }),
    ).toEqual({ status: "applied" });

    expect(await piece.result.get(["version"])).toBe("entered-v1");
    const reopened = await pieces.get(id, false, undefined, "user");
    expect(getPatternSource(reopened.getCell())).toBe("system:entered.tsx");
  });

  it("refuses to point a piece at itself", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });

    await expect(
      piece.changeSource({
        kind: "repoint",
        url: `cf:/${pieces.getSpace()}/${piece.id}`,
      }),
    ).rejects.toThrow("a piece cannot follow itself");
    expect(getPatternSource(piece.getCell())).toBeUndefined();
  });

  it("points a piece at a deployment pattern it has never followed", async () => {
    webSources["/api/patterns/entered.tsx"] = versionProgram("entered-v1");
    const piece = await pieces.create(versionProgram("v1"), { input: {} });

    expect(
      await piece.changeSource({
        kind: "repoint",
        url: "system:entered.tsx",
      }),
    ).toEqual({ status: "applied" });

    expect(getPatternSource(piece.getCell())).toBe("system:entered.tsx");
    expect(await piece.result.get(["version"])).toBe("entered-v1");
    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.at(-1)).toMatchObject({ operation: "repoint" });
    expect(state.origin).toMatchObject({
      kind: "system",
      recorded: "system:entered.tsx",
    });
  });

  it("repoints a piece still on the pattern and empty source log it is pinned to", async () => {
    webSources["/api/patterns/entered.tsx"] = versionProgram("entered-v1");
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await clearSourceLog(piece);
    const pattern = getPatternIdentityRef(piece.getCell())!;

    expect(
      await piece.changeSource(
        { kind: "repoint", url: "system:entered.tsx" },
        { expectedPattern: pattern, expectedRevision: null },
      ),
    ).toEqual({ status: "applied" });

    expect(getPatternSource(piece.getCell())).toBe("system:entered.tsx");
    expect(await piece.result.get(["version"])).toBe("entered-v1");
    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.map((revision) => revision.operation)).toEqual([
      "baseline",
      "repoint",
    ]);
  });

  it("throws `PieceSourceChangedError` for an empty-log pin on a piece with a revision", async () => {
    webSources["/api/patterns/entered.tsx"] = versionProgram("entered-v1");
    const piece = await pieces.create(versionProgram("v1"), { input: {} });

    await expect(
      piece.changeSource(
        { kind: "repoint", url: "system:entered.tsx" },
        { expectedRevision: null },
      ),
    ).rejects.toThrow(PieceSourceChangedError);

    expect(getPatternSource(piece.getCell())).toBeUndefined();
    expect(await piece.result.get(["version"])).toBe("v1");
  });

  it("throws `PieceSourceChangedError` for a revision pin a same-pattern detach moved past", async () => {
    // The detach keeps the pattern, so a pattern pin alone would let the
    // repoint below undo it; the revision pin is what refuses.
    webSources["/api/patterns/entered.tsx"] = versionProgram("entered-v1");
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    const pattern = getPatternIdentityRef(piece.getCell())!;
    const proved = getPieceSourceSnapshot(piece.getCell())!.revisionId;
    await stampOrigin(piece, "system:pattern.tsx");
    expect(await piece.changeSource({ kind: "detach" })).toEqual({
      status: "applied",
    });
    expect(getPatternIdentityRef(piece.getCell())).toEqual(pattern);

    await expect(
      piece.changeSource(
        { kind: "repoint", url: "system:entered.tsx" },
        { expectedPattern: pattern, expectedRevision: proved },
      ),
    ).rejects.toThrow(
      /ends at revision .*, but this change was proved against one that ends at revision/,
    );

    expect(getPatternSource(piece.getCell())).toBeUndefined();
    expect(await piece.result.get(["version"])).toBe("v1");
  });

  it("throws `PieceSourceChangedError` for a pinned repoint the piece moves under while it is prepared", async () => {
    // The move lands after the pin check has read the piece and before the
    // transition's baseline reads it again: the first `await` past the read.
    webSources["/api/patterns/entered.tsx"] = versionProgram("entered-v1");
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    const pattern = getPatternIdentityRef(piece.getCell())!;
    const proved = getPieceSourceSnapshot(piece.getCell())!.revisionId;
    const runner = runtime.runner;
    const pointerFor = runner.sessionPatternPointerFor.bind(runner);
    let moved = false;
    runner.sessionPatternPointerFor = (cell) => {
      if (!moved) {
        moved = true;
        queueMicrotask(() => {
          const tx = runtime.edit();
          setPatternSource(piece.getCell(), tx, "system:pattern.tsx");
          tx.commit();
        });
      }
      return pointerFor(cell);
    };

    try {
      await expect(
        piece.changeSource(
          { kind: "repoint", url: "system:entered.tsx" },
          { expectedPattern: pattern, expectedRevision: proved },
        ),
      ).rejects.toThrow(PieceSourceChangedError);
    } finally {
      runner.sessionPatternPointerFor = pointerFor;
    }

    expect(moved).toBe(true);
    expect(getPatternSource(piece.getCell())).toBe("system:pattern.tsx");
    expect(await piece.result.get(["version"])).toBe("v1");
  });

  it("points a piece at a fabric piece it has never followed", async () => {
    const source = await pieces.create(versionProgram("source-v1"), {
      input: {},
    });
    const target = await pieces.create(versionProgram("target-v1"), {
      input: {},
    });
    const url = `cf:/${pieces.getSpace()}/${source.id}`;

    expect(
      await target.changeSource({ kind: "repoint", url }),
    ).toEqual({ status: "applied" });

    expect(getPatternSource(target.getCell())).toBe(url);
    expect(await target.result.get(["version"])).toBe("source-v1");
  });

  it("drops a recorded outcome when a transition supersedes it", async () => {
    const origin = "system:superseded.tsx";
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);
    const { error } = await runtime.editWithRetry((tx) => {
      setPieceReconciliation(piece.getCell(), tx, {
        outcome: "refused",
        at: Date.now(),
        origin,
        reason: "incompatible-schema",
      });
    });
    expect(error).toBeUndefined();
    expect(getPieceReconciliation(piece.getCell())).toBeDefined();

    expect(await piece.changeSource({ kind: "detach" })).toEqual({
      status: "applied",
    });

    // The recorded outcome describes a relationship the piece has left.
    expect(getPieceReconciliation(piece.getCell())).toBeUndefined();
  });

  it("adopts what the active origin offers now, keeping the origin", async () => {
    const origin = "system:adopted.tsx";
    webSources["/api/patterns/adopted.tsx"] = versionProgram("origin-v1");
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);

    expect(await piece.changeSource({ kind: "adopt" })).toEqual({
      status: "applied",
    });

    expect(getPatternSource(piece.getCell())).toBe(origin);
    expect(await piece.result.get(["version"])).toBe("origin-v1");
    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.at(-1)).toMatchObject({ operation: "origin-update" });
    expect(state.history.at(-1)?.origin?.recorded).toBe(origin);
  });

  it("records an update that found the origin already current", async () => {
    const origin = "system:already-current.tsx";
    webSources["/api/patterns/already-current.tsx"] = versionProgram(
      "origin-v1",
    );
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);

    // The first ask moves the piece onto what the origin serves.
    expect(await piece.changeSource({ kind: "adopt" })).toEqual({
      status: "applied",
    });
    expect(await piece.result.get(["version"])).toBe("origin-v1");
    const before = await readPieceSourceState(runtime, piece.getCell());
    expect(before.history.at(-1)?.operation).toBe("origin-update");

    // The second finds the same source there.
    expect(await piece.changeSource({ kind: "adopt" })).toEqual({
      status: "applied",
    });

    // Nothing moved, so nothing is appended: the whole result is the piece
    // saying its origin has been asked and offers what it runs.
    const after = await readPieceSourceState(runtime, piece.getCell());
    expect(after.history).toEqual(before.history);
    expect(after.currentRevisionId).toBe(before.currentRevisionId);
    expect(getPieceReconciliation(piece.getCell())).toMatchObject({
      outcome: "followed",
      origin,
    });
  });

  it("records an update that could not reach the origin", async () => {
    const origin = "system:missing.tsx";
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);

    await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow();

    expect(await piece.result.get(["version"])).toBe("v1");
    expect(getPieceReconciliation(piece.getCell())).toMatchObject({
      outcome: "unreachable",
      origin,
    });
  });

  describe("a release time the origin confirmed for the running source", () => {
    // The reconciler orders `system:` releases by the release time it last
    // confirmed for the source a piece runs. An explicit update that adopts
    // nothing has learned nothing that moves that time back.

    async function confirm(
      piece: { getCell(): Cell<unknown> },
      origin: string,
    ) {
      const running = getPatternIdentityRef(piece.getCell())!.identity;
      const confirmed = { identity: running, releasedAt: Date.UTC(2024, 2, 5) };
      const written = await runtime.editWithRetry((tx) => {
        setPieceReconciliation(piece.getCell(), tx, {
          outcome: "followed",
          at: Date.now(),
          origin,
          confirmed,
        });
      });
      expect(written.error).toBeUndefined();
      return confirmed;
    }

    it("stays across an update that could not reach the origin", async () => {
      const origin = "system:missing-confirmed.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await stampOrigin(piece, origin);
      const confirmed = await confirm(piece, origin);

      await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow();

      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "unreachable",
        origin,
        confirmed,
      });
    });

    it("stays across an update that found the origin already current", async () => {
      const origin = "system:current-confirmed.tsx";
      webSources["/api/patterns/current-confirmed.tsx"] = versionProgram(
        "origin-v1",
      );
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await stampOrigin(piece, origin);
      expect(await piece.changeSource({ kind: "adopt" })).toEqual({
        status: "applied",
      });
      const confirmed = await confirm(piece, origin);

      expect(await piece.changeSource({ kind: "adopt" })).toEqual({
        status: "applied",
      });

      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "followed",
        origin,
        confirmed,
      });
    });
  });

  it("drops an outcome about a piece that moved while it was being reached", async () => {
    const origin = "system:moves-underneath.tsx";
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);
    // Repoint the piece from inside the fetch, so that by the time the
    // attempt concludes it describes an origin the piece no longer records.
    // Stamping rather than transitioning is what makes this test say
    // something: a transition would clear the record on its own, and then an
    // absent record would prove nothing about the guard.
    const moved = "system:moved-to.tsx";
    const original = globalThis.fetch;
    globalThis.fetch =
      (() =>
        stampOrigin(piece, moved).then(() =>
          new Response("not found", { status: 404 })
        )) as typeof globalThis.fetch;
    try {
      await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow();
    } finally {
      globalThis.fetch = original;
    }

    expect(getPatternSource(piece.getCell())).toBe(moved);
    expect(getPieceReconciliation(piece.getCell())).toBeUndefined();
  });

  it("applies the exact candidate a confirmed entered origin reviewed", async () => {
    const origin = "system:entered-changing.tsx";
    webSources["/api/patterns/entered-changing.tsx"] = incompatibleSeedProgram(
      "reviewed",
    );
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    const action = { kind: "repoint" as const, url: origin };

    const warning = await piece.changeSource(action);
    expect(warning.status).toBe("incompatible");
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }

    // The origin moves between the review and the confirmation. Consent was
    // given for what was reviewed, so that is what lands.
    webSources["/api/patterns/entered-changing.tsx"] = incompatibleSeedProgram(
      "later",
    );
    expect(
      await piece.changeSource(action, { confirmedChange: warning.prepared }),
    ).toEqual({ status: "applied" });
    expect(await piece.result.get(["version"])).toBe("reviewed");
    expect(getPatternSource(piece.getCell())).toBe(origin);
  });

  it("records an update the piece refused, and clears it on acceptance", async () => {
    const origin = "system:refused.tsx";
    webSources["/api/patterns/refused.tsx"] = incompatibleSeedProgram(
      "candidate",
    );
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);

    const refused = await piece.changeSource({ kind: "adopt" });
    expect(refused.status).toBe("incompatible");
    expect(getPieceReconciliation(piece.getCell())).toMatchObject({
      outcome: "refused",
      reason: "incompatible-schema",
      origin,
    });

    expect(
      await piece.changeSource({ kind: "adopt" }, {
        confirmedChange: refused.status === "incompatible"
          ? refused.prepared
          : undefined,
      }),
    ).toEqual({ status: "applied" });

    // The piece now runs what the origin offered, which is the fresh answer
    // and not the refusal it replaces.
    expect(await piece.result.get(["version"])).toBe("candidate");
    expect(getPieceReconciliation(piece.getCell())).toMatchObject({
      outcome: "followed",
      origin,
    });
  });

  it("keeps the origin when an incompatible candidate is adopted anyway", async () => {
    const origin = "system:incompatible-origin.tsx";
    webSources["/api/patterns/incompatible-origin.tsx"] =
      incompatibleSeedProgram(
        "candidate",
      );
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);

    const refused = await piece.changeSource({ kind: "adopt" });
    expect(refused.status).toBe("incompatible");
    expect(await piece.result.get(["version"])).toBe("v1");
    expect(getPatternSource(piece.getCell())).toBe(origin);

    expect(
      await piece.changeSource({ kind: "adopt" }, {
        confirmedChange: refused.status === "incompatible"
          ? refused.prepared
          : undefined,
      }),
    ).toEqual({ status: "applied" });

    // An accepted refusal is the owner choosing to go on following the
    // origin, which is what separates it from a manual replacement.
    expect(getPatternSource(piece.getCell())).toBe(origin);
    expect(await piece.result.get(["version"])).toBe("candidate");
    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.at(-1)).toMatchObject({ operation: "origin-update" });
  });

  it("rejects a source action if its pattern identity disappears while loading", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    const cell = piece.getCell();
    const loadPattern = runtime.patternManager.loadPatternByIdentity.bind(
      runtime.patternManager,
    );
    let cleared = false;
    runtime.patternManager.loadPatternByIdentity = async (
      identity,
      symbol,
      space,
    ) => {
      const pattern = await loadPattern(identity, symbol, space);
      if (!cleared) {
        cleared = true;
        const tx = runtime.edit();
        cell.withTx(tx).setMetaRaw(
          "patternIdentity",
          undefined,
          rawMetaWriteAuthorization,
        );
        await tx.commit().settled;
      }
      return pattern;
    };

    try {
      await expect(
        piece.changeSource({ kind: "detach" }),
      ).rejects.toThrow("piece missing source state");
    } finally {
      runtime.patternManager.loadPatternByIdentity = loadPattern;
    }
  });

  it("rejects an edit if its pattern identity disappears while loading", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    const cell = piece.getCell();
    const loadPattern = runtime.patternManager.loadPatternByIdentity.bind(
      runtime.patternManager,
    );
    let cleared = false;
    runtime.patternManager.loadPatternByIdentity = async (
      identity,
      symbol,
      space,
    ) => {
      const pattern = await loadPattern(identity, symbol, space);
      if (!cleared) {
        cleared = true;
        const tx = runtime.edit();
        cell.withTx(tx).setMetaRaw(
          "patternIdentity",
          undefined,
          rawMetaWriteAuthorization,
        );
        await tx.commit().settled;
      }
      return pattern;
    };

    try {
      await expect(
        piece.setPattern(versionProgram("candidate")),
      ).rejects.toThrow("piece missing source state");
    } finally {
      runtime.patternManager.loadPatternByIdentity = loadPattern;
    }
  });

  it("does not accept compatibility confirmation for detach", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, "system:current.tsx");
    const expected = getPieceSourceSnapshot(piece.getCell())!;
    const action = { kind: "detach" } as const;

    await expect(
      piece.changeSource(action, {
        confirmedChange: {
          action,
          expected,
          candidate: expected.pattern,
          origin: null,
          operation: "detach",
          baseline: { kind: "retain", revisionId: "unused" },
          review: { argumentEvidence: "unused", issues: {} },
        },
      }),
    ).rejects.toThrow("detach does not use compatibility confirmation");
  });

  it("surfaces a detach transaction failure without changing source state", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    const origin = "system:current.tsx";
    await stampOrigin(piece, origin);
    const editWithRetry = runtime.editWithRetry;
    runtime.editWithRetry = (() =>
      Promise.resolve({
        ok: false,
        error: "source commit rejected",
      })) as unknown as typeof runtime.editWithRetry;

    let reason: unknown;
    try {
      await piece.changeSource({ kind: "detach" });
    } catch (error) {
      reason = error;
    } finally {
      runtime.editWithRetry = editWithRetry;
    }

    expect(reason).toBe("source commit rejected");
    expect(getPatternSource(piece.getCell())).toBe(origin);
  });

  it("preserves the commit error when source history becomes unreadable", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, "system:current.tsx");
    const cell = piece.getCell();
    const editWithRetry = runtime.editWithRetry;
    runtime.editWithRetry = (async () => {
      const tx = runtime.edit();
      cell.withTx(tx).setMetaRaw(
        "pieceSourceHistory",
        "invalid",
        rawMetaWriteAuthorization,
      );
      await tx.commit().settled;
      return {
        ok: false,
        error: new Error("source commit rejected"),
      };
    }) as unknown as typeof runtime.editWithRetry;

    try {
      await expect(
        piece.changeSource({ kind: "detach" }),
      ).rejects.toThrow("source commit rejected");
    } finally {
      runtime.editWithRetry = editWithRetry;
    }
  });

  it("applies a compiled nullable literal widening while retaining its stored argument", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { pattern } from "commonfabric";
          export default pattern<{ state: ${stateType} }, { active: boolean }>(
            ({ state }) => ({ active: state !== null }),
          );
        `,
      }],
    });
    for (
      const [stateType, value] of [
        ["null", null],
        ['"open" | null', null],
        ['"open" | null', "open"],
      ] as const
    ) {
      const previous = program(stateType);
      const piece = await pieces.create(previous, { input: { state: value } });
      await piece.setPattern(program('"open" | "closed" | null'));
      expect(await piece.input.get(["state"])).toBe(value);
      expect(await piece.result.get(["active"])).toBe(value !== null);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(previous)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("applies compiled boolean argument widening while retaining both stored values", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { pattern } from "commonfabric";
          export default pattern<{ state: ${stateType} }, { active: boolean }>(
            ({ state }) => ({ active: state === true }),
          );
        `,
      }],
    });
    const narrower = program("boolean");
    const wider = program('boolean | "auto"');
    for (const value of [false, true]) {
      const piece = await pieces.create(narrower, { input: { state: value } });
      await piece.setPattern(wider);
      expect(await piece.input.get(["state"])).toBe(value);
      expect(await piece.result.get(["active"])).toBe(value);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(narrower)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("applies compiled boolean result narrowing and refuses its reverse", async () => {
    const program = (stateType: string, value: boolean): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { pattern } from "commonfabric";
          export default pattern<{ seed: number }, { state: ${stateType} }>(
            () => ({ state: ${value} }),
          );
        `,
      }],
    });
    for (const value of [false, true]) {
      const wider = program('boolean | "auto"', value);
      const piece = await pieces.create(wider, { input: { seed: 42 } });
      await piece.setPattern(program("boolean", value));
      expect(await piece.input.get(["seed"])).toBe(42);
      expect(await piece.result.get(["state"])).toBe(value);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(wider)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("applies compiled boolean anyOf argument widening while retaining both stored values", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { type Cell, pattern } from "commonfabric";
          export default pattern<{ state: ${stateType} }, { active: boolean }>(
            () => ({ active: true }),
          );
        `,
      }],
    });
    const narrower = program("Cell<boolean> | number");
    const wider = program('Cell<boolean | "auto"> | number');
    for (const source of [narrower, wider]) {
      const compiled = await runtime.patternManager.compilePattern(source, {
        space: pieces.getSpace(),
      });
      expect(compiled.argumentSchema).toMatchObject({
        properties: { state: { anyOf: expect.any(Array) } },
      });
    }
    for (const value of [false, true]) {
      const piece = await pieces.create(narrower, { input: { state: value } });
      await piece.setPattern(wider);
      expect(await piece.input.get(["state"])).toBe(value);
      expect(await piece.result.get(["active"])).toBe(true);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(narrower)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("applies compiled boolean anyOf result narrowing and refuses its reverse", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { type Cell, pattern } from "commonfabric";
          export default pattern<{ flag: Cell<boolean> }, { state: ${stateType} }>(
            ({ flag }) => ({ state: flag }),
          );
        `,
      }],
    });
    const narrower = program("Cell<boolean> | number");
    const wider = program('Cell<boolean | "auto"> | number');
    for (const source of [narrower, wider]) {
      const compiled = await runtime.patternManager.compilePattern(source, {
        space: pieces.getSpace(),
      });
      expect(compiled.resultSchema).toMatchObject({
        properties: { state: { anyOf: expect.any(Array) } },
      });
    }
    // The result flows a boolean through the narrowed branch itself, so each
    // stored value witnesses the narrowing rather than the untouched number
    // branch.
    for (const value of [false, true]) {
      const piece = await pieces.create(wider, { input: { flag: value } });
      await piece.setPattern(narrower);
      expect(await piece.input.get(["flag"])).toBe(value);
      expect(await piece.result.get(["state"])).toBe(value);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(wider)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("applies compiled boolean widening that retains its default", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { type Default, pattern } from "commonfabric";
          export default pattern<{ state?: ${stateType} }, { active: boolean }>(
            ({ state }) => ({ active: state === true }),
          );
        `,
      }],
    });
    const narrower = program("Default<boolean, false>");
    const wider = program('Default<boolean | "auto", false>');
    for (const value of [false, true]) {
      const piece = await pieces.create(narrower, { input: { state: value } });
      await piece.setPattern(wider);
      expect(await piece.input.get(["state"])).toBe(value);
      expect(await piece.result.get(["active"])).toBe(value);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(narrower)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
    // A widening that also moves the default stays refused.
    const piece = await pieces.create(narrower, { input: { state: true } });
    await expect(piece.setPattern(program('Default<boolean | "auto", "auto">')))
      .rejects.toThrow("Pattern schemas are not backward compatible");
  });

  it("applies a compiled union widening that retains a mixed-enum cell branch", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { type Cell, pattern } from "commonfabric";
          export default pattern<{ state?: ${stateType} }, { active: boolean }>(
            ({ state }) => ({ active: state !== undefined }),
          );
        `,
      }],
    });
    const previous = program('Cell<"open" | "closed" | null> | number');
    for (
      const wider of [
        'Cell<"open" | "closed" | "archived" | null> | number',
        'Cell<"open" | "closed" | null> | number | boolean',
      ]
    ) {
      const piece = await pieces.create(previous, { input: { state: 42 } });
      await piece.setPattern(program(wider));
      expect(await piece.input.get(["state"])).toBe(42);
      expect(await piece.result.get(["active"])).toBe(true);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(previous)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("applies argument widening through a nested union retaining its default", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { type Cell, type Default, pattern } from "commonfabric";
          export default pattern<{ state?: ${stateType} }, { active: boolean }>(
            ({ state }) => ({ active: state !== undefined }),
          );
        `,
      }],
    });
    const narrower = program(
      'Cell<Default<"open" | "closed" | null, "open"> | number> | string',
    );
    for (
      const stateType of [
        'Cell<Default<"open" | "closed" | null, "open"> | number> | string | boolean',
        'Cell<Default<"open" | "closed" | "archived" | null, "open"> | number> | string',
      ]
    ) {
      const piece = await pieces.create(narrower, {
        input: { state: "ready" },
      });
      await piece.setPattern(program(stateType));
      expect(await piece.input.get(["state"])).toBe("ready");
      expect(await piece.result.get(["active"])).toBe(true);
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(narrower)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("applies result narrowing through a nested union retaining its default", async () => {
    const program = (stateType: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: `
          import { type Cell, type Default, pattern } from "commonfabric";
          export default pattern<{ seed: number }, { state: ${stateType} }>(
            () => ({ state: "ready" }),
          );
        `,
      }],
    });
    const narrower = program(
      'Cell<Default<"open" | "closed" | null, "open"> | number> | string',
    );
    for (
      const stateType of [
        'Cell<Default<"open" | "closed" | null, "open"> | number> | string | boolean',
        'Cell<Default<"open" | "closed" | "archived" | null, "open"> | number> | string',
      ]
    ) {
      const wider = program(stateType);
      const piece = await pieces.create(wider, { input: { seed: 42 } });
      await piece.setPattern(narrower);
      expect(await piece.input.get(["seed"])).toBe(42);
      expect(await piece.result.get(["state"])).toBe("ready");
      const state = await readPieceSourceState(runtime, piece.getCell());
      expect(state.history.at(-1)?.operation).toBe("edit");
      await expect(piece.setPattern(wider)).rejects.toThrow(
        "Pattern schemas are not backward compatible",
      );
    }
  });

  it("rejects an edit when recorded source is unavailable", async () => {
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    const before = await readPieceSourceState(runtime, piece.getCell());
    const originalLookup = runtime.patternManager
      .getPatternSourceProgramByIdentity;
    runtime.patternManager.getPatternSourceProgramByIdentity = () =>
      Promise.resolve(undefined);

    try {
      await expect(piece.setPattern(versionProgram("candidate"))).rejects
        .toThrow("the piece's current source is not available");
    } finally {
      runtime.patternManager.getPatternSourceProgramByIdentity = originalLookup;
    }

    const after = await readPieceSourceState(runtime, piece.getCell());
    expect(after.pattern).toEqual(before.pattern);
    expect(after.currentRevisionId).toBe(before.currentRevisionId);
    expect(after.history).toEqual(before.history);
    expect(await piece.result.get(["version"])).toBe("current");
  });

  it("rejects a different pattern at an existing creation identity", async () => {
    const firstPattern = await runtime.patternManager.compilePattern(
      versionProgram("first"),
      { space: pieces.getSpace() },
    );
    const secondPattern = await runtime.patternManager.compilePattern(
      versionProgram("second"),
      { space: pieces.getSpace() },
    );
    const cause = "piece-creation-collision-" + crypto.randomUUID();
    const piece = await pieces.setupPersistent(firstPattern, {}, cause);
    const firstRef = getPatternIdentityRef(piece);

    await expect(
      pieces.setupPersistent(secondPattern, {}, cause),
    ).rejects.toThrow("piece already exists with a different pattern");

    await piece.sync();
    expect(getPatternIdentityRef(piece)).toEqual(firstRef);
    expect(
      (await readPieceSourceState(runtime, piece)).history.map((revision) =>
        revision.pattern
      ),
    ).toEqual([firstRef]);
  });

  it("allows only one pattern to win a concurrent creation identity", async () => {
    const firstPattern = await runtime.patternManager.compilePattern(
      versionProgram("first"),
      { space: pieces.getSpace() },
    );
    const secondPattern = await runtime.patternManager.compilePattern(
      versionProgram("second"),
      { space: pieces.getSpace() },
    );
    const cause = "concurrent-piece-creation-" + crypto.randomUUID();

    const results = await Promise.allSettled([
      pieces.setupPersistent(firstPattern, {}, cause),
      pieces.setupPersistent(secondPattern, {}, cause),
    ]);
    const fulfilled = results.filter((result) => result.status === "fulfilled");
    const rejected = results.filter((result) => result.status === "rejected");
    expect(fulfilled).toHaveLength(1);
    expect(rejected).toHaveLength(1);
    expect(String((rejected[0] as PromiseRejectedResult).reason)).toContain(
      "piece already exists with a different pattern",
    );

    const piece = (fulfilled[0] as PromiseFulfilledResult<
      Awaited<ReturnType<typeof pieces.setupPersistent>>
    >).value;
    await piece.sync();
    const current = getPatternIdentityRef(piece);
    const history = (await readPieceSourceState(runtime, piece)).history;
    expect(history).toHaveLength(1);
    expect(history[0].pattern).toEqual(current);
  });

  it("validates initialized history when the same creation identity is reused", async () => {
    const pattern = await runtime.patternManager.compilePattern(
      versionProgram("first"),
      { space: pieces.getSpace() },
    );
    const cause = "reused-piece-creation-" + crypto.randomUUID();
    const first = await pieces.setupPersistent(pattern, {}, cause);
    const second = await pieces.setupPersistent(pattern, {}, cause);
    expect(second.entityId).toEqual(first.entityId);

    const tx = runtime.edit();
    first.withTx(tx).setMetaRaw(
      "patternIdentity",
      undefined,
      rawMetaWriteAuthorization,
    );
    await tx.commit().settled;
    await expect(
      pieces.setupPersistent(pattern, {}, cause),
    ).rejects.toThrow(
      "piece source history exists without a pattern identity",
    );
  });

  it("detaches, restores exact source, and follows its origin again", async () => {
    const origin = "system:pattern.tsx";
    webSources["/api/patterns/pattern.tsx"] = versionProgram("web-v3");
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, origin);
    const originalRef = getPatternIdentityRef(piece.getCell())!;

    expect(await piece.changeSource({ kind: "detach" })).toEqual({
      status: "applied",
    });
    expect(getPatternSource(piece.getCell())).toBeUndefined();
    expect(getPatternIdentityRef(piece.getCell())).toEqual(originalRef);
    expect(await piece.result.get(["version"])).toBe("v1");

    let state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.map((revision) => revision.operation)).toEqual([
      "create",
      "baseline",
      "detach",
    ]);
    const originalRevision = state.history.find((revision) =>
      revision.origin?.recorded === origin
    )!;
    expect(originalRevision.operation).toBe("baseline");
    const originalRevisionId = originalRevision.revisionId;

    await piece.setPattern(versionProgram("v2"));
    expect(await piece.result.get(["version"])).toBe("v2");
    state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.at(-1)?.operation).toBe("edit");

    expect(
      await piece.changeSource({
        kind: "restore",
        revisionId: originalRevisionId,
      }),
    ).toEqual({ status: "applied" });
    expect(getPatternSource(piece.getCell())).toBeUndefined();
    expect(getPatternIdentityRef(piece.getCell())).toEqual(originalRef);
    expect(await piece.result.get(["version"])).toBe("v1");
    state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.at(-1)).toMatchObject({
      operation: "revert",
      selectedRevisionId: originalRevisionId,
    });

    expect(
      await piece.changeSource({
        kind: "follow",
        revisionId: originalRevisionId,
      }),
    ).toEqual({ status: "applied" });
    expect(getPatternSource(piece.getCell())).toBe(origin);
    expect(await piece.result.get(["version"])).toBe("web-v3");
    state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.at(-1)).toMatchObject({
      operation: "repoint",
      selectedRevisionId: originalRevisionId,
    });
  });

  it("freezes a legacy relative origin before recording source history", async () => {
    const origin = "/api/patterns/system/example.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);

    expect(await piece.changeSource({ kind: "detach" })).toEqual({
      status: "applied",
    });

    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(
      state.history.find((revision) => revision.operation === "baseline")
        ?.origin,
    ).toEqual({
      url: "http://toolshed.test/api/patterns/system/example.tsx",
      kind: "system",
      recorded: origin,
    });
  });

  it("follows the latest source of a mutable fabric piece", async () => {
    const source = await pieces.create(versionProgram("source-v1"), {
      input: {},
    });
    const target = await pieces.create(versionProgram("target-v1"), {
      input: {},
    });
    const origin = `cf:/${pieces.getSpace()}/${source.id}`;
    await stampOrigin(target, origin);
    await target.changeSource({ kind: "detach" });
    const detachedState = await readPieceSourceState(
      runtime,
      target.getCell(),
    );
    const followedRevisionId =
      detachedState.history.find((revision) =>
        (revision.origin?.recorded ?? revision.origin?.url) === origin
      )!
        .revisionId;

    await source.setPattern(versionProgram("source-v2"));
    expect(await source.result.get(["version"])).toBe("source-v2");

    expect(
      await target.changeSource({
        kind: "follow",
        revisionId: followedRevisionId,
      }),
    ).toEqual({ status: "applied" });
    expect(getPatternSource(target.getCell())).toBe(origin);
    expect(await target.result.get(["version"])).toBe("source-v2");
  });

  it("returns an incompatibility warning without changing lifecycle state", async () => {
    const origin = "system:incompatible.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const before = await readPieceSourceState(runtime, piece.getCell());
    webSources["/api/patterns/incompatible.tsx"] = incompatibleSeedProgram(
      "candidate",
    );

    const result = await piece.changeSource({
      kind: "follow",
      revisionId: before.history.find((revision) =>
        (revision.origin?.recorded ?? revision.origin?.url) === origin
      )!.revisionId,
    });

    expect(result.status).toBe("incompatible");
    expect(getPatternSource(piece.getCell())).toBeUndefined();
    expect(await piece.result.get(["version"])).toBe("current");
    const after = await readPieceSourceState(runtime, piece.getCell());
    expect(after.pattern).toEqual(before.pattern);
    expect(after.currentRevisionId).toBe(before.currentRevisionId);
    expect(after.history).toEqual(before.history);
  });

  describe("a candidate from the `system:` origin the piece took its source from", () => {
    // The release gate proves each release of a pattern's default export
    // against the contracts its earlier releases recorded, so a later release
    // is reviewed without comparing schemas. Every other step keeps the
    // comparison, and every step keeps the checks of the piece's own data.

    const earlier = "2026-10-16T10:00:00Z";
    const later = "2026-10-16T11:00:00Z";
    const latest = "2026-10-16T12:00:00Z";

    // Points `piece` at `origin`, served at `route` as `program` released at
    // `releasedAt`, or with no stated release time when it is undefined.
    async function repointTo(
      piece: PieceController,
      origin: string,
      route: string,
      program: RuntimeProgram,
      releasedAt: string | undefined,
    ): Promise<void> {
      await offer(route, program, releasedAt);
      expect(await piece.changeSource({ kind: "repoint", url: origin }))
        .toEqual({ status: "applied" });
    }

    // Serves `program` at `route` and advertises the identity it compiles to
    // there, released at `releasedAt`, or with no stated release time when it
    // is undefined.
    async function offer(
      route: string,
      program: RuntimeProgram,
      releasedAt: string | undefined,
    ): Promise<void> {
      const entry = program.files.find((file) => file.name === program.main)!;
      const served = await runtime.patternManager.compilePattern(
        { main: route, files: [{ name: route, contents: entry.contents }] },
        { space: pieces.getSpace(), persist: false },
      );
      webSources[route] = program;
      webIdentities[route] = runtime.patternManager.getArtifactEntryRef(
        served,
      )!.identity;
      if (releasedAt === undefined) delete webReleases[route];
      else webReleases[route] = releasedAt;
    }

    // The revision that last pointed `piece` at the export `symbol`.
    function repointedTo(piece: PieceController, symbol: string): string {
      return getPieceSourceRevisions(piece.getCell()).findLast((revision) =>
        revision.operation === "repoint" && revision.pattern.symbol === symbol
      )!.revisionId;
    }

    it("is applied over a schema change released later, and records its release time", async () => {
      const origin = "system:gated.tsx";
      const route = "/api/patterns/gated.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await piece.changeSource({ kind: "detach" });
      await offer(route, incompatibleSeedProgram("candidate"), later);

      expect(await piece.changeSource({ kind: "repoint", url: origin }))
        .toEqual({ status: "applied" });

      expect(await piece.result.get(["version"])).toBe("candidate");
      expect(getPieceSourceRevisions(piece.getCell()).at(-1)?.releasedAt)
        .toBe(Date.parse(later));
    });

    it("is applied over a schema change the active origin offers in a later release", async () => {
      const origin = "system:gated-active.tsx";
      const route = "/api/patterns/gated-active.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, incompatibleSeedProgram("candidate"), later);

      expect(await piece.changeSource({ kind: "adopt" })).toEqual({
        status: "applied",
      });

      expect(await piece.result.get(["version"])).toBe("candidate");
      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "followed",
        origin,
      });
    });

    it("is applied over a schema change when the source was taken from the origin's rooted patterns-route path", async () => {
      const route = "/api/patterns/gated-rooted-from.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        route,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await piece.changeSource({ kind: "detach" });
      await offer(route, incompatibleSeedProgram("candidate"), later);

      expect(
        await piece.changeSource({
          kind: "repoint",
          url: "system:gated-rooted-from.tsx",
        }),
      ).toEqual({ status: "applied" });
    });

    it("is applied over a schema change when the origin is written as its rooted patterns-route path", async () => {
      const route = "/api/patterns/gated-rooted-to.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        "system:gated-rooted-to.tsx",
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await piece.changeSource({ kind: "detach" });
      await offer(route, incompatibleSeedProgram("candidate"), later);

      expect(await piece.changeSource({ kind: "repoint", url: route }))
        .toEqual({ status: "applied" });
    });

    it("returns an incompatibility warning for a release earlier than the running source's", async () => {
      const origin = "system:gated-earlier.tsx";
      const route = "/api/patterns/gated-earlier.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(piece, origin, route, versionProgram("origin-v1"), later);
      await offer(route, incompatibleSeedProgram("candidate"), earlier);

      const result = await piece.changeSource({ kind: "adopt" });

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("origin-v1");
    });

    it("returns an incompatibility warning for a release earlier than one a reconciliation confirmed for the running source", async () => {
      const origin = "system:gated-confirmed.tsx";
      const route = "/api/patterns/gated-confirmed.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      const written = await runtime.editWithRetry((tx) => {
        setPieceReconciliation(piece.getCell(), tx, {
          outcome: "followed",
          at: Date.now(),
          origin,
          confirmed: {
            identity: getPatternIdentityRef(piece.getCell())!.identity,
            releasedAt: Date.parse(latest),
          },
        });
      });
      expect(written.error).toBeUndefined();
      await offer(route, incompatibleSeedProgram("candidate"), later);

      const result = await piece.changeSource({ kind: "adopt" });

      expect(result.status).toBe("incompatible");
    });

    it("returns an incompatibility warning for a release earlier than one confirmed before the piece was detached", async () => {
      const origin = "system:gated-detached-confirmed.tsx";
      const route = "/api/patterns/gated-detached-confirmed.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, versionProgram("origin-v1"), latest);
      expect(await piece.changeSource({ kind: "adopt" })).toEqual({
        status: "applied",
      });
      await piece.changeSource({ kind: "detach" });
      expect(getPieceSourceRevisions(piece.getCell()).at(-1)).toMatchObject({
        operation: "detach",
        releasedAt: Date.parse(latest),
      });
      await offer(route, incompatibleSeedProgram("candidate"), later);

      const result = await piece.changeSource({ kind: "repoint", url: origin });

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("origin-v1");
    });

    it("returns an incompatibility warning when the running source is confirmed at a later release while the update is set up", async () => {
      const origin = "system:gated-overtaken.tsx";
      const route = "/api/patterns/gated-overtaken.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, incompatibleSeedProgram("candidate"), later);
      const running = getPatternIdentityRef(piece.getCell())!.identity;
      const mutablePieces = pieces as unknown as {
        runPatternUpdate: typeof pieces.runPatternUpdate;
      };
      const runPatternUpdate = pieces.runPatternUpdate.bind(pieces);
      mutablePieces.runPatternUpdate = async (...args) => {
        const written = await runtime.editWithRetry((tx) => {
          setPieceReconciliation(piece.getCell(), tx, {
            outcome: "followed",
            at: Date.now(),
            origin,
            confirmed: { identity: running, releasedAt: Date.parse(latest) },
          });
        });
        expect(written.error).toBeUndefined();
        return await runPatternUpdate(...args);
      };
      let result: Awaited<ReturnType<typeof piece.changeSource>>;
      try {
        result = await piece.changeSource({ kind: "adopt" });
      } finally {
        mutablePieces.runPatternUpdate = runPatternUpdate;
      }

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("origin-v1");
      expect(
        await piece.changeSource({ kind: "adopt" }, {
          confirmedChange: result.status === "incompatible"
            ? result.prepared
            : undefined,
        }),
      ).toEqual({ status: "applied" });
      expect(await piece.result.get(["version"])).toBe("candidate");
    });

    it("returns an incompatibility warning when the running source came from another `system:` origin", async () => {
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        "system:gated-first.tsx",
        "/api/patterns/gated-first.tsx",
        versionProgram("first-v1"),
        earlier,
      );
      await piece.changeSource({ kind: "detach" });
      await offer(
        "/api/patterns/gated-second.tsx",
        incompatibleSeedProgram("candidate"),
        later,
      );

      const result = await piece.changeSource({
        kind: "repoint",
        url: "system:gated-second.tsx",
      });

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("first-v1");
    });

    it("returns an incompatibility warning when a supplied origin was claimed over source from another origin", async () => {
      const second = "system:gated-claimed.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        "system:gated-claimed-from.tsx",
        "/api/patterns/gated-claimed-from.tsx",
        versionProgram("first-v1"),
        earlier,
      );
      await piece.changeSource({ kind: "detach" });
      await runtime.sourceReconciler.open(piece.getCell(), second);
      expect(getPieceSourceRevisions(piece.getCell()).at(-1)).toMatchObject({
        operation: "follow",
        origin: second,
      });
      await offer(
        "/api/patterns/gated-claimed.tsx",
        incompatibleSeedProgram("candidate"),
        later,
      );

      const result = await piece.changeSource({ kind: "repoint", url: second });

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("first-v1");
    });

    it("applies a confirmed incompatibility once the step has become a later release", async () => {
      const origin = "system:gated-became.tsx";
      const route = "/api/patterns/gated-became.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        undefined,
      );
      await offer(route, incompatibleSeedProgram("candidate"), later);
      const warning = await piece.changeSource({ kind: "adopt" });
      expect(warning.status).toBe("incompatible");
      const written = await runtime.editWithRetry((tx) => {
        setPieceReconciliation(piece.getCell(), tx, {
          outcome: "followed",
          at: Date.now(),
          origin,
          confirmed: {
            identity: getPatternIdentityRef(piece.getCell())!.identity,
            releasedAt: Date.parse(earlier),
          },
        });
      });
      expect(written.error).toBeUndefined();

      expect(
        await piece.changeSource({ kind: "adopt" }, {
          confirmedChange: warning.status === "incompatible"
            ? warning.prepared
            : undefined,
        }),
      ).toEqual({ status: "applied" });

      expect(await piece.result.get(["version"])).toBe("candidate");
    });

    it("applies a confirmed incompatibility the step raised as a later release", async () => {
      const origin = "system:gated-linked.tsx";
      const route = "/api/patterns/gated-linked.tsx";
      const source = await pieces.create(unionValueProgram(), { input: {} });
      const piece = await pieces.create(optionalModeProgram(1), {
        input: { value: 4 },
      });
      await repointTo(piece, origin, route, optionalModeProgram(1), earlier);
      await seedLegacyModeLink(
        piece,
        (await source.result.getCell()).key("value"),
      );
      await offer(route, incompatibleOptionalModeProgram(), later);
      const warning = await piece.changeSource({ kind: "adopt" });
      expect(warning.status).toBe("incompatible");
      if (warning.status !== "incompatible") {
        throw new Error("expected an incompatibility warning");
      }
      expect(warning.prepared.review?.issues.schema).toBeUndefined();
      expect(warning.prepared.review?.issues.retainedLinks).toBeDefined();

      expect(
        await piece.changeSource({ kind: "adopt" }, {
          confirmedChange: warning.prepared,
        }),
      ).toEqual({ status: "applied" });

      expect(await piece.result.get(["value"])).toBe("changed");
    });

    it("returns an incompatibility warning for a release with no stated time", async () => {
      const origin = "system:gated-untimed.tsx";
      const route = "/api/patterns/gated-untimed.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, incompatibleSeedProgram("candidate"), undefined);

      const result = await piece.changeSource({ kind: "adopt" });

      expect(result.status).toBe("incompatible");
    });

    it("returns an incompatibility warning when the origin states its release time beside another identity", async () => {
      const origin = "system:gated-other-identity.tsx";
      const route = "/api/patterns/gated-other-identity.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, incompatibleSeedProgram("candidate"), later);
      webIdentities[route] = "an-identity-the-candidate-does-not-have";

      const result = await piece.changeSource({ kind: "adopt" });

      expect(result.status).toBe("incompatible");
    });

    it("records the release time the origin states for the running source as confirmed", async () => {
      const origin = "system:gated-reoffered.tsx";
      const route = "/api/patterns/gated-reoffered.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, versionProgram("origin-v1"), later);

      expect(await piece.changeSource({ kind: "adopt" })).toEqual({
        status: "applied",
      });

      expect(getPieceReconciliation(piece.getCell())?.confirmed).toEqual({
        identity: getPatternIdentityRef(piece.getCell())!.identity,
        releasedAt: Date.parse(later),
      });
    });

    it("returns an incompatibility warning when the running source records no release time", async () => {
      const origin = "system:gated-untimed-running.tsx";
      const route = "/api/patterns/gated-untimed-running.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        undefined,
      );
      await offer(route, incompatibleSeedProgram("candidate"), later);

      const result = await piece.changeSource({ kind: "adopt" });

      expect(result.status).toBe("incompatible");
    });

    it("returns an incompatibility warning for a piece with no source log that runs the origin's file", async () => {
      const route = "/api/patterns/gated-made.tsx";
      const piece = await pieces.create(routedVersionProgram(route, "v1"), {
        input: {},
      });
      await clearSourceLog(piece);
      await offer(route, incompatibleSeedProgram("candidate"), later);

      const result = await piece.changeSource({
        kind: "repoint",
        url: "system:gated-made.tsx",
      });

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("v1");
    });

    it("returns an incompatibility warning when the piece runs an export other than the default", async () => {
      const origin = "system:gated-from-other.tsx";
      const route = "/api/patterns/gated-from-other.tsx";
      const piece = await pieces.create(
        twoExportProgram({ default: "string", other: "string" }, "v1"),
        { input: {} },
      );
      await repointTo(
        piece,
        origin,
        route,
        twoExportProgram({ default: "string", other: "string" }, "origin-v1"),
        earlier,
      );
      const defaultRevision = repointedTo(piece, "default");
      await piece.setPattern(
        twoExportProgram({ default: "string", other: "string" }, "v2", "other"),
      );
      await repointTo(
        piece,
        origin,
        route,
        twoExportProgram({ default: "number", other: "string" }, "origin-v2"),
        later,
      );
      await offer(
        route,
        twoExportProgram({ default: "number", other: "string" }, "origin-v3"),
        latest,
      );

      const result = await piece.changeSource({
        kind: "follow",
        revisionId: defaultRevision,
      });

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("other-origin-v2");
    });

    it("returns an incompatibility warning when the candidate is an export other than the default", async () => {
      const origin = "system:gated-to-other.tsx";
      const route = "/api/patterns/gated-to-other.tsx";
      const piece = await pieces.create(
        twoExportProgram({ default: "string", other: "string" }, "v1", "other"),
        { input: {} },
      );
      await repointTo(
        piece,
        origin,
        route,
        twoExportProgram({ default: "string", other: "string" }, "origin-v1"),
        earlier,
      );
      const otherRevision = repointedTo(piece, "other");
      await piece.setPattern(
        twoExportProgram({ default: "string", other: "string" }, "v2"),
      );
      await repointTo(
        piece,
        origin,
        route,
        twoExportProgram({ default: "string", other: "number" }, "origin-v2"),
        later,
      );
      await offer(
        route,
        twoExportProgram({ default: "string", other: "number" }, "origin-v3"),
        latest,
      );

      const result = await piece.changeSource({
        kind: "follow",
        revisionId: otherRevision,
      });

      expect(result.status).toBe("incompatible");
      expect(await piece.result.get(["version"])).toBe("default-origin-v2");
    });

    it("throws for a later release the stored argument does not satisfy", async () => {
      const origin = "system:gated-needs-argument.tsx";
      const route = "/api/patterns/gated-needs-argument.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, incompatibleProgram(), later);

      await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
        "missing required property required",
      );

      expect(await piece.result.get(["version"])).toBe("origin-v1");
      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "refused",
        reason: "argument-mismatch",
        origin,
      });
    });

    it("is refused, and recorded unapplied, when the origin's table of moved pattern keys records more moves than this runtime's", async () => {
      const origin = "system:moves-ahead.tsx";
      const route = "/api/patterns/moves-ahead.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, versionProgram("origin-v2"), later);
      webMoves[route] = String(PATTERN_KEY_MOVE_COUNT + 1);
      const detail =
        `the origin knows ${
          PATTERN_KEY_MOVE_COUNT + 1
        } pattern moves and this runtime ${PATTERN_KEY_MOVE_COUNT}; a ` +
        "runtime that knows them has to adopt its release";

      await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
        detail,
      );

      expect(await piece.result.get(["version"])).toBe("origin-v1");
      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "unapplied",
        origin,
        detail,
      });
    });

    it("is refused, and recorded unapplied, when the origin states more moves than this runtime's beside another identity, as a deploy after the candidate was fetched leaves it", async () => {
      // The table only grows from one release to the next, so the count a
      // later release states bounds the one that served the candidate.

      const origin = "system:moves-redeployed.tsx";
      const route = "/api/patterns/moves-redeployed.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, versionProgram("origin-v2"), later);
      webIdentities[route] = "an-identity-the-candidate-does-not-have";
      webMoves[route] = String(PATTERN_KEY_MOVE_COUNT + 1);
      const detail =
        `the origin knows ${
          PATTERN_KEY_MOVE_COUNT + 1
        } pattern moves and this runtime ${PATTERN_KEY_MOVE_COUNT}; a ` +
        "runtime that knows them has to adopt its release";

      await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
        detail,
      );

      expect(await piece.result.get(["version"])).toBe("origin-v1");
      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "unapplied",
        origin,
        detail,
      });
    });

    describe("whose source the origin served beside more moves than this runtime's table records", () => {
      // The count beside the program's files is the count of the release
      // that served it, which no later answer about it can lower.

      const origin = "system:moves-served.tsx";
      const route = "/api/patterns/moves-served.tsx";
      const detail =
        `the origin knows ${
          PATTERN_KEY_MOVE_COUNT + 1
        } pattern moves and this runtime ${PATTERN_KEY_MOVE_COUNT}; a ` +
        "runtime that knows them has to adopt its release";

      // A piece following `origin` at origin-v1, whose origin now serves
      // origin-v2 beside one more move than this runtime's table records.
      const servedAhead = async (): Promise<PieceController> => {
        const piece = await pieces.create(versionProgram("v1"), { input: {} });
        await repointTo(
          piece,
          origin,
          route,
          versionProgram("origin-v1"),
          earlier,
        );
        await offer(route, versionProgram("origin-v2"), later);
        webSourceMoves[route] = String(PATTERN_KEY_MOVE_COUNT + 1);
        return piece;
      };

      it("is refused, and recorded unapplied, when the origin then fails to say what it offers", async () => {
        const piece = await servedAhead();
        delete webIdentities[route];

        await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
          detail,
        );

        expect(await piece.result.get(["version"])).toBe("origin-v1");
        expect(getPieceReconciliation(piece.getCell())).toMatchObject({
          outcome: "unapplied",
          origin,
          detail,
        });
      });

      it("is refused, and recorded unapplied, when the origin then states this runtime's move count beside the identity", async () => {
        const piece = await servedAhead();
        webMoves[route] = String(PATTERN_KEY_MOVE_COUNT);

        await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
          detail,
        );

        expect(await piece.result.get(["version"])).toBe("origin-v1");
        expect(getPieceReconciliation(piece.getCell())).toMatchObject({
          outcome: "unapplied",
          origin,
          detail,
        });
      });
    });

    it("is refused, and recorded unreachable, when the origin's move count beside the source is not a count", async () => {
      const origin = "system:moves-source-unreadable.tsx";
      const route = "/api/patterns/moves-source-unreadable.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, versionProgram("origin-v2"), later);
      webSourceMoves[route] = "-1";
      const detail = 'the origin\'s pattern move count is not a count: `"-1"`';

      await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
        detail,
      );

      expect(await piece.result.get(["version"])).toBe("origin-v1");
      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "unreachable",
        origin,
        detail,
      });
    });

    it("is applied when the origin's table of moved pattern keys records as many moves as this runtime's", async () => {
      const origin = "system:moves-even.tsx";
      const route = "/api/patterns/moves-even.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, versionProgram("origin-v2"), later);
      webMoves[route] = String(PATTERN_KEY_MOVE_COUNT);

      expect(await piece.changeSource({ kind: "adopt" })).toEqual({
        status: "applied",
      });

      expect(await piece.result.get(["version"])).toBe("origin-v2");
    });

    it("is refused, and recorded unreachable, when the origin's move count is not a count", async () => {
      const origin = "system:moves-unreadable.tsx";
      const route = "/api/patterns/moves-unreadable.tsx";
      const piece = await pieces.create(versionProgram("v1"), { input: {} });
      await repointTo(
        piece,
        origin,
        route,
        versionProgram("origin-v1"),
        earlier,
      );
      await offer(route, versionProgram("origin-v2"), later);
      webMoves[route] = "-1";
      const detail = 'the origin\'s pattern move count is not a count: `"-1"`';

      await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
        detail,
      );

      expect(await piece.result.get(["version"])).toBe("origin-v1");
      expect(getPieceReconciliation(piece.getCell())).toMatchObject({
        outcome: "unreachable",
        origin,
        detail,
      });
    });
  });

  it("validates every compatibility confirmation against current state", async () => {
    const origin = "system:confirmation.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    const action = {
      kind: "follow" as const,
      revisionId: revision.revisionId,
    };
    webSources["/api/patterns/confirmation.tsx"] = incompatibleSeedProgram(
      "candidate",
    );
    const warning = await piece.changeSource(action);
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }

    await expect(
      piece.changeSource(
        { kind: "restore", revisionId: revision.revisionId },
        { confirmedChange: warning.prepared },
      ),
    ).rejects.toThrow("source changed after compatibility was checked");
    await expect(
      piece.changeSource(action, {
        confirmedChange: {
          ...warning.prepared,
          expected: { ...warning.prepared.expected, origin: "changed" },
        },
      }),
    ).rejects.toThrow("source changed after compatibility was checked");
    await expect(
      piece.changeSource(action, {
        confirmedChange: { ...warning.prepared, review: undefined },
      }),
    ).rejects.toThrow("compatibility confirmation is incomplete");

    const loadPattern = runtime.patternManager.loadPatternByIdentity.bind(
      runtime.patternManager,
    );
    runtime.patternManager.loadPatternByIdentity = (
      identity,
      symbol,
      space,
    ) =>
      identity === warning.prepared.candidate.identity
        ? Promise.resolve(undefined)
        : loadPattern(identity, symbol, space);
    try {
      await expect(
        piece.changeSource(action, {
          confirmedChange: warning.prepared,
        }),
      ).rejects.toThrow("confirmed source version is not available");
    } finally {
      runtime.patternManager.loadPatternByIdentity = loadPattern;
    }
  });

  it("rejects an exact revision whose retained source is unavailable", async () => {
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await piece.setPattern(versionProgram("v2"));
    const state = await readPieceSourceState(runtime, piece.getCell());
    const oldRevision = state.history.find((revision) =>
      revision.pattern.identity !== state.pattern?.identity
    )!;
    const getProgram = runtime.patternManager
      .getPatternSourceProgramByIdentity.bind(runtime.patternManager);
    runtime.patternManager.getPatternSourceProgramByIdentity = (
      identity,
      space,
    ) =>
      identity === oldRevision.pattern.identity
        ? Promise.resolve(undefined)
        : getProgram(identity, space);

    try {
      await expect(
        piece.changeSource({
          kind: "restore",
          revisionId: oldRevision.revisionId,
        }),
      ).rejects.toThrow(
        `source revision ${oldRevision.revisionId} is not available`,
      );
    } finally {
      runtime.patternManager.getPatternSourceProgramByIdentity = getProgram;
    }
  });

  it("rejects a compiled candidate without an entry identity", async () => {
    const origin = "system:no-entry.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/no-entry.tsx"] = versionProgram("candidate");
    const getEntryRef = runtime.patternManager.getArtifactEntryRef.bind(
      runtime.patternManager,
    );
    runtime.patternManager.getArtifactEntryRef = () => undefined;

    try {
      await expect(
        piece.changeSource({
          kind: "follow",
          revisionId: revision.revisionId,
        }),
      ).rejects.toThrow("candidate source has no pattern identity");
    } finally {
      runtime.patternManager.getArtifactEntryRef = getEntryRef;
    }
  });

  it("rejects a source that cannot use the retained argument", async () => {
    const origin = "system:required-argument.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const selected = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((revision) =>
        (revision.origin?.recorded ?? revision.origin?.url) === origin
      )!;
    const action = {
      kind: "follow" as const,
      revisionId: selected.revisionId,
    };
    webSources["/api/patterns/required-argument.tsx"] = incompatibleProgram();

    await expect(piece.changeSource(action)).rejects.toThrow(
      "missing required property required",
    );
    expect(getPatternSource(piece.getCell())).toBeUndefined();
    expect(await piece.result.get(["version"])).toBe("current");
  });

  it("records a refusal over data the new source cannot run on", async () => {
    const origin = "system:needs-argument.tsx";
    webSources["/api/patterns/needs-argument.tsx"] = incompatibleProgram();
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);

    await expect(piece.changeSource({ kind: "adopt" })).rejects.toThrow(
      "missing required property required",
    );

    // Refusing this one is a reconciliation outcome like any other. Raised
    // and not recorded, it left the piece reporting that nothing had looked.
    expect(await piece.result.get(["version"])).toBe("current");
    expect(getPatternSource(piece.getCell())).toBe(origin);
    // The classifying prefix is dropped from what the panel shows: it
    // restates the state's own name, and the part worth reading is which
    // property does not fit.
    expect(getPieceReconciliation(piece.getCell())).toMatchObject({
      outcome: "refused",
      reason: "argument-mismatch",
      origin,
      detail: "missing required property required",
    });
  });

  it("leaves an origin the piece does not follow out of its outcomes", async () => {
    const origin = "system:entered-needs-argument.tsx";
    webSources["/api/patterns/entered-needs-argument.tsx"] =
      incompatibleProgram();
    const piece = await pieces.create(versionProgram("current"), { input: {} });

    await expect(
      piece.changeSource({ kind: "repoint", url: origin }),
    ).rejects.toThrow("missing required property required");

    // Being pointed somewhere new is not a relationship the piece has, so
    // there is no outcome about it to record.
    expect(getPieceReconciliation(piece.getCell())).toBeUndefined();
    expect(getPatternSource(piece.getCell())).toBeUndefined();
  });

  it("applies the exact candidate that produced a compatibility warning", async () => {
    const origin = "system:changing.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const baseline = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((revision) =>
        (revision.origin?.recorded ?? revision.origin?.url) === origin
      )!;
    const action = {
      kind: "follow" as const,
      revisionId: baseline.revisionId,
    };

    webSources["/api/patterns/changing.tsx"] = incompatibleSeedProgram(
      "reviewed",
    );
    const warning = await piece.changeSource(action);
    expect(warning.status).toBe("incompatible");
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }

    webSources["/api/patterns/changing.tsx"] = incompatibleSeedProgram(
      "not-reviewed",
    );
    expect(
      await piece.changeSource(action, {
        confirmedChange: warning.prepared,
      }),
    ).toEqual({ status: "applied" });
    expect(await piece.result.get(["version"])).toBe("reviewed");
  });

  /** Seeds retained input authored by a client that bypassed piece projection. */
  async function seedLegacyModeLink(
    piece: PieceController,
    source: Cell<unknown>,
  ) {
    const input = await piece.input.getCell();
    const write = await runtime.editWithRetry((tx) => {
      input.withTx(tx).key("mode").setRawUntyped(source.getAsLink({
        base: input,
        includeSchema: true,
      }));
    });
    expect(write.error).toBeUndefined();
    await pieces.synced();
  }

  it("offers confirmation for a retained-link incompatibility", async () => {
    const source = await pieces.create(unionValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const sourceResult = await source.result.getCell();
    await seedLegacyModeLink(piece, sourceResult.key("value"));

    const origin = "system:linked.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const baseline = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((revision) =>
        (revision.origin?.recorded ?? revision.origin?.url) === origin
      )!;
    webSources["/api/patterns/linked.tsx"] = optionalModeProgram(2);
    const action = {
      kind: "follow" as const,
      revisionId: baseline.revisionId,
    };

    const warning = await piece.changeSource(action);
    expect(warning.status).toBe("incompatible");
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }
    expect(warning.message).toContain(
      "piece source is incompatible with retained input",
    );

    expect(
      await piece.changeSource(action, {
        confirmedChange: warning.prepared,
      }),
    ).toEqual({ status: "applied" });
    expect(await piece.result.get(["value"])).toBe(4);
  });

  it("refuses a `setPattern` whose candidate does not fit a retained link with the compatibility refusal the check reports, writing nothing", async () => {
    // `setsrc` codes its failure from `isPieceSourceCompatibilityRefusal`:
    // a refusal without the retained-input prefix would end it as
    // `outcome-unknown`, not `incompatible`.

    const source = await pieces.create(unionValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    await seedLegacyModeLink(
      piece,
      (await source.result.getCell()).key("value"),
    );
    const before = getPieceSourceSnapshot(piece.getCell());
    const revisionsBefore = getPieceSourceRevisions(piece.getCell());
    const report = await piece.checkPattern(optionalModeProgram(2));

    const failure = await piece.setPattern(optionalModeProgram(2)).then(
      () => undefined,
      (error: unknown) => error,
    );

    expect(isPieceSourceCompatibilityRefusal(failure)).toBe(true);
    expect(failure).toBeInstanceOf(Error);
    expect(report.issues.retainedLinks).toBeDefined();
    expect(failure instanceof Error ? failure.message : undefined).toBe(
      report.issues.retainedLinks,
    );
    expect(getPieceSourceSnapshot(piece.getCell())).toEqual(before);
    expect(getPieceSourceRevisions(piece.getCell())).toEqual(revisionsBefore);
  });

  it("throws a read the retained-link check fails on as raised, not as a compatibility refusal, and applies the same candidate once the read succeeds", async () => {
    // A read failure says nothing about whether the candidate fits: coded
    // `incompatible`, `setsrc`'s caller would treat a retry as refused.

    const source = await pieces.create(numberValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const producer = await source.result.getCell();
    const producerId = producer.getAsNormalizedFullLink().id;
    await seedLegacyModeLink(piece, producer.key("value"));
    const before = getPieceSourceSnapshot(piece.getCell());
    const revisionsBefore = getPieceSourceRevisions(piece.getCell());
    const readFailure = "the producer's result schema could not be read";
    const unwatch = watchMetaReads("schema", (address) => {
      if (address.id === producerId) throw new Error(readFailure);
    });

    let failure: unknown;
    try {
      failure = await piece.setPattern(optionalModeProgram(2)).then(
        () => undefined,
        (error: unknown) => error,
      );
    } finally {
      unwatch();
    }

    expect(failure).toBeInstanceOf(Error);
    expect(isPieceSourceCompatibilityRefusal(failure)).toBe(false);
    expect(failure instanceof Error ? failure.message : undefined).toContain(
      readFailure,
    );
    expect(getPieceSourceSnapshot(piece.getCell())).toEqual(before);
    expect(getPieceSourceRevisions(piece.getCell())).toEqual(revisionsBefore);
    const receipt = await piece.setPattern(optionalModeProgram(2));
    expect(getPieceSourceRevisions(piece.getCell()).at(-1)?.revisionId).toBe(
      receipt.revisionId,
    );
  });

  it("throws from `checkPattern` a read the retained-link check fails on, rather than reporting the candidate incompatible", async () => {
    const source = await pieces.create(numberValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const producer = await source.result.getCell();
    const producerId = producer.getAsNormalizedFullLink().id;
    await seedLegacyModeLink(piece, producer.key("value"));
    const readFailure = "the producer's result schema could not be read";
    const unwatch = watchMetaReads("schema", (address) => {
      if (address.id === producerId) throw new Error(readFailure);
    });

    try {
      await expect(piece.checkPattern(optionalModeProgram(2))).rejects
        .toThrow(readFailure);
    } finally {
      unwatch();
    }
    expect((await piece.checkPattern(optionalModeProgram(2))).compatible)
      .toBe(true);
  });

  it("throws from `changeSource` a read the retained-link check fails on, rather than answering `incompatible`, and follows once the read succeeds", async () => {
    const source = await pieces.create(numberValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const producer = await source.result.getCell();
    const producerId = producer.getAsNormalizedFullLink().id;
    await seedLegacyModeLink(piece, producer.key("value"));
    const origin = "system:read-failure-link.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const baseline = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((revision) =>
        (revision.origin?.recorded ?? revision.origin?.url) === origin
      )!;
    webSources["/api/patterns/read-failure-link.tsx"] = optionalModeProgram(2);
    const action = {
      kind: "follow" as const,
      revisionId: baseline.revisionId,
    };
    const readFailure = "the producer's result schema could not be read";
    const unwatch = watchMetaReads("schema", (address) => {
      if (address.id === producerId) throw new Error(readFailure);
    });

    try {
      await expect(piece.changeSource(action)).rejects.toThrow(readFailure);
    } finally {
      unwatch();
    }
    expect(await piece.changeSource(action)).toEqual({ status: "applied" });
  });

  it("throws from `checkPattern` and `changeSource` when loading retained-link metadata fails on a read, rather than reporting the candidate incompatible", async () => {
    // `syncRetainedLinkMetadata` reads the linked producer's `result` backlink
    // before the link check runs; a failure there says nothing about whether
    // the candidate fits either.
    const source = await pieces.create(numberValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const producer = await source.result.getCell();
    const producerId = producer.getAsNormalizedFullLink().id;
    await seedLegacyModeLink(piece, producer.key("value"));
    const origin = "system:sync-read-failure-link.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const baseline = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((revision) =>
        (revision.origin?.recorded ?? revision.origin?.url) === origin
      )!;
    webSources["/api/patterns/sync-read-failure-link.tsx"] =
      optionalModeProgram(2);
    const action = {
      kind: "follow" as const,
      revisionId: baseline.revisionId,
    };
    const readFailure = "the producer's result backlink could not be read";
    const unwatch = watchMetaReads("result", (address) => {
      if (address.id === producerId) throw new Error(readFailure);
    });

    try {
      await expect(piece.checkPattern(optionalModeProgram(2))).rejects
        .toThrow(readFailure);
      await expect(piece.changeSource(action)).rejects.toThrow(readFailure);
    } finally {
      unwatch();
    }
    expect((await piece.checkPattern(optionalModeProgram(2))).compatible)
      .toBe(true);
    expect(await piece.changeSource(action)).toEqual({ status: "applied" });
  });

  it("reports a malformed stored row link as a retained-link incompatibility rather than falling back to the prior argument schema", async () => {
    const modeHandleProgram = (tag: string): RuntimeProgram => ({
      main: "/main.tsx",
      files: [{
        name: "/main.tsx",
        contents: [
          "import { type Cell, pattern } from 'commonfabric';",
          "interface Input { value: number; mode?: Cell<number>; }",
          `export default pattern<Input>(({ value }) => ({ value, tag: ${
            JSON.stringify(tag)
          } }));`,
          "",
        ].join("\n"),
      }],
    });
    const piece = await pieces.create(modeHandleProgram("v1"), {
      input: { value: 4 },
    });
    const row = runtime.getCell(
      pieces.getSpace(),
      `malformed-row-${crypto.randomUUID()}`,
    );
    await runtime.editWithRetry((tx) => {
      row.withTx(tx).setRawUntyped(3);
    });
    await seedLegacyModeLink(piece, row);
    const { id: rowId } = row.getAsNormalizedFullLink();

    const prototype = ExtendedStorageTransaction.prototype;
    const readOrThrow = prototype.readOrThrow;
    prototype.readOrThrow = function (address, options) {
      if (
        address.id === rowId && address.path.length === 1 &&
        address.path[0] === "value"
      ) {
        return linkRefFrom({ path: "not an array" } as never) as never;
      }
      return readOrThrow.call(this, address, options);
    };

    try {
      const report = await piece.checkPattern(modeHandleProgram("v2"));
      expect(report.compatible).toBe(false);
      expect(report.issues.retainedLinks).toBeDefined();
      expect(
        isPieceSourceCompatibilityRefusal(
          new Error(report.issues.retainedLinks),
        ),
      ).toBe(true);
      expect(report.issues.retainedLinks).toContain(
        "input link at mode schema is not compatible:",
      );
    } finally {
      prototype.readOrThrow = readOrThrow;
    }
  });

  it("throws as raised a storage read failure while following a retained row, rather than treating it as incompatible", async () => {
    const source = await pieces.create(numberValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const row = runtime.getCell(
      pieces.getSpace(),
      `failing-row-${crypto.randomUUID()}`,
    );
    const producer = (await source.result.getCell()).key("value");
    await runtime.editWithRetry((tx) => {
      row.withTx(tx).set(producer);
    });
    await seedLegacyModeLink(piece, row);
    const { id: rowId } = row.getAsNormalizedFullLink();
    const readFailure = "the retained row value could not be read";

    const prototype = ExtendedStorageTransaction.prototype;
    const readOrThrow = prototype.readOrThrow;
    prototype.readOrThrow = function (address, options) {
      if (
        address.id === rowId && address.path.length === 1 &&
        address.path[0] === "value"
      ) {
        throw new Error(readFailure);
      }
      return readOrThrow.call(this, address, options);
    };

    try {
      await expect(piece.checkPattern(optionalModeProgram(2))).rejects
        .toThrow(readFailure);
      const failure = await piece.setPattern(optionalModeProgram(2)).then(
        () => undefined,
        (error: unknown) => error,
      );
      expect(failure).toBeInstanceOf(Error);
      expect(isPieceSourceCompatibilityRefusal(failure)).toBe(false);
      expect(failure instanceof Error ? failure.message : undefined).toContain(
        readFailure,
      );
    } finally {
      prototype.readOrThrow = readOrThrow;
    }
    expect((await piece.checkPattern(optionalModeProgram(2))).compatible)
      .toBe(true);
  });

  it("records evidence for a retained link without a durable contract", async () => {
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const origin = "system:contractless-link.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    const argument = pieces.getArgument(piece.getCell());
    const contractless = runtime.getCell(
      pieces.getSpace(),
      `contractless-${crypto.randomUUID()}`,
    );
    await runtime.editWithRetry((tx) => {
      contractless.withTx(tx).setRawUntyped(3);
      argument.withTx(tx).setRawUntyped({
        value: 4,
        mode: contractless.getAsLink(),
      });
    });
    webSources["/api/patterns/contractless-link.tsx"] = optionalModeProgram(2);

    const warning = await piece.changeSource({
      kind: "follow",
      revisionId: revision.revisionId,
    });
    expect(warning.status).toBe("incompatible");
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }
    expect(warning.prepared.review?.argumentEvidence).toBeDefined();
  });

  it("hashes malformed retained-link evidence without failing the review", async () => {
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const origin = "system:malformed-link.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    const argument = patchableCell(pieces.getArgument(piece.getCell()));
    const getArgument = pieces.getArgument;
    const getRawUntyped = argument.getRawUntyped;
    pieces.getArgument = (() => argument) as typeof pieces.getArgument;
    // `getRaw()` reads through `getRawUntyped()`, so this reaches both.
    argument.getRawUntyped = (() => {
      return {
        value: 4,
        mode: linkRefFrom({ path: "not an array" } as never),
      };
    }) as typeof argument.getRawUntyped;
    webSources["/api/patterns/malformed-link.tsx"] = optionalModeProgram(2);

    try {
      const result = await piece.changeSource({
        kind: "follow",
        revisionId: revision.revisionId,
      });
      expect(result.status).toBe("incompatible");
      if (result.status === "incompatible") {
        expect(result.prepared.review?.argumentEvidence).toBeDefined();
      }
    } finally {
      argument.getRawUntyped = getRawUntyped;
      pieces.getArgument = getArgument;
    }
  });

  it("reports schema and retained-link incompatibilities together", async () => {
    const source = await pieces.create(unionValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    await seedLegacyModeLink(
      piece,
      (await source.result.getCell()).key("value"),
    );

    const origin = "system:combined-warning.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/combined-warning.tsx"] =
      incompatibleOptionalModeProgram();

    const warning = await piece.changeSource({
      kind: "follow",
      revisionId: revision.revisionId,
    });
    expect(warning.status).toBe("incompatible");
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }
    expect(warning.message).toContain(
      "Pattern schemas are not backward compatible",
    );
    expect(warning.message).toContain(
      "piece source is incompatible with retained input",
    );
  });

  it("requires a fresh confirmation after a retained link changes", async () => {
    const firstSource = await pieces.create(unionValueProgram(), { input: {} });
    const secondSource = await pieces.create(unionValueProgram(), {
      input: {},
    });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    await seedLegacyModeLink(
      piece,
      (await firstSource.result.getCell()).key("value"),
    );

    const origin = "system:changed-link.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/changed-link.tsx"] = optionalModeProgram(2);
    const action = {
      kind: "follow" as const,
      revisionId: revision.revisionId,
    };

    const firstWarning = await piece.changeSource(action);
    expect(firstWarning.status).toBe("incompatible");
    if (firstWarning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }
    await seedLegacyModeLink(
      piece,
      (await secondSource.result.getCell()).key("value"),
    );

    const secondWarning = await piece.changeSource(action, {
      confirmedChange: firstWarning.prepared,
    });
    expect(secondWarning.status).toBe("incompatible");
    if (secondWarning.status !== "incompatible") {
      throw new Error("expected a fresh incompatibility warning");
    }
    expect(secondWarning.prepared.review?.argumentEvidence).not.toBe(
      firstWarning.prepared.review?.argumentEvidence,
    );
    expect(getPatternSource(piece.getCell())).toBeUndefined();

    expect(
      await piece.changeSource(action, {
        confirmedChange: secondWarning.prepared,
      }),
    ).toEqual({ status: "applied" });
  });

  it("rejects a confirmation when its earlier link issue has disappeared", async () => {
    const source = await pieces.create(unionValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    await seedLegacyModeLink(
      piece,
      (await source.result.getCell()).key("value"),
    );
    const origin = "system:resolved-link.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/resolved-link.tsx"] = optionalModeProgram(2);
    const action = {
      kind: "follow" as const,
      revisionId: revision.revisionId,
    };
    const warning = await piece.changeSource(action);
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }

    await piece.input.set({ value: 4 });

    await expect(
      piece.changeSource(action, {
        confirmedChange: warning.prepared,
      }),
    ).rejects.toThrow(
      "retained piece input changed after compatibility was checked",
    );
  });

  it("rejects a confirmation when retained input changes during execution", async () => {
    const firstSource = await pieces.create(unionValueProgram(), { input: {} });
    const secondSource = await pieces.create(unionValueProgram(), {
      input: {},
    });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    await seedLegacyModeLink(
      piece,
      (await firstSource.result.getCell()).key("value"),
    );
    const origin = "system:execution-race.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/execution-race.tsx"] = optionalModeProgram(2);
    const action = {
      kind: "follow" as const,
      revisionId: revision.revisionId,
    };
    const warning = await piece.changeSource(action);
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }

    const mutablePieces = pieces as unknown as {
      runPatternUpdate: typeof pieces.runPatternUpdate;
    };
    const runPatternUpdate = pieces.runPatternUpdate.bind(pieces);
    mutablePieces.runPatternUpdate = async (...args) => {
      await seedLegacyModeLink(
        piece,
        (await secondSource.result.getCell()).key("value"),
      );
      return await runPatternUpdate(...args);
    };
    try {
      await expect(
        piece.changeSource(action, {
          confirmedChange: warning.prepared,
        }),
      ).rejects.toThrow(
        "retained piece input changed after compatibility was checked",
      );
    } finally {
      mutablePieces.runPatternUpdate = runPatternUpdate;
    }
  });

  it("rejects a confirmation when its argument link disappears during execution", async () => {
    const source = await pieces.create(unionValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    await seedLegacyModeLink(
      piece,
      (await source.result.getCell()).key("value"),
    );
    const origin = "system:missing-argument.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/missing-argument.tsx"] = optionalModeProgram(2);
    const action = {
      kind: "follow" as const,
      revisionId: revision.revisionId,
    };
    const warning = await piece.changeSource(action);
    if (warning.status !== "incompatible") {
      throw new Error("expected an incompatibility warning");
    }

    const mutablePieces = pieces as unknown as {
      runPatternUpdate: typeof pieces.runPatternUpdate;
    };
    const runPatternUpdate = pieces.runPatternUpdate.bind(pieces);
    mutablePieces.runPatternUpdate = async (...args) => {
      const tx = runtime.edit();
      piece.getCell().withTx(tx).setMetaRaw(
        "argument",
        undefined,
        rawMetaWriteAuthorization,
      );
      await tx.commit().settled;
      return await runPatternUpdate(...args);
    };
    try {
      await expect(
        piece.changeSource(action, {
          confirmedChange: warning.prepared,
        }),
      ).rejects.toThrow("piece missing its current argument");
    } finally {
      mutablePieces.runPatternUpdate = runPatternUpdate;
    }
  });

  it("returns a warning for a retained link added during execution", async () => {
    const source = await pieces.create(unionValueProgram(), { input: {} });
    const piece = await pieces.create(optionalModeProgram(1), {
      input: { value: 4 },
    });
    const origin = "system:new-link-race.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/new-link-race.tsx"] = optionalModeProgram(2);

    const mutablePieces = pieces as unknown as {
      runPatternUpdate: typeof pieces.runPatternUpdate;
    };
    const runPatternUpdate = pieces.runPatternUpdate.bind(pieces);
    mutablePieces.runPatternUpdate = async (...args) => {
      await seedLegacyModeLink(
        piece,
        (await source.result.getCell()).key("value"),
      );
      return await runPatternUpdate(...args);
    };
    try {
      const result = await piece.changeSource({
        kind: "follow",
        revisionId: revision.revisionId,
      });
      expect(result.status).toBe("incompatible");
      if (result.status === "incompatible") {
        expect(result.message).toContain(
          "piece source is incompatible with retained input",
        );
      }
    } finally {
      mutablePieces.runPatternUpdate = runPatternUpdate;
    }
  });

  it("does not replace an execution error with a clean compatibility review", async () => {
    const origin = "system:spurious-runtime-error.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/spurious-runtime-error.tsx"] = versionProgram(
      "candidate",
    );

    const mutablePieces = pieces as unknown as {
      runPatternUpdate: typeof pieces.runPatternUpdate;
    };
    const runPatternUpdate = pieces.runPatternUpdate;
    mutablePieces.runPatternUpdate = () => {
      throw new Error(
        "piece source is incompatible with retained input: synthetic",
      );
    };
    try {
      await expect(
        piece.changeSource({
          kind: "follow",
          revisionId: revision.revisionId,
        }),
      ).rejects.toThrow("retained input: synthetic");
    } finally {
      mutablePieces.runPatternUpdate = runPatternUpdate;
    }
  });

  it("preserves a non-error execution rejection", async () => {
    const origin = "system:non-error.tsx";
    const piece = await pieces.create(versionProgram("current"), { input: {} });
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const revision = (await readPieceSourceState(runtime, piece.getCell()))
      .history.find((entry) =>
        (entry.origin?.recorded ?? entry.origin?.url) === origin
      )!;
    webSources["/api/patterns/non-error.tsx"] = versionProgram("candidate");

    const mutablePieces = pieces as unknown as {
      runPatternUpdate: typeof pieces.runPatternUpdate;
    };
    const runPatternUpdate = pieces.runPatternUpdate;
    mutablePieces.runPatternUpdate =
      (() =>
        Promise.reject("raw execution rejection")) as typeof runPatternUpdate;
    let reason: unknown;
    try {
      await piece.changeSource({
        kind: "follow",
        revisionId: revision.revisionId,
      });
    } catch (error) {
      reason = error;
    } finally {
      mutablePieces.runPatternUpdate = runPatternUpdate;
    }
    expect(reason).toBe("raw execution rejection");
  });

  it("reports a saved transition separately from a later refresh failure", async () => {
    // Injected at the post-commit work the update path actually performs:
    // `runPatternUpdate` synchronizes the pattern AFTER its setup transaction
    // is accepted, so a failure there is the refresh failing over a committed
    // transition, and the verdict below has to say so from that transaction's
    // receipt rather than report the transition unsaved.

    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    const origin = "system:post-commit.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const baseline = (await readPieceSourceState(runtime, piece.getCell()))
      .history[0];
    await piece.setPattern(versionProgram("v2"));

    const mutablePieces = pieces as unknown as {
      syncPattern: typeof pieces.syncPattern;
    };
    const syncPattern = pieces.syncPattern.bind(pieces);
    mutablePieces.syncPattern = async (...args) => {
      await syncPattern(...args);
      throw new Error("post-commit refresh failed");
    };
    try {
      expect(
        await piece.changeSource({
          kind: "restore",
          revisionId: baseline.revisionId,
        }),
      ).toEqual({
        status: "applied",
        executionWarning: "post-commit refresh failed",
      });
    } finally {
      mutablePieces.syncPattern = syncPattern;
    }

    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(state.history.at(-1)?.operation).toBe("revert");
    expect(
      state.history.filter((revision) => revision.operation === "revert"),
    ).toHaveLength(1);
  });

  it("reports a restore's refresh failure without rereading source history after its receipt", async () => {
    // What the receipt replaces: confirming the transition by synchronizing
    // the piece and re-reading its revision list. Such a read answers a
    // different question — which revisions the piece holds now, after any
    // concurrent change — and `syncCell` resolves normally over a provider
    // error, so a cache hit reads as durable truth. The guard is armed the
    // moment the setup transaction issues its receipt and fails every source
    // history read from then on, so a read-back added beside the receipt
    // fails this case rather than quietly agreeing with it.

    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    await stampOrigin(piece, "system:receipt-guard.tsx");
    await piece.changeSource({ kind: "detach" });
    const baseline = (await readPieceSourceState(runtime, piece.getCell()))
      .history[0];
    await piece.setPattern(versionProgram("v2"));

    const mutablePieces = pieces as unknown as {
      syncPattern: typeof pieces.syncPattern;
    };
    const syncPattern = pieces.syncPattern;
    const runSyncedWithCommit = runtime.runSyncedWithCommit.bind(runtime);
    let receiptIssued = false;
    let sourceHistoryReadsAfterReceipt = 0;
    mutablePieces.syncPattern = () => {
      if (!receiptIssued) {
        throw new Error("post-commit refresh started before the receipt");
      }
      throw new Error("injected post-commit refresh failure");
    };
    runtime.runSyncedWithCommit = (async (...args) => {
      const result = await runSyncedWithCommit(...args);
      receiptIssued = true;
      return result;
    }) as typeof runtime.runSyncedWithCommit;
    const unwatch = watchMetaReads("pieceSourceHistory", () => {
      if (receiptIssued) {
        sourceHistoryReadsAfterReceipt++;
        throw new Error(
          "the commit receipt must not be verified by rereading source history",
        );
      }
    });
    try {
      const result = await piece.changeSource({
        kind: "restore",
        revisionId: baseline.revisionId,
      });

      expect(receiptIssued).toBe(true);
      expect(sourceHistoryReadsAfterReceipt).toBe(0);
      expect(result).toEqual({
        status: "applied",
        executionWarning: "injected post-commit refresh failure",
      });
    } finally {
      mutablePieces.syncPattern = syncPattern;
      runtime.runSyncedWithCommit = runSyncedWithCommit;
      unwatch();
    }

    // Read after the guard has proved the restore itself did not.
    expect(getPatternIdentityRef(piece.getCell())).toEqual(baseline.pattern);
    expect(
      (await readPieceSourceState(runtime, piece.getCell())).history.at(-1)
        ?.operation,
    ).toBe("revert");
  });

  it("reports a committed detach after a concurrent refresh fails", async () => {
    const created = await pieces.create(versionProgram("v1"), { input: {} });
    const cell = patchableCell(created.getCell());
    const piece = new PieceController(pieces, cell);
    await stampOrigin(piece, "system:detach-refresh.tsx");
    const mutableCell = cell as unknown as { sync: typeof cell.sync };
    const originalSync = cell.sync.bind(cell);
    const originalEditWithRetry = runtime.editWithRetry.bind(runtime);
    const heldSyncEntered = defer<void>();
    const releaseHeldSync = defer<void>();
    let interceptDetach = true;
    // Only awaited, never read: this test is about what the newer edit does
    // to the detach beside it, not about what it returns.
    let newerEdit: Promise<unknown> | undefined;
    // Armed at the refresh failure: from there to the verdict is exactly
    // where a read-back would run.
    let refreshFailed = false;
    let sourceHistoryReadsAfterFailure = 0;
    const unwatch = watchMetaReads("pieceSourceHistory", () => {
      if (refreshFailed) {
        sourceHistoryReadsAfterFailure++;
        throw new Error(
          "a committed detach must not be verified by rereading source history",
        );
      }
    });

    runtime.editWithRetry = (async (action, maxRetries) => {
      const result = await originalEditWithRetry(action, maxRetries);
      if (!interceptDetach) return result;
      interceptDetach = false;
      let holdNextSync = true;
      mutableCell.sync = (() => {
        if (holdNextSync) {
          holdNextSync = false;
          heldSyncEntered.resolve();
          return releaseHeldSync.promise.then(() => originalSync());
        }
        refreshFailed = true;
        return Promise.reject(
          new Error("detach post-commit refresh failed"),
        );
      }) as typeof cell.sync;
      newerEdit = piece.setPattern(versionProgram("v2"));
      await heldSyncEntered.promise;
      return result;
    }) as typeof runtime.editWithRetry;

    try {
      expect(await piece.changeSource({ kind: "detach" })).toEqual({
        status: "applied",
        executionWarning: "detach post-commit refresh failed",
      });
      expect(sourceHistoryReadsAfterFailure).toBe(0);
    } finally {
      mutableCell.sync = originalSync;
      runtime.editWithRetry = originalEditWithRetry;
      refreshFailed = false;
      unwatch();
      releaseHeldSync.resolve();
    }
    await newerEdit;

    const history = (await readPieceSourceState(runtime, cell)).history;
    expect(
      history.filter((revision) => revision.operation === "detach"),
    ).toHaveLength(1);
    expect(history.at(-1)?.operation).toBe("edit");
  });

  it("does not report a direct edit as unsaved after its refresh fails", async () => {
    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    // Injected at the post-commit work `setPattern` actually performs:
    // `runPatternUpdate` synchronizes the pattern AFTER its setup transaction
    // is accepted, so a failure here is the refresh failing over a committed
    // edit. Stubbing anything the update path does not call would leave this
    // case asserting the clean path under a failure's name — which is why the
    // receipt's `refresh` status is asserted below rather than only the
    // history operation.
    const mutablePieces = pieces as unknown as {
      syncPattern: typeof pieces.syncPattern;
    };
    const syncPattern = pieces.syncPattern.bind(pieces);
    mutablePieces.syncPattern = async (...args) => {
      await syncPattern(...args);
      throw new Error("direct edit refresh failed");
    };
    let receipt: Awaited<ReturnType<typeof piece.setPattern>>;
    try {
      receipt = await piece.setPattern(versionProgram("v2"));
    } finally {
      mutablePieces.syncPattern = syncPattern;
    }

    expect(receipt.refresh).toEqual({
      status: "failed",
      warning: "direct edit refresh failed",
    });
    expect(
      (await readPieceSourceState(runtime, piece.getCell())).history.at(-1)
        ?.operation,
    ).toBe("edit");
    expect(await piece.result.get(["version"])).toBe("v2");
  });

  it("recognizes a saved transition even after a newer source change", async () => {
    // The newer edit lands between this restore's accepted setup transaction
    // and its failed refresh, so by the time the verdict is classified the
    // piece is no longer on the restored revision. The transaction's own
    // receipt is what keeps that verdict `applied`.

    const piece = await pieces.create(versionProgram("v1"), { input: {} });
    const origin = "system:concurrent-post-commit.tsx";
    await stampOrigin(piece, origin);
    await piece.changeSource({ kind: "detach" });
    const baseline = (await readPieceSourceState(runtime, piece.getCell()))
      .history[0];
    await piece.setPattern(versionProgram("v2"));

    const mutablePieces = pieces as unknown as {
      syncPattern: typeof pieces.syncPattern;
    };
    const syncPattern = pieces.syncPattern.bind(pieces);
    let changedAgain = false;
    mutablePieces.syncPattern = async (...args) => {
      await syncPattern(...args);
      if (!changedAgain) {
        changedAgain = true;
        mutablePieces.syncPattern = syncPattern;
        await piece.setPattern(versionProgram("v3"));
      }
      throw new Error("older post-commit refresh failed");
    };
    try {
      expect(
        await piece.changeSource({
          kind: "restore",
          revisionId: baseline.revisionId,
        }),
      ).toEqual({
        status: "applied",
        executionWarning: "older post-commit refresh failed",
      });
    } finally {
      mutablePieces.syncPattern = syncPattern;
    }

    const state = await readPieceSourceState(runtime, piece.getCell());
    expect(
      state.history.filter((revision) => revision.operation === "revert"),
    ).toHaveLength(1);
    expect(state.history.at(-1)?.operation).toBe("edit");
    expect(await piece.result.get(["version"])).toBe("v3");
  });
});
