/**
 * The `cf piece` actions that open a connection, driven over a runtime this
 * process holds. Each case hands the action that runtime's controller in
 * place of a connection and collects what it renders, so the assertions read
 * what a person at the command line would see, and what the space holds
 * afterwards.
 */

import { expect } from "@std/expect";
import { join } from "@std/path";

import { ValidationError } from "@cliffy/command";
import { entityRefToString } from "@commonfabric/data-model/cell-rep";
import { createSession, Identity } from "@commonfabric/identity";
import { pieceId, setSlugLink, SlugResolutionError } from "@commonfabric/piece";
import type { DID } from "@commonfabric/identity/did";
import { PieceController, PiecesController } from "@commonfabric/piece/ops";
import {
  type Cell,
  getPieceSourceSnapshot,
  Runtime,
  type RuntimeProgram,
} from "@commonfabric/runner";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "@commonfabric/runner/storage/cache.deno";
import { rawMetaWriteAuthorization } from "@commonfabric/runner/meta-seam";
import { watchMetaReads } from "../../runner/test/support/watch-meta-reads.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  applyPieceInputFromCommand,
  applyPieceSourceCommandAction,
  checkPieceSourceFromCommand,
  inspectPieceFromCommand,
  linkPiecesFromCommand,
  listPieceVerbsFromCommand,
  mapSpaceFromCommand,
  parsePieceOptions,
  type PieceCommandDependencies,
  PIN_REFUSED_EXIT_CODE,
  removePieceFromCommand,
  renderPieceFromCommand,
  savePiecePatternFromCommand,
  setPieceSlugFromCommand,
  setPieceSourceFromCommand,
  setsrcFromCommand,
  type SignalListeners,
  stepPieceFromCommand,
  untilInterrupted,
  viewPieceFromCommand,
} from "../commands/piece.ts";
import { readSourcePin } from "../lib/bulk.ts";
import {
  checkPiecePattern,
  followPieceSource,
  setPiecePattern,
} from "../lib/piece.ts";
import { resetWriteReceipts } from "../lib/write-receipt.ts";

const signer = await Identity.fromPassphrase("piece-command-actions");

function program(contents: string): RuntimeProgram {
  return { main: "/main.tsx", files: [{ name: "/main.tsx", contents }] };
}

/** A piece with a view, a name, two data fields, and one verb. */
const CARD = program(`
import { action, Default, NAME, pattern, UI } from "commonfabric";

interface Input {
  title: Default<string, "Untitled">;
  tags: Default<string[], []>;
}

export default pattern<Input>(({ title, tags }) => {
  const addTag = action((event: { tag: string }) => {
    tags.push(event.tag);
  });
  return {
    [NAME]: title,
    [UI]: <div><h1>{title}</h1><p>tagged</p></div>,
    title,
    tags,
    addTag,
  };
});
`);

/** A piece that publishes no view and exposes no verb. */
const PLAIN = program(`
import { Default, pattern } from "commonfabric";

interface Input {
  names: Default<string[], []>;
}

export default pattern<Input>(({ names }) => ({ names }));
`);

/** What an action rendered: each value, and whether it asked for JSON. */
interface Rendered {
  value: unknown;
  json: boolean;
}

describe("piece-command-actions", () => {
  let server: ReturnType<typeof newLoopbackServer>;
  let storage: EmulatedStorageManager;
  let runtime: Runtime;
  let pieces: PiecesController;
  let space: DID;
  let rendered: Rendered[];
  let hints: string[];
  let deps: PieceCommandDependencies;

  beforeEach(async () => {
    server = newLoopbackServer();
    storage = EmulatedStorageManager.connectTo(server, { as: signer });
    space = (await Identity.generate()).did();
    runtime = new Runtime({
      apiUrl: new URL("http://localhost:9999"),
      storageManager: storage,
    });
    pieces = new PiecesController(
      createSession({ identity: signer, spaceDid: space }),
      runtime,
    );
    await pieces.synced();
    rendered = [];
    hints = [];
    deps = {
      loadPieces: () => Promise.resolve(pieces),
      render: (value: unknown, options?: { json?: boolean }) => {
        rendered.push({ value, json: options?.json === true });
      },
      hint: (message) => hints.push(message),
    };
    resetWriteReceipts();
  });

  afterEach(async () => {
    await runtime?.dispose();
    await storage?.close();
    await server?.close();
  });

  /** The target options naming `piece` in the test's space. */
  function target(piece?: string) {
    return {
      apiUrl: "http://localhost:9999",
      identity: "/nonexistent/keyfile",
      space,
      explicitSpace: true,
      ...(piece === undefined ? {} : { cell: piece }),
    };
  }

  async function create(
    source: RuntimeProgram,
    input: Record<string, unknown>,
  ): Promise<PieceController> {
    const pattern = await runtime.patternManager.compilePattern(source, {
      space,
    });
    const cell = await pieces.runPersistent(pattern, input, undefined, {
      start: true,
    });
    await pieces.synced();
    return new PieceController(pieces, cell);
  }

  const values = () => rendered.map((entry) => entry.value);

  describe("stepPieceFromCommand()", () => {
    it("renders the piece it stepped", async () => {
      const card = await create(CARD, { title: "Stepped" });

      await stepPieceFromCommand(target(card.id), deps);

      expect(values()).toEqual([`Stepped piece ${card.id}`]);
    });
  });

  describe("applyPieceInputFromCommand()", () => {
    it("writes what standard input holds as the piece's input", async () => {
      const card = await create(CARD, { title: "Before" });

      await applyPieceInputFromCommand(target(card.id), {
        ...deps,
        drainStdin: () => Promise.resolve({ title: "After", tags: ["new"] }),
      });

      expect(await card.input.get()).toEqual({
        title: "After",
        tags: ["new"],
      });
    });
  });

  describe("savePiecePatternFromCommand()", () => {
    it("writes the piece's source files under the directory named", async () => {
      const card = await create(CARD, { title: "Saved" });
      const outDir = await Deno.makeTempDir();
      try {
        await savePiecePatternFromCommand(target(card.id), outDir, deps);

        expect(await Deno.readTextFile(join(outDir, "main.tsx"))).toBe(
          CARD.files[0].contents,
        );
        expect(rendered).toEqual([]);
      } finally {
        await Deno.remove(outDir, { recursive: true });
      }
    });

    it("writes the source files of a piece whose source history does not validate", async () => {
      const card = await create(CARD, { title: "Malformed history" });
      const write = await runtime.editWithRetry((tx) =>
        card.getCell().withTx(tx).setMetaRaw(
          "pieceSourceHistory",
          [{ revisionId: "" }],
          rawMetaWriteAuthorization,
        )
      );
      expect(write.error).toBeUndefined();
      const outDir = await Deno.makeTempDir();
      try {
        await savePiecePatternFromCommand(target(card.id), outDir, deps);

        expect(await Deno.readTextFile(join(outDir, "main.tsx"))).toBe(
          CARD.files[0].contents,
        );
      } finally {
        await Deno.remove(outDir, { recursive: true });
      }
    });

    it("renders the source state the files were read at as JSON under `json`", async () => {
      const card = await create(CARD, { title: "Saved" });
      const snapshot = getPieceSourceSnapshot(card.getCell())!;
      const outDir = await Deno.makeTempDir();
      try {
        await savePiecePatternFromCommand(
          { ...target(card.id), json: true },
          outDir,
          deps,
        );

        expect(rendered).toEqual([{
          value: {
            piece: card.id,
            patternIdentity: snapshot.pattern.identity,
            symbol: "default",
            ...(snapshot.revisionId === null
              ? {}
              : { revisionId: snapshot.revisionId }),
          },
          json: true,
        }]);
        expect(await Deno.readTextFile(join(outDir, "main.tsx"))).toBe(
          CARD.files[0].contents,
        );
      } finally {
        await Deno.remove(outDir, { recursive: true });
      }
    });
  });

  describe("checkPieceSourceFromCommand()", () => {
    it("ends with exit status 3 for a piece off the `expect` pin, and reports a piece on it", async () => {
      const card = await create(CARD, { title: "Checked" });
      const { identity, symbol } = getPieceSourceSnapshot(card.getCell())!
        .pattern;
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      const printed: string[] = [];
      const codes: number[] = [];
      class ExitSentinel extends Error {}
      const checkDeps = {
        checkPiecePattern: (
          ...[config, entry, options]: Parameters<typeof checkPiecePattern>
        ) => checkPiecePattern(config, entry, options, deps),
        exit: {
          printError: (message: string) => printed.push(message),
          exit: (code: number): never => {
            codes.push(code);
            throw new ExitSentinel();
          },
        },
      };
      try {
        await expect(checkPieceSourceFromCommand(
          { ...target(card.id), expect: `${"Z".repeat(43)}#${symbol}` },
          mainPath,
          checkDeps,
        )).rejects.toThrow(ExitSentinel);
        expect(codes).toEqual([PIN_REFUSED_EXIT_CODE]);
        expect(printed).toEqual([
          `${mainPath} cannot replace the source for piece ${card.id}: ` +
          `The piece is on ${identity}#${symbol}, not the ` +
          `${"Z".repeat(43)}#${symbol} this check was given.`,
        ]);

        const { report } = await checkPieceSourceFromCommand(
          { ...target(card.id), expect: `${identity}#${symbol}` },
          mainPath,
          checkDeps,
        );
        expect(report.compatible).toBe(true);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("applyPieceSourceCommandAction() with `expectRevision` and `revisionId`", () => {
    /** `CARD` with its view's text changed, so its pattern differs. */
    const revised = (text: string) =>
      program(CARD.files[0].contents.replace("tagged", text));

    /**
     * Runs `setsrc` over `source`, written to a file of its own, with
     * `options`, and returns what it printed and the exit status it set.
     */
    async function setsrc(
      piece: string,
      source: RuntimeProgram,
      options: Record<string, unknown>,
    ) {
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, source.files[0].contents);
      const out: string[] = [];
      const errors: string[] = [];
      const codes: number[] = [];
      try {
        await applyPieceSourceCommandAction(
          { ...target(piece), json: true, indexVersion: false, ...options },
          mainPath,
          {
            setPieceSourceFromCommand: (o, m, d) =>
              setPieceSourceFromCommand(o, m, {
                ...d,
                setPiecePattern: (config, entry, opts) =>
                  setPiecePattern(config, entry, opts, deps),
              }),
            render: (message) => out.push(message),
            printError: (message) => errors.push(message),
            hint: () => {},
            warn: () => {},
            setExitCode: (code) => codes.push(code),
          },
        );
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
      await pieces.synced();
      return { out, errors, codes };
    }

    /** Where `card`'s source log ends, as `getsrc --json` reports it. */
    const head = (card: PieceController) =>
      getPieceSourceSnapshot(card.getCell())!.revisionId;

    it("prints a receipt naming the caller's revision id, and ends a second writer on the revision both read with exit status 3 and `source-moved`, naming that id", async () => {
      const card = await create(CARD, { title: "Pinned" });
      const read = head(card) ?? "none";

      const first = await setsrc(card.id, revised("first"), {
        expectRevision: read,
        revisionId: "cfs-first",
      });
      expect(first.codes).toEqual([]);
      expect(JSON.parse(first.out[0]).revisionId).toBe("cfs-first");
      expect(head(card)).toBe("cfs-first");

      const second = await setsrc(card.id, revised("second"), {
        expectRevision: read,
        revisionId: "cfs-second",
      });
      expect(second.codes).toEqual([PIN_REFUSED_EXIT_CODE]);
      expect(second.out.map((line) => JSON.parse(line))).toEqual([{
        code: "source-moved",
        message: expect.stringContaining("cfs-first"),
      }]);
      expect(second.errors).toHaveLength(1);
      expect(second.errors[0]).toContain("cfs-first");
      expect(head(card)).toBe("cfs-first");
    });

    it("ends with exit status 3 a write pinned on a piece's pattern and revision after the piece moved off the pattern and back, which `expect` alone lets through", async () => {
      const card = await create(CARD, { title: "Moved back" });
      const pattern = getPieceSourceSnapshot(card.getCell())!.pattern;
      const read = head(card) ?? "none";
      const pin = `${pattern.identity}#${pattern.symbol}`;
      await setsrc(card.id, revised("elsewhere"), {});
      const back = await setsrc(card.id, CARD, {});
      expect(JSON.parse(back.out[0]).patternIdentity).toBe(pattern.identity);

      const pinned = await setsrc(card.id, revised("mine"), {
        expect: pin,
        expectRevision: read,
      });
      expect(pinned.codes).toEqual([PIN_REFUSED_EXIT_CODE]);
      expect(JSON.parse(pinned.out[0]).code).toBe("source-moved");

      const patternOnly = await setsrc(card.id, revised("mine"), {
        expect: pin,
      });
      expect(patternOnly.codes).toEqual([]);
      expect(patternOnly.out).toHaveLength(1);
    });

    it("ends with exit status 3 and `revision-exists` a write whose revision id the log already holds, writing nothing", async () => {
      const card = await create(CARD, { title: "Duplicate" });
      await setsrc(card.id, revised("first"), { revisionId: "cfs-once" });

      const again = await setsrc(card.id, revised("again"), {
        revisionId: "cfs-once",
      });

      expect(again.codes).toEqual([PIN_REFUSED_EXIT_CODE]);
      expect(again.out.map((line) => JSON.parse(line))).toEqual([{
        code: "revision-exists",
        message: expect.stringContaining("already holds revision"),
      }]);
      expect(again.errors[0]).toContain("already holds revision");
      expect(head(card)).toBe("cfs-once");
    });

    it("ends with exit status 1 and `incompatible` a write whose candidate the piece's stored state cannot take, writing nothing", async () => {
      const card = await create(CARD, { title: "Kept" });
      const before = head(card);
      // `title` becomes a number: the stored title, a string, does not fit.
      const numbered = program(
        CARD.files[0].contents.replace(
          'title: Default<string, "Untitled">',
          "title: Default<number, 0>",
        ).replace("[NAME]: title,", '[NAME]: "Card",'),
      );
      expect(numbered.files[0].contents).toContain("Default<number, 0>");

      const refused = await setsrc(card.id, numbered, {});

      expect(refused.codes).toEqual([1]);
      expect(refused.out.map((line) => JSON.parse(line).code)).toEqual([
        "incompatible",
      ]);
      expect(refused.errors).toHaveLength(1);
      expect(head(card)).toBe(before);
    });

    it("ends with exit status 1 and `incompatible` a write the stored argument refuses under `dangerouslyAllowIncompatibleSchema`, writing nothing", async () => {
      // The flag waives the schema comparison; setup still validates the
      // stored title, a string, against the candidate's number.
      const card = await create(CARD, { title: "Kept" });
      const before = head(card);
      const numbered = program(
        CARD.files[0].contents.replace(
          'title: Default<string, "Untitled">',
          "title: Default<number, 0>",
        ).replace("[NAME]: title,", '[NAME]: "Card",'),
      );

      const refused = await setsrc(card.id, numbered, {
        dangerouslyAllowIncompatibleSchema: true,
      });

      expect(refused.codes).toEqual([1]);
      expect(refused.out.map((line) => JSON.parse(line))).toEqual([{
        code: "incompatible",
        message: expect.stringMatching(
          /^updated arguments do not match the candidate schema: /,
        ),
      }]);
      expect(head(card)).toBe(before);
    });

    it("ends with exit status 1 and `incompatible` a write whose candidate does not fit a link the stored argument holds, writing nothing", async () => {
      // `value` publishes `number | string`; the candidate's new `mode`
      // takes a number alone. The schemas are compatible, so only the
      // retained link's check refuses.
      const source = await create(
        program(`
import { pattern } from "commonfabric";
export default pattern<{}, { value: number | string }>(() => ({ value: 1 }));
`),
        {},
      );
      const moded = (input: string) =>
        program(`
import { pattern } from "commonfabric";
interface Input { ${input} }
export default pattern<Input>(({ value }) => ({ value }));
`);
      const card = await create(moded("value: number;"), { value: 4 });
      // Written as a client that bypasses the piece's projection writes
      // it: a link carrying its schema.
      const input = await card.input.getCell();
      const linked = (await source.result.getCell()).key("value");
      const write = await runtime.editWithRetry((tx) => {
        input.withTx(tx).key("mode").setRawUntyped(linked.getAsLink({
          base: input,
          includeSchema: true,
        }));
      });
      expect(write.error).toBeUndefined();
      await pieces.synced();
      const before = head(card);

      const refused = await setsrc(
        card.id,
        moded("value: number; mode?: number;"),
        {},
      );

      expect(refused.codes).toEqual([1]);
      expect(refused.out.map((line) => JSON.parse(line))).toEqual([{
        code: "incompatible",
        message: expect.stringMatching(
          /^piece source is incompatible with retained input: /,
        ),
      }]);
      expect(refused.errors).toHaveLength(1);
      expect(head(card)).toBe(before);
    });

    it("prints `outcome-unknown` and rethrows when reading a retained link's producer schema fails, and applies once the read succeeds", async () => {
      const source = await create(
        program(`
import { pattern } from "commonfabric";
export default pattern<{}, { value: number }>(() => ({ value: 1 }));
`),
        {},
      );
      const moded = (input: string) =>
        program(`
import { pattern } from "commonfabric";
interface Input { ${input} }
export default pattern<Input>(({ value }) => ({ value }));
`);
      const card = await create(moded("value: number;"), { value: 4 });
      const input = await card.input.getCell();
      const producer = await source.result.getCell();
      const producerId = producer.getAsNormalizedFullLink().id;
      const linked = producer.key("value");
      const write = await runtime.editWithRetry((tx) => {
        input.withTx(tx).key("mode").setRawUntyped(linked.getAsLink({
          base: input,
          includeSchema: true,
        }));
      });
      expect(write.error).toBeUndefined();
      await pieces.synced();
      const before = head(card);

      const candidate = moded("value: number; mode?: number;");
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, candidate.files[0].contents);
      const out: string[] = [];
      const errors: string[] = [];
      const codes: number[] = [];
      const readFailure = "the producer's result schema could not be read";
      const unwatch = watchMetaReads("schema", (address) => {
        if (address.id === producerId) throw new Error(readFailure);
      });
      try {
        await expect(
          applyPieceSourceCommandAction(
            { ...target(card.id), json: true, indexVersion: false },
            mainPath,
            {
              setPieceSourceFromCommand: (o, m, d) =>
                setPieceSourceFromCommand(o, m, {
                  ...d,
                  setPiecePattern: (config, entry, opts) =>
                    setPiecePattern(config, entry, opts, deps),
                }),
              render: (message) => out.push(message),
              printError: (message) => errors.push(message),
              hint: () => {},
              warn: () => {},
              setExitCode: (code) => codes.push(code),
            },
          ),
        ).rejects.toThrow(readFailure);
      } finally {
        unwatch();
        await Deno.remove(directory, { recursive: true });
      }

      expect(codes).toEqual([]);
      expect(errors).toEqual([]);
      expect(out.map((line) => JSON.parse(line))).toEqual([{
        code: "outcome-unknown",
        message: expect.stringContaining(readFailure),
      }]);
      expect(head(card)).toBe(before);

      const applied = await setsrc(card.id, candidate, {});
      expect(applied.codes).toEqual([]);
      expect(applied.errors).toEqual([]);
      expect(head(card)).not.toBe(before);
    });

    it("throws a `ValidationError` for a revision id out of form, before updating", async () => {
      const card = await create(CARD, { title: "Malformed" });
      const before = head(card);

      for (const revisionId of ["has space", "none", "-dash", ""]) {
        await expect(setsrc(card.id, revised("x"), { revisionId })).rejects
          .toThrow(ValidationError);
      }
      expect(head(card)).toBe(before);
    });

    it("refuses a revision id with surrounding space as given, rather than recording it trimmed", async () => {
      const card = await create(CARD, { title: "Spaced" });
      const before = head(card);

      await expect(setsrc(card.id, revised("x"), { revisionId: " cfs-write " }))
        .rejects.toThrow(ValidationError);

      expect(head(card)).toBe(before);
    });

    it("prints `invalid-arguments` on stdout under `json` for arguments refused before anything is sent, version options among them", async () => {
      const card = await create(CARD, { title: "Refused arguments" });
      const before = head(card);
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      try {
        for (
          const options of [
            { indexVersion: false, versionEntry: "sample" },
            { indexVersion: false, revisionId: "has space" },
            { indexVersion: false, expect: "no-symbol" },
            // Quoting a compatibility refusal does not make it one.
            {
              indexVersion: false,
              revisionId:
                "updated arguments do not match the candidate schema: x",
            },
          ]
        ) {
          const out: string[] = [];
          await expect(applyPieceSourceCommandAction(
            { ...target(card.id), json: true, ...options },
            mainPath,
            {
              setPieceSourceFromCommand: (o, m, d) =>
                setPieceSourceFromCommand(o, m, {
                  ...d,
                  setPiecePattern: (config, entry, opts) =>
                    setPiecePattern(config, entry, opts, deps),
                }),
              render: (message) => out.push(message),
              printError: () => {},
              hint: () => {},
              warn: () => {},
              setExitCode: () => {},
            },
          )).rejects.toThrow(ValidationError);

          expect(out.map((line) => JSON.parse(line).code)).toEqual([
            "invalid-arguments",
          ]);
        }
        expect(head(card)).toBe(before);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("ends a check with exit status 3 for a stale revision pin or a held revision id, naming the held id before any pin, and reports a piece that passes both", async () => {
      const card = await create(CARD, { title: "Checked" });
      await setsrc(card.id, revised("first"), { revisionId: "cfs-held" });
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      const printed: string[] = [];
      const codes: number[] = [];
      class ExitSentinel extends Error {}
      const checkDeps = {
        checkPiecePattern: (
          ...[config, entry, options]: Parameters<typeof checkPiecePattern>
        ) => checkPiecePattern(config, entry, options, deps),
        exit: {
          printError: (message: string) => printed.push(message),
          exit: (code: number): never => {
            codes.push(code);
            throw new ExitSentinel();
          },
        },
      };
      try {
        for (
          const options of [
            { expectRevision: "none" },
            { revisionId: "cfs-held" },
            {
              expect: `${"Z".repeat(43)}#default`,
              expectRevision: "none",
              revisionId: "cfs-held",
            },
          ]
        ) {
          await expect(checkPieceSourceFromCommand(
            { ...target(card.id), ...options },
            mainPath,
            checkDeps,
          )).rejects.toThrow(ExitSentinel);
        }
        expect(codes).toEqual([
          PIN_REFUSED_EXIT_CODE,
          PIN_REFUSED_EXIT_CODE,
          PIN_REFUSED_EXIT_CODE,
        ]);
        expect(printed[0]).toContain("ends at revision cfs-held");
        expect(printed[1]).toContain("already holds revision cfs-held");
        // A held id is named before pins that do not hold, as the update
        // names it.
        expect(printed[2]).toContain("already holds revision cfs-held");

        const { report } = await checkPieceSourceFromCommand(
          {
            ...target(card.id),
            expectRevision: "cfs-held",
            revisionId: "cfs-next",
          },
          mainPath,
          checkDeps,
        );
        expect(report.compatible).toBe(true);
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("checkPiecePattern() and setPiecePattern() over an origin", () => {
    it("gives the check and the update one verdict for each origin: the piece itself, a malformed one, and another piece", async () => {
      // The check previews the update: an origin the update refuses for the
      // piece it writes is refused by the check of that piece, and one the
      // update takes passes. Each row is checked, then applied.
      const card = await create(CARD, { title: "Following" });
      const other = await create(CARD, { title: "Followed" });
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(
        mainPath,
        CARD.files[0].contents.replace("tagged", "revised"),
      );
      const config = parsePieceOptions(target(card.id));
      const verdict = (error: unknown) =>
        error instanceof Error ? error.message : String(error);
      const row = async (origin: string, revisionId: string) => ({
        check: await checkPiecePattern(
          config,
          { mainPath },
          { origin, revisionId },
          deps,
        ).then(
          (report) => report.compatible ? "passed" : "incompatible",
          verdict,
        ),
        update: await setPiecePattern(
          config,
          { mainPath },
          { origin, revisionId },
          deps,
        ).then(() => "passed", verdict),
      });
      try {
        const self = await row(`cf:/${space}/${card.id}`, "cfs-self");
        expect(self.check).toContain("a piece cannot follow itself");
        expect(self.check).toBe(self.update);

        const malformed = await row(
          "https://source.test/pattern.tsx",
          "cfs-malformed",
        );
        expect(malformed.check).toContain("not a source origin");
        expect(malformed.check).toBe(malformed.update);

        expect(await row(`cf:/${space}/${other.id}`, "cfs-other")).toEqual({
          check: "passed",
          update: "passed",
        });
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("checkPieceSourceFromCommand() while the piece moves", () => {
    it("ends with exit status 3 when the piece moves off the `expect` pin before the check reads it", async () => {
      const card = await create(CARD, { title: "Moving" });
      const pin = getPieceSourceSnapshot(card.getCell())!.pattern;
      // The pattern another writer moves the piece onto: CARD with a result
      // field the candidate, CARD itself, does not have.
      const moved = program(
        CARD.files[0].contents.replace(
          "    addTag,\n",
          "    addTag,\n    extra: title,\n",
        ),
      );
      expect(moved.files[0].contents).toContain("extra: title");
      // The other writer lands after the piece is opened for the check and
      // before the check reads the pattern it judges the candidate against:
      // the window the check's verdict has to be pinned across.
      const open = pieces.get.bind(pieces);
      pieces.get = (async (...args: Parameters<typeof pieces.get>) => {
        const opened = await open(...args);
        const check = opened.checkPattern.bind(opened);
        opened.checkPattern = async (...checkArgs) => {
          await card.setPattern(moved);
          return await check(...checkArgs);
        };
        return opened;
      }) as typeof pieces.get;
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      const printed: string[] = [];
      const codes: number[] = [];
      class ExitSentinel extends Error {}
      try {
        await expect(checkPieceSourceFromCommand(
          { ...target(card.id), expect: `${pin.identity}#${pin.symbol}` },
          mainPath,
          {
            checkPiecePattern: (
              ...[config, entry, options]: Parameters<typeof checkPiecePattern>
            ) => checkPiecePattern(config, entry, options, deps),
            exit: {
              printError: (message: string) => printed.push(message),
              exit: (code: number): never => {
                codes.push(code);
                throw new ExitSentinel();
              },
            },
          },
        )).rejects.toThrow(ExitSentinel);

        expect(codes).toEqual([PIN_REFUSED_EXIT_CODE]);
        expect(printed[0]).toContain(
          `not the ${pin.identity}#${pin.symbol} this check was given.`,
        );
      } finally {
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("viewPieceFromCommand()", () => {
    it("renders the piece's view as a tree", async () => {
      const card = await create(CARD, { title: "Viewed" });

      await viewPieceFromCommand(target(card.id), deps);

      expect(values()).toEqual([
        "└─ div\n   ├─ h1\n   │  └─ Viewed\n   └─ p\n      └─ tagged",
      ]);
    });

    it("renders the view node as JSON under `json`", async () => {
      const card = await create(CARD, { title: "Viewed" });

      await viewPieceFromCommand({ ...target(card.id), json: true }, deps);

      expect(rendered).toHaveLength(1);
      expect(rendered[0].json).toBe(true);
      expect(rendered[0].value).toMatchObject({ type: "vnode", name: "div" });
    });

    it("renders a placeholder for a piece that publishes no view", async () => {
      const plain = await create(PLAIN, {});

      await viewPieceFromCommand(target(plain.id), deps);

      expect(rendered).toEqual([{ value: "<no view data>", json: false }]);
    });

    it("renders `null` as JSON for a piece that publishes no view", async () => {
      const plain = await create(PLAIN, {});

      await viewPieceFromCommand({ ...target(plain.id), json: true }, deps);

      expect(rendered).toEqual([{ value: null, json: true }]);
    });
  });

  describe("renderPieceFromCommand()", () => {
    it("renders the piece's view as HTML", async () => {
      const card = await create(CARD, { title: "Rendered" });

      await renderPieceFromCommand(target(card.id), deps);

      expect(rendered).toEqual([{
        value: "<div><h1>Rendered</h1><p>tagged</p></div>",
        json: false,
      }]);
    });

    it("renders the HTML inside a JSON object under `json`", async () => {
      const card = await create(CARD, { title: "Rendered" });

      await renderPieceFromCommand({ ...target(card.id), json: true }, deps);

      expect(rendered).toEqual([{
        value: { html: "<div><h1>Rendered</h1><p>tagged</p></div>" },
        json: true,
      }]);
    });

    it("renders a placeholder for a piece with no view", async () => {
      const plain = await create(PLAIN, {});

      await renderPieceFromCommand(target(plain.id), deps);

      expect(values()).toEqual(["<piece has no UI>"]);
    });

    it("throws for a piece with no view under `json`, rendering nothing", async () => {
      const plain = await create(PLAIN, {});

      await expect(
        renderPieceFromCommand({ ...target(plain.id), json: true }, deps),
      ).rejects.toThrow(`Piece ${plain.id} has no UI`);
      expect(rendered).toEqual([]);
    });

    it("throws an error other than a missing view as it stands, rendering nothing", async () => {
      await expect(
        renderPieceFromCommand(target("fid1:refused"), {
          ...deps,
          loadPieces: () => Promise.reject(new Error("server unreachable")),
        }),
      ).rejects.toThrow("server unreachable");
      expect(rendered).toEqual([]);
    });
  });

  describe("linkPiecesFromCommand()", () => {
    it("links the source field into the target field and renders the link", async () => {
      const source = await create(CARD, { title: "Source", tags: ["a"] });
      const sink = await create(PLAIN, {});

      await linkPiecesFromCommand(
        target(),
        `${source.id}/tags`,
        `${sink.id}/names`,
        deps,
      );

      expect(values()).toEqual([
        `Linked ${source.id}/tags to ${sink.id}/names`,
      ]);
      expect(hints.join("\n")).toContain(
        `cf piece inspect --cell ${sink.id}`,
      );
      expect(await sink.result.get()).toEqual({ names: ["a"] });
    });

    it("throws for a target with no path, linking nothing", async () => {
      const source = await create(CARD, { title: "Source" });
      const sink = await create(PLAIN, {});

      await expect(
        linkPiecesFromCommand(target(), `${source.id}/tags`, sink.id, deps),
      ).rejects.toThrow(ValidationError);
      expect(rendered).toEqual([]);
    });

    it("throws for a SQLite source whose target has no path", async () => {
      const sink = await create(PLAIN, {});

      await expect(
        linkPiecesFromCommand(target(), "sqlite:/tmp/ref.db", sink.id, deps),
      ).rejects.toThrow("Target reference must include a path");
    });

    describe("a link that does not validate", () => {
      // Each case names an endpoint the link cannot use. The action reports
      // the refusal as a data error, and the stub exit throws in place of
      // ending the process.

      /** Runs the link and returns what it printed on its way to exit 1. */
      async function refusal(
        sourceRef: string,
        targetRef: string,
        options: { allowNonExisting?: boolean } = {},
      ): Promise<string> {
        const errors: string[] = [];
        const exits: number[] = [];
        await expect(
          linkPiecesFromCommand(
            { ...target(), ...options },
            sourceRef,
            targetRef,
            {
              ...deps,
              printError: (message) => errors.push(message),
              exit: (code) => {
                exits.push(code);
                throw new Error("exited");
              },
            },
          ),
        ).rejects.toThrow("exited");
        expect(exits).toEqual([1]);
        expect(rendered).toEqual([]);
        return errors.join("\n");
      }

      /** A document in the space that no pattern made. */
      async function plainDocument(): Promise<string> {
        const tx = runtime.edit();
        const cell = runtime.getCell<unknown>(
          space,
          "not-a-piece",
          undefined,
          tx,
        );
        cell.set({ names: ["x"] });
        await tx.commit().settled;
        const id = pieceId(cell);
        if (id === undefined) throw new Error("The document has no id.");
        return id;
      }

      it("reports a source that is not a piece", async () => {
        const plain = await plainDocument();
        const sink = await create(PLAIN, {});

        expect(await refusal(`${plain}/names`, `${sink.id}/names`)).toContain(
          `Source piece ${plain} does not have pattern`,
        );
      });

      it("reports a target that is not a piece", async () => {
        const source = await create(CARD, { title: "Source" });
        const plain = await plainDocument();

        expect(await refusal(`${source.id}/tags`, `${plain}/names`)).toContain(
          `Target piece ${plain} does not have pattern`,
        );
      });

      it("reports a source path the piece lacks, and hints at inspecting the piece", async () => {
        const source = await create(CARD, { title: "Source" });
        const sink = await create(PLAIN, {});

        expect(
          await refusal(`${source.id}/missing`, `${sink.id}/names`),
        ).toContain(
          `Source path "missing" does not exist on piece ${source.id}`,
        );
        expect(hints.join("\n")).toContain(
          `cf piece inspect --cell ${source.id}`,
        );
      });

      it("reports a source path that runs through a scalar", async () => {
        const source = await create(CARD, { title: "Source" });
        const sink = await create(PLAIN, {});

        expect(
          await refusal(`${source.id}/title/deeper`, `${sink.id}/names`),
        ).toContain(
          `Source path "title/deeper" does not exist on piece ${source.id}`,
        );
      });

      it("reports a target path the input does not hold yet", async () => {
        const source = await create(CARD, { title: "Source" });
        const sink = await create(PLAIN, {});

        expect(
          await refusal(`${source.id}/title`, `${sink.id}/names/0`),
        ).toContain(
          `Target path "names/0" does not exist on piece ${sink.id}`,
        );
      });

      // What the refusal of a path the input schema does not declare says.
      const SCHEMA_REFUSAL =
        'Cannot access path "elsewhere" - property "elsewhere" not found in ' +
        "the current pattern's input schema.";

      it("reports a target path the input schema has no place for", async () => {
        const source = await create(CARD, { title: "Source" });
        const sink = await create(PLAIN, {});

        const message = await refusal(
          `${source.id}/title`,
          `${sink.id}/elsewhere`,
        );
        expect(message).toContain(SCHEMA_REFUSAL);
        expect(message).not.toContain("does not exist on piece");
      });

      it("reports a target path the input schema has no place for under `allowNonExisting`", async () => {
        const source = await create(CARD, { title: "Source" });
        const sink = await create(PLAIN, {});

        expect(
          await refusal(`${source.id}/title`, `${sink.id}/elsewhere`, {
            allowNonExisting: true,
          }),
        ).toContain(SCHEMA_REFUSAL);
      });
    });
  });

  describe("mapSpaceFromCommand()", () => {
    // Registering a piece, and finding which registered pieces read which,
    // both take the space's default pattern, which these cases have no server
    // to compile. So the registry is the list each case names, and the reads
    // are the `[reader, source]` pairs it names.

    let registry: PieceController[];
    let reads: [PieceController, PieceController][];

    beforeEach(() => {
      registry = [];
      reads = [];
      pieces.getRegisteredPieces = () => Promise.resolve(registry);
      pieces.getReadingFrom = (cell) =>
        Promise.resolve(
          reads.filter(([reader]) => reader.id === pieceId(cell))
            .map(([, source]) => source.getCell()),
        );
      pieces.getReadByPieces = (cell) =>
        Promise.resolve(
          reads.filter(([, source]) => source.id === pieceId(cell))
            .map(([reader]) => reader.getCell()),
        );
    });

    it("renders each registered piece by its name, or by a short id where it has none, with what it reads and what reads it", async () => {
      const source = await create(CARD, { title: "Producer", tags: ["a"] });
      const sink = await create(PLAIN, {});
      const loner = await create(CARD, { title: "Loner" });
      registry = [loner, source, sink];
      reads = [[sink, source]];
      const sinkShort = `${sink.id.slice(0, 8)}...`;

      await mapSpaceFromCommand(target(), deps);

      const [map] = values();
      expect(map).toContain("=== Piece Space Map ===");
      expect(map).toContain(
        `📦 Producer [${source.id.slice(0, 8)}...${source.id.slice(-8)}]\n` +
          `  → read by:\n    • ${sinkShort}`,
      );
      expect(map).toContain(
        `📦 ${sinkShort}${sink.id.slice(-8)} [`,
      );
      expect(map).toContain("  ← reads from:\n    • Producer\n");
      expect(map).toContain(
        `📦 Loner [${loner.id.slice(0, 8)}...${loner.id.slice(-8)}]\n` +
          "  (no connections)\n",
      );
    });

    it("renders Graphviz DOT for `format` dot, with an edge from each source to its reader", async () => {
      const source = await create(CARD, { title: "Producer", tags: ["a"] });
      const sink = await create(PLAIN, {});
      registry = [source, sink];
      reads = [[sink, source]];

      await mapSpaceFromCommand({ ...target(), format: "dot" }, deps);

      const [dot] = values();
      expect(dot).toMatch(/^digraph PieceSpace \{/);
      expect(dot).toContain(`"${source.id}" [label="Producer\\n`);
      expect(dot).toContain(`"${sink.id}" [label="${sink.id.slice(0, 8)}...`);
      expect(dot).toContain(`"${source.id}" -> "${sink.id}";`);
      expect(dot).not.toContain(`"${sink.id}" -> "${source.id}";`);
    });
  });

  describe("listPieceVerbsFromCommand()", () => {
    it("renders a row per verb and points at the per-verb help", async () => {
      const card = await create(CARD, { title: "Verbs" });

      await listPieceVerbsFromCommand(target(card.id), deps);

      expect(values().join("\n")).toContain("addTag");
      expect(hints).toHaveLength(1);
      expect(hints[0]).toContain(`cf piece call --cell ${card.id} <verb>`);
    });

    it("renders the listing as one JSON document under `json`", async () => {
      const card = await create(CARD, { title: "Verbs" });

      await listPieceVerbsFromCommand({ ...target(card.id), json: true }, deps);

      expect(rendered).toHaveLength(1);
      expect(rendered[0].json).toBe(true);
      expect(JSON.stringify(rendered[0].value)).toContain('"addTag"');
      expect(hints).toEqual([]);
    });

    it("gives no per-verb hint for a piece with no verbs", async () => {
      const plain = await create(PLAIN, {});

      await listPieceVerbsFromCommand({ ...target(plain.id), all: true }, deps);

      expect(values()).toEqual(["<no callable verbs>"]);
      expect(hints).toEqual([]);
    });
  });

  describe("removePieceFromCommand()", () => {
    // Registering a piece takes the space's default pattern, which these
    // cases have no server to compile, so the registry is a set each case
    // fills.

    let registered: Set<string>;

    beforeEach(() => {
      registered = new Set();
      pieces.remove = (piece) => {
        expect(typeof piece).toBe("string");
        return Promise.resolve(registered.delete(String(piece)));
      };
    });

    it("removes the piece from the registry and renders its removal", async () => {
      const card = await create(CARD, { title: "Doomed" });
      registered.add(card.id);

      await removePieceFromCommand(target(card.id), deps);

      expect(values()).toEqual([`Removed piece ${card.id}`]);
      expect(registered.has(card.id)).toBe(false);
    });

    it("throws naming a piece the registry does not hold, rendering nothing", async () => {
      const card = await create(CARD, { title: "Unlisted" });

      await expect(removePieceFromCommand(target(card.id), deps)).rejects
        .toThrow(`Piece "${card.id}" not found`);
      expect(rendered).toEqual([]);
    });
  });

  describe("setPieceSlugFromCommand()", () => {
    it("points the slug at the piece and renders where it now leads", async () => {
      const card = await create(CARD, { title: "Slugged" });

      await setPieceSlugFromCommand(target(), "my-card", card.id, deps);

      expect(values()).toEqual([`Set slug my-card to ${card.id}`]);
      expect(hints.join("\n")).toContain(
        `http://localhost:9999/${space}/my-card`,
      );
    });
  });

  describe("setsrcFromCommand()", () => {
    const config = {
      apiUrl: "http://localhost:9999",
      space: "did:key:z6Mkspace",
      identity: "/nonexistent/keyfile",
      piece: "fid1:checked",
    };

    it("renders the check's summary under `check`, and applies nothing", async () => {
      const applied: string[] = [];

      await setsrcFromCommand({ check: true }, "./main.tsx", {
        ...deps,
        checkPieceSourceFromCommand: (_options, mainPath) =>
          Promise.resolve({
            config,
            report: {
              compatible: true,
              issues: {},
              candidate: { identity: "identity", symbol: "default" },
            },
            summary: `${mainPath} can replace the source`,
          }),
        applyPieceSourceCommandAction: (_options, mainPath) => {
          applied.push(mainPath);
          return Promise.resolve();
        },
      });

      expect(values()).toEqual(["./main.tsx can replace the source"]);
      expect(hints.join("\n")).toContain(
        "cf piece setsrc --cell fid1:checked ./main.tsx",
      );
      expect(applied).toEqual([]);
    });

    it("refuses under `check` the version options applying would refuse, checking nothing", async () => {
      const checked: string[] = [];

      await expect(
        setsrcFromCommand(
          { check: true, keepPrivate: true, indexVersion: false },
          "./main.tsx",
          {
            ...deps,
            checkPieceSourceFromCommand: (_options, mainPath) => {
              checked.push(mainPath);
              return Promise.reject(new Error("checked"));
            },
          },
        ),
      ).rejects.toThrow(/--no-index-version keeps none/);
      expect(checked).toEqual([]);
    });

    it("applies the source without `check`, and checks nothing", async () => {
      const applied: string[] = [];
      const checked: string[] = [];

      await setsrcFromCommand({}, "./main.tsx", {
        ...deps,
        checkPieceSourceFromCommand: (_options, mainPath) => {
          checked.push(mainPath);
          return Promise.reject(new Error("checked"));
        },
        applyPieceSourceCommandAction: (_options, mainPath) => {
          applied.push(mainPath);
          return Promise.resolve();
        },
      });

      expect(applied).toEqual(["./main.tsx"]);
      expect(checked).toEqual([]);
      expect(rendered).toEqual([]);
    });
  });

  describe("the piece the three source commands name, on a serving deployment", () => {
    it("prints the same piece id from `setsrc --json`, `getsrc --json` and `inspect --pattern-identity --json`, however the piece is addressed", async () => {
      const card = await create(CARD, { title: "Served" });
      const pattern = getPieceSourceSnapshot(card.getCell())!.pattern;
      // A second client of the same store, on a deployment that serves the
      // lifecycle verbs: `setsrc` goes out as the `setsrc` verb on its memory
      // session, which this stand-in answers as the serving side does, with
      // the receipt naming the piece the request named.
      const servedStorage = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const sent: Record<string, unknown>[] = [];
      const servedRuntime = new Runtime({
        apiUrl: new URL("http://localhost:9999"),
        storageManager: Object.assign(servedStorage, {
          serverFlags: () => Promise.resolve({ patternLifecycle: true }),
          runPatternLifecycle: (
            _space: unknown,
            verb: string,
            body: Record<string, unknown>,
          ) => {
            expect(verb).toBe("setsrc");
            sent.push(body);
            return Promise.resolve({
              pieceId: body.piece,
              pattern,
              revisionId: "revision-served",
              seq: 1,
              detachedOrigin: null,
            });
          },
        }),
        experimental: { serverExecution: true },
      });
      const servedPieces = new PiecesController(
        createSession({ identity: signer, spaceDid: space }),
        servedRuntime,
      );
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      const served = {
        ...deps,
        loadPieces: () => Promise.resolve(servedPieces),
      };
      try {
        await servedPieces.synced();
        const printed: Record<string, unknown[]> = {};
        for (const address of [card.id, `of:${card.id}`, `/of:${card.id}`]) {
          const options = {
            ...target(address),
            json: true,
            indexVersion: false,
          };
          const setsrcOut: string[] = [];
          await applyPieceSourceCommandAction(options, mainPath, {
            setPieceSourceFromCommand: (o, m, d) =>
              setPieceSourceFromCommand(o, m, {
                ...d,
                // The refresh asks the serving loop for the result, which
                // no loop runs here to answer.
                setPiecePattern: (config, entry, opts) =>
                  setPiecePattern(config, entry, opts, {
                    ...served,
                    pullServed: () => Promise.resolve(),
                  }),
              }),
            render: (message) => setsrcOut.push(message),
            hint: () => {},
            warn: () => {},
            setExitCode: () => {},
          });
          rendered = [];
          const outDir = await Deno.makeTempDir({ dir: directory });
          await savePiecePatternFromCommand(options, outDir, served);
          const getsrcOut = rendered.map((entry) => entry.value);
          rendered = [];
          await inspectPieceFromCommand(
            { ...options, patternIdentity: true },
            {
              readSourcePin: (config) => readSourcePin(config, served),
              render: (value, opts) =>
                rendered.push({ value, json: opts?.json === true }),
            },
          );
          const inspectOut = rendered.map((entry) => entry.value);
          printed[address] = [
            JSON.parse(setsrcOut[0]).piece,
            (getsrcOut[0] as { piece: string }).piece,
            (inspectOut[0] as { piece: string }).piece,
          ];
        }

        for (const address of Object.keys(printed)) {
          expect([address, printed[address]]).toEqual([
            address,
            [card.id, card.id, card.id],
          ]);
        }
        expect(sent).toHaveLength(3);
      } finally {
        await servedRuntime.dispose();
        await servedStorage.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("sends the update to the piece a value-link slot redirects to, and names that piece", async () => {
      const card = await create(CARD, { title: "Slotted" });
      const pattern = getPieceSourceSnapshot(card.getCell())!.pattern;
      const slot = runtime.getCell(space, "a slot to the card");
      const write = await runtime.editWithRetry((tx) =>
        slot.withTx(tx).set(card.getCell().getAsLink())
      );
      expect(write.error).toBeUndefined();
      await pieces.synced();
      const slotId = entityRefToString(slot.entityId);
      // As in the case above: a second client on a serving deployment, whose
      // stand-in session answers the `setsrc` verb, naming the piece sent.
      const servedStorage = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const sent: Record<string, unknown>[] = [];
      const servedRuntime = new Runtime({
        apiUrl: new URL("http://localhost:9999"),
        storageManager: Object.assign(servedStorage, {
          serverFlags: () => Promise.resolve({ patternLifecycle: true }),
          runPatternLifecycle: (
            _space: unknown,
            _verb: string,
            body: Record<string, unknown>,
          ) => {
            sent.push(body);
            return Promise.resolve({
              pieceId: body.piece,
              pattern,
              revisionId: "revision-served",
              seq: 1,
              detachedOrigin: null,
            });
          },
        }),
        experimental: { serverExecution: true },
      });
      const servedPieces = new PiecesController(
        createSession({ identity: signer, spaceDid: space }),
        servedRuntime,
      );
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      try {
        await servedPieces.synced();
        const out: string[] = [];

        await applyPieceSourceCommandAction(
          { ...target(slotId), json: true, indexVersion: false },
          mainPath,
          {
            setPieceSourceFromCommand: (o, m, d) =>
              setPieceSourceFromCommand(o, m, {
                ...d,
                setPiecePattern: (config, entry, opts) =>
                  setPiecePattern(config, entry, opts, {
                    ...deps,
                    loadPieces: () => Promise.resolve(servedPieces),
                    pullServed: () => Promise.resolve(),
                  }),
              }),
            render: (message) => out.push(message),
            hint: () => {},
            warn: () => {},
            setExitCode: () => {},
          },
        );

        expect(sent.map((body) => body.piece)).toEqual([card.id]);
        expect(JSON.parse(out[0]).piece).toBe(card.id);
      } finally {
        await servedRuntime.dispose();
        await servedStorage.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("sends `setsrc` and `follow` through a space slot to the user instance it redirects to, and records the version under that piece", async () => {
      // A slot in the space holding a link to the signer's user instance of a
      // piece whose space instance runs too: the two instances share an id,
      // so a request naming the id without the scope changes the wrong one.
      const pattern = await runtime.patternManager.compilePattern(CARD, {
        space,
      });
      const address = runtime.getCell(space, "a user piece behind a slot")
        .getAsNormalizedFullLink().id;
      const userCell = runtime.getCellFromEntityId(
        space,
        address,
        [],
        undefined,
        undefined,
        "user",
      );
      await runtime.runSynced(userCell, pattern, {});
      const id = pieceId(userCell);
      await runtime.runSynced(
        runtime.getCellFromEntityId(space, address),
        pattern,
        {},
      );
      const slot = runtime.getCell(space, "a slot to the user piece");
      const write = await runtime.editWithRetry((tx) =>
        slot.withTx(tx).set(userCell.getAsLink())
      );
      expect(write.error).toBeUndefined();
      await pieces.synced();
      const slotId = entityRefToString(slot.entityId);
      const ref = runtime.patternManager.getArtifactEntryRef(pattern)!;
      const servedStorage = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const sent: Record<string, unknown>[] = [];
      const servedRuntime = new Runtime({
        apiUrl: new URL("http://localhost:9999"),
        storageManager: Object.assign(servedStorage, {
          serverFlags: () =>
            Promise.resolve({
              patternLifecycle: true,
              patternLifecycleScopes: true,
              patternLifecycleOrigins: true,
            }),
          runPatternLifecycle: (
            _space: unknown,
            verb: string,
            body: Record<string, unknown>,
          ) => {
            sent.push({ verb, ...body });
            return Promise.resolve({
              pieceId: body.piece,
              pattern: ref,
              revisionId: "revision-served",
              seq: 1,
              detachedOrigin: null,
              origin: body.origin ?? null,
              ...(body.scope === undefined ? {} : { scope: body.scope }),
            });
          },
        }),
        experimental: { serverExecution: true },
      });
      const servedPieces = new PiecesController(
        createSession({ identity: signer, spaceDid: space }),
        servedRuntime,
      );
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      const refreshed: unknown[] = [];
      const served = {
        ...deps,
        loadPieces: () => Promise.resolve(servedPieces),
        pullServed: (_pieces: PiecesController, result: Cell<unknown>) => {
          refreshed.push(result.getAsNormalizedFullLink().scope ?? "space");
          return Promise.resolve();
        },
      };
      const config = {
        apiUrl: "http://localhost:9999",
        identity: "/nonexistent/keyfile",
        space,
        piece: slotId,
      };
      try {
        await servedPieces.synced();
        const recorded: string[] = [];

        const update = await setPiecePattern(
          config,
          { mainPath },
          { onDeployed: (deployed) => recorded.push(deployed.piece.id) },
          served,
        );
        await followPieceSource(config, `cf:of:${id}`, {}, served);

        expect(sent.map(({ verb, piece, scope }) => ({ verb, piece, scope })))
          .toEqual([
            { verb: "setsrc", piece: id, scope: "user" },
            { verb: "follow", piece: id, scope: "user" },
          ]);
        expect(update.pieceId).toBe(id);
        expect(recorded).toEqual([id]);
        expect(refreshed).toEqual(["user", "user"]);
      } finally {
        await servedRuntime.dispose();
        await servedStorage.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("sends neither `setsrc` nor `follow` through a slug, or a collection member, that reaches a piece in another space", async () => {
      // A piece here and a piece in another space at the same id: the slug's
      // resolution named the id alone, which the command reopened here.

      const pattern = await runtime.patternManager.compilePattern(CARD, {
        space,
      });
      const other = (await Identity.generate()).did();
      const address = runtime.getCell(space, "an id two spaces hold")
        .getAsNormalizedFullLink().id;
      const local = runtime.getCellFromEntityId(space, address);
      const foreign = runtime.getCellFromEntityId(other, address);
      await runtime.runSynced(local, pattern, {});
      await runtime.runSynced(foreign, pattern, {});
      expect(pieceId(foreign)).toBe(pieceId(local));
      const board = runtime.getCell(
        space,
        "a collection with a foreign member",
      );
      const write = await runtime.editWithRetry((tx) =>
        board.withTx(tx).set({ names: { "1": foreign } })
      );
      expect(write.error).toBeUndefined();
      await setSlugLink(pieces, "far", foreign);
      await setSlugLink(pieces, "top", board.key("names"));
      await pieces.synced();
      const servedStorage = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const sent: string[] = [];
      const servedRuntime = new Runtime({
        apiUrl: new URL("http://localhost:9999"),
        storageManager: Object.assign(servedStorage, {
          serverFlags: () =>
            Promise.resolve({
              patternLifecycle: true,
              patternLifecycleScopes: true,
              patternLifecycleOrigins: true,
            }),
          runPatternLifecycle: (_space: unknown, verb: string) => {
            sent.push(verb);
            return Promise.reject(new Error("no verb is sent here"));
          },
        }),
        experimental: { serverExecution: true },
      });
      const servedPieces = new PiecesController(
        createSession({ identity: signer, spaceDid: space }),
        servedRuntime,
      );
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      await Deno.writeTextFile(mainPath, CARD.files[0].contents);
      const served = {
        ...deps,
        loadPieces: () => Promise.resolve(servedPieces),
        pullServed: () => Promise.resolve(),
      };
      try {
        await servedPieces.synced();
        const failures: unknown[] = [];

        for (
          const address of [
            { piece: "far" },
            { piece: "top", piecePath: ["1"] },
          ]
        ) {
          const config = {
            apiUrl: "http://localhost:9999",
            identity: "/nonexistent/keyfile",
            space,
            ...address,
          };
          for (
            const work of [
              setPiecePattern(config, { mainPath }, {}, served),
              followPieceSource(config, `cf:of:${pieceId(local)}`, {}, served),
            ]
          ) {
            failures.push(await work.then(() => undefined, (error) => error));
          }
        }

        expect(sent).toEqual([]);
        expect(failures.map((failure) => [
          failure instanceof SlugResolutionError,
          (failure as SlugResolutionError).code,
        ])).toEqual(Array(4).fill([true, "other-space"]));
      } finally {
        await servedRuntime.dispose();
        await servedStorage.close();
        await Deno.remove(directory, { recursive: true });
      }
    });

    it("refuses `setsrc --check` as it refuses `setsrc`, served and in process, through a value-slot handle into another space, and neither piece changes", async () => {
      // The slot is a direct handle: it resolves as typed and opens the
      // foreign piece it holds a link to. The update refused it before
      // dispatch; the check opened it and judged it against this space.
      const pattern = await runtime.patternManager.compilePattern(CARD, {
        space,
      });
      const other = (await Identity.generate()).did();
      const address = runtime.getCell(space, "a slot target two spaces hold")
        .getAsNormalizedFullLink().id;
      const local = runtime.getCellFromEntityId(space, address);
      const foreign = runtime.getCellFromEntityId(other, address);
      await runtime.runSynced(local, pattern, {});
      await runtime.runSynced(foreign, pattern, {});
      const slot = runtime.getCell(space, "a slot into another space");
      const write = await runtime.editWithRetry((tx) =>
        slot.withTx(tx).set(foreign.getAsLink())
      );
      expect(write.error).toBeUndefined();
      await pieces.synced();
      const ref = runtime.patternManager.getArtifactEntryRef(pattern)!;
      const servedStorage = EmulatedStorageManager.connectTo(server, {
        as: signer,
      });
      const sent: string[] = [];
      const servedRuntime = new Runtime({
        apiUrl: new URL("http://localhost:9999"),
        storageManager: Object.assign(servedStorage, {
          serverFlags: () =>
            Promise.resolve({
              patternLifecycle: true,
              patternLifecycleScopes: true,
              patternLifecycleOrigins: true,
            }),
          runPatternLifecycle: (_space: unknown, verb: string) => {
            sent.push(verb);
            return Promise.reject(new Error("no verb is sent here"));
          },
        }),
        experimental: { serverExecution: true },
      });
      const servedPieces = new PiecesController(
        createSession({ identity: signer, spaceDid: space }),
        servedRuntime,
      );
      const directory = await Deno.makeTempDir();
      const mainPath = join(directory, "main.tsx");
      // A distinct candidate the piece's pattern accepts.
      await Deno.writeTextFile(
        mainPath,
        `${CARD.files[0].contents}\n// the candidate\n`,
      );
      const config = {
        apiUrl: "http://localhost:9999",
        identity: "/nonexistent/keyfile",
        space,
        piece: entityRefToString(slot.entityId),
      };
      try {
        await servedPieces.synced();
        const verdicts: Record<string, string> = {};
        const verdict = (work: Promise<unknown>) =>
          work.then(
            () => "passed",
            (error: Error) =>
              error.message.includes("redirects to a piece in space")
                ? "foreign"
                : `failed: ${error.message}`,
          );
        for (
          const [lane, laneDeps] of [
            ["served", {
              ...deps,
              loadPieces: () => Promise.resolve(servedPieces),
              pullServed: () => Promise.resolve(),
            }],
            ["in process", deps],
          ] as const
        ) {
          verdicts[`${lane} check`] = await verdict(
            checkPiecePattern(config, { mainPath }, {
              expectedPattern: ref,
            }, laneDeps),
          );
          verdicts[`${lane} setsrc`] = await verdict(
            setPiecePattern(config, { mainPath }, {
              expectedPattern: ref,
            }, laneDeps),
          );
        }

        expect(verdicts).toEqual({
          "served check": "foreign",
          "served setsrc": "foreign",
          "in process check": "foreign",
          "in process setsrc": "foreign",
        });
        expect(sent).toEqual([]);
        await pieces.synced();
        expect(getPieceSourceSnapshot(local)?.pattern).toEqual(ref);
        expect(getPieceSourceSnapshot(foreign)?.pattern).toEqual(ref);
      } finally {
        await servedRuntime.dispose();
        await servedStorage.close();
        await Deno.remove(directory, { recursive: true });
      }
    });
  });

  describe("untilInterrupted()", () => {
    /** A signal source that delivers `SIGINT` when the case says so. */
    function signalSource() {
      const listeners = new Set<() => void>();
      const signals: SignalListeners = {
        addSignalListener: (signal, listener) => {
          expect(signal).toBe("SIGINT");
          listeners.add(listener);
        },
        removeSignalListener: (signal, listener) => {
          expect(signal).toBe("SIGINT");
          listeners.delete(listener);
        },
      };
      const interrupt = () => {
        for (const listener of [...listeners]) listener();
      };
      return { signals, listeners, interrupt };
    }

    it("resolves at the next `SIGINT` and stops listening", async () => {
      const { signals, listeners, interrupt } = signalSource();
      let resolved = false;

      const interrupted = untilInterrupted(signals).then(() => {
        resolved = true;
      });
      await Promise.resolve();
      expect(resolved).toBe(false);
      expect(listeners.size).toBe(1);

      interrupt();
      await interrupted;
      expect(resolved).toBe(true);
      expect(listeners.size).toBe(0);
    });
  });
});
