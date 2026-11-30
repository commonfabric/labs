import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { JSONSchema } from "../src/builder/types.ts";
import { type Cell, isCell } from "../src/cell.ts";
import type { RuntimeProgram } from "../src/harness/types.ts";
import { getMetaLink, parseLink } from "../src/link-utils.ts";
import { getResultCellWithSourceSchema } from "../src/piece-helpers.ts";
import { Runtime } from "../src/runtime.ts";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "../src/storage/v2-emulate.ts";

const signer = await Identity.fromPassphrase("unread reference load");
const space = signer.did();

/** The names the spawn handler is sent, one child each. */
const NAMES = ["a", "b", "c"];

const IMPORTS =
  "import { computed, Default, handler, OpaqueCell, pattern, Stream, " +
  "Writable, WriteonlyCell } from 'commonfabric';";

// A child whose result links on to an argument document and a derived one, so
// a load that reads a child reads more than the two documents its link's
// chain passes through.
const CHILD = [
  "const Child = pattern<{ label: string }, { label: string; shown: string }>(",
  "  ({ label }) => ({ label, shown: computed(() => label + '!') }),",
  ");",
];

/**
 * A board whose `spawn` handler files a child under its name in a map the
 * handler holds write-only. The map's entries are declared `entries`, or
 * `handlerEntries` where the handler declares them, and the map is held in an
 * internal cell or, with `held`, in the argument. With `published`, the result holds the map
 * as `names`, for a reader to read; without, it holds the map as `held`, an
 * opaque reference, so that nothing but the handler's binding reads the map.
 */
const mapBoard = (
  entries: "unknown" | "OpaqueCell<unknown>",
  published: boolean,
  { held = "internal", handlerEntries = entries }: {
    held?: "internal" | "argument";
    handlerEntries?: "unknown" | "OpaqueCell<unknown>";
  } = {},
): RuntimeProgram => ({
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      IMPORTS,
      ...CHILD,
      `type Names = Record<string, ${entries}>;`,
      "const spawn = handler<",
      "  { n: string },",
      `  { names: WriteonlyCell<Default<Record<string, ${handlerEntries}>, {}>> }`,
      ">(({ n }, { names }) => {",
      "  names.key(n).set(Child({ label: n }) as any);",
      "});",
      "export default pattern<",
      held === "internal"
        ? "  { seed?: string },"
        : "  { names?: Writable<Default<Names, {}>> },",
      published
        ? "  { names: Names; spawn: Stream<{ n: string }> }"
        : "  { held: OpaqueCell<Names>; spawn: Stream<{ n: string }> }",
      held === "internal" ? ">(() => {" : ">(({ names }) => {",
      held === "internal"
        ? "  const names = new Writable<Names>({}).for('names');"
        : "",
      published
        ? "  return { names, spawn: spawn({ names }) };"
        : "  return { held: names as any, spawn: spawn({ names }) };",
      "});",
    ].join("\n"),
  }],
});

// A board whose result lists a row for each child, carrying the child as an
// opaque reference beside a copy of its label.
const ROW_BOARD: RuntimeProgram = {
  main: "/main.tsx",
  files: [{
    name: "/main.tsx",
    contents: [
      IMPORTS,
      ...CHILD,
      "type Row = {",
      "  label: string;",
      "  topic: OpaqueCell<{ label: string; shown: string }>;",
      "};",
      "const spawn = handler<{ n: string }, { rows: Writable<Row[]> }>(",
      "  ({ n }, { rows }) => {",
      "    rows.push({ label: n, topic: Child({ label: n }) as any });",
      "  },",
      ");",
      "export default pattern<",
      "  { seed?: string },",
      "  { rows: Row[]; spawn: Stream<{ n: string }> }",
      ">(() => {",
      "  const rows = new Writable<Row[]>([]).for('rows');",
      "  return { rows, spawn: spawn({ rows }) };",
      "});",
    ].join("\n"),
  }],
};

/** The documents one child's reference passes through and reaches. */
type ChildDocuments = {
  /** The document the reference names, which links on to the result. */
  slot: string;

  /** The child's result document, where the reference's chain ends. */
  result: string;

  /** The child's argument document, which only a read of the child reaches. */
  argument: string;
};

describe("unread-reference-load", () => {
  let server: MemoryV2Server.Server;
  let writer: Runtime;
  let reader: Runtime;

  /** The ids of the documents the reader has received. */
  const arrived = new Set<string>();

  const newRuntime = (): Runtime =>
    new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: EmulatedStorageManager.connectTo(server, { as: signer }),
    });

  beforeEach(() => {
    server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
    writer = newRuntime();
    reader = newRuntime();
    arrived.clear();
    reader.storageManager.subscribe({
      next(notification) {
        if (notification.type !== "reset" && "changes" in notification) {
          for (const change of notification.changes) {
            arrived.add(change.address.id);
          }
        }
        return undefined;
      },
    });
  });

  afterEach(async () => {
    await reader.dispose();
    await writer.dispose();
    await server.close();
  });

  /**
   * Runs `program` as the writer, sends its `spawn` each of `NAMES`, and
   * returns the board with the documents of each child, found from
   * `referenceOf`, the position holding the child's reference.
   */
  const spawned = async (
    program: RuntimeProgram,
    referenceOf: (board: Cell<any>, index: number) => Cell<unknown>,
  ): Promise<{ board: Cell<any>; children: ChildDocuments[] }> => {
    const compiled = await writer.patternManager.compilePattern(program, {
      space,
    });
    const board = writer.getCell<any>(space, "unread reference board");
    {
      const tx = writer.edit();
      writer.run(tx, compiled, {}, board);
      expect((await tx.commit().settled).error).toBeUndefined();
    }
    await board.pull();
    for (const n of NAMES) {
      const tx = writer.edit();
      board.withTx(tx).key("spawn").send({ n });
      expect((await tx.commit().settled).error).toBeUndefined();
      await writer.idle();
    }
    await board.pull();
    await writer.idle();
    await writer.storageManager.synced();
    const children = NAMES.map((_, index) => {
      const reference = referenceOf(board, index);
      const slot = parseLink(reference.getRaw(), reference)!;
      const result = writer.getCellFromLink({ ...slot, schema: undefined })
        .resolveAsCell();
      return {
        slot: slot.id,
        result: result.getAsNormalizedFullLink().id,
        argument: getMetaLink(result, "argument")!.id,
      };
    });
    return { board, children };
  };

  /** The position of the map entry for the child at `index`. */
  const mapEntry =
    (held: (board: Cell<any>) => Cell<any>) =>
    (board: Cell<any>, index: number) =>
      held(board).resolveAsCell().asSchema(undefined).key(NAMES[index]);

  /** The map of a board that publishes it. */
  const publishedMap = (board: Cell<any>) => board.key("names");

  /** The map of a board whose result holds it as an opaque reference. */
  const heldMap = (board: Cell<any>) => board.key("held");

  /** The `topic` position of the row for the child at `index`. */
  const rowTopic = (board: Cell<any>, index: number) =>
    board.key("rows").key(index).resolveAsCell().asSchema(undefined)
      .key("topic");

  /** Loads the board as the reader under `schema`. */
  const load = async (board: Cell<any>, schema: JSONSchema) => {
    const cell = reader.getCellFromLink(
      board.getAsNormalizedFullLink(),
      schema,
    );
    await cell.sync();
    await reader.storageManager.synced();
  };

  /** Starts the board as the reader, as an open of a stored piece does. */
  const start = async (board: Cell<any>) => {
    const cell = reader.getCellFromLink({
      ...board.getAsNormalizedFullLink(),
      schema: undefined,
    });
    await cell.sync();
    await reader.start(cell);
    await reader.idle();
    await reader.storageManager.synced();
    return cell;
  };

  /** A schema for a board's `names` whose entries are `entry`. */
  const namesSchema = (entry: JSONSchema): JSONSchema => ({
    type: "object",
    properties: {
      names: { type: "object", additionalProperties: entry },
    },
  });

  //
  // A load under a schema the reader supplies
  //

  describe("under a schema that types a map's entries `unknown`", () => {
    it("loads the documents each entry's link passes through", async () => {
      const { board, children } = await spawned(
        mapBoard("unknown", true),
        mapEntry(publishedMap),
      );
      await load(board, namesSchema({ type: "unknown" }));

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(true);
        expect(arrived.has(child.result)).toBe(true);
      }
    });

    it("loads nothing past the document an entry's link ends at", async () => {
      const { board, children } = await spawned(
        mapBoard("unknown", true),
        mapEntry(publishedMap),
      );
      await load(board, namesSchema({ type: "unknown" }));

      for (const child of children) {
        expect(arrived.has(child.argument)).toBe(false);
      }
    });
  });

  describe("under a schema that declares a map's entries opaque", () => {
    it("loads none of the documents an entry links to", async () => {
      const { board, children } = await spawned(
        mapBoard("OpaqueCell<unknown>", true),
        mapEntry(publishedMap),
      );
      await load(board, namesSchema({ type: "unknown", asCell: ["opaque"] }));

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(false);
        expect(arrived.has(child.result)).toBe(false);
      }
    });
  });

  //
  // A start of a stored piece
  //

  describe("a start of a piece whose result holds opaque references", () => {
    it("loads none of the documents a row's reference links to", async () => {
      const { board, children } = await spawned(ROW_BOARD, rowTopic);
      await start(board);

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(false);
        expect(arrived.has(child.result)).toBe(false);
      }
    });

    it("loads none of the documents a published map's entries link to", async () => {
      const { board, children } = await spawned(
        mapBoard("OpaqueCell<unknown>", true),
        mapEntry(publishedMap),
      );
      await start(board);

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(false);
        expect(arrived.has(child.result)).toBe(false);
      }
    });

    it("leaves a reader of a reference the child it names", async () => {
      const { board } = await spawned(ROW_BOARD, rowTopic);
      const started = await start(board);
      const topic = started.key("rows").key(0).key("topic").asSchema({
        type: "object",
        properties: { label: { type: "string" }, shown: { type: "string" } },
      });
      await topic.pull();

      expect(topic.get()).toEqual({ label: "a", shown: "a!" });
    });
  });

  describe("a read of a piece through its stored result schema", () => {
    /** The board as a reader holding only what setup stored reads it. */
    const storedView = async (board: Cell<any>) => {
      const document = reader.getCellFromLink({
        ...board.getAsNormalizedFullLink(),
        schema: undefined,
      });
      await document.sync();
      return getResultCellWithSourceSchema(document);
    };

    it("loads none of the documents a row's reference links to", async () => {
      const { board, children } = await spawned(ROW_BOARD, rowTopic);
      const view = await storedView(board);
      await view.sync();
      await reader.storageManager.synced();

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(false);
        expect(arrived.has(child.result)).toBe(false);
      }
    });

    it("returns each row's label beside a reference to its topic", async () => {
      const { board } = await spawned(ROW_BOARD, rowTopic);
      const view = await storedView(board);
      const rows = await view.key("rows").pull() as {
        label: string;
        topic: unknown;
      }[];

      expect(rows.map((row) => row.label)).toEqual(NAMES);
      for (const row of rows) expect(isCell(row.topic)).toBe(true);
    });
  });

  describe("a start of a piece whose handler holds a map write-only", () => {
    it("loads none of the documents an entry the handler types `unknown` links to", async () => {
      // The cell holding the map declares its entries opaque, so only the
      // handler's own declaration could have a load follow them.

      const { board, children } = await spawned(
        mapBoard("OpaqueCell<unknown>", false, { handlerEntries: "unknown" }),
        mapEntry(heldMap),
      );
      await start(board);

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(false);
        expect(arrived.has(child.result)).toBe(false);
      }
    });

    it("loads none of the documents an opaque entry links to", async () => {
      const { board, children } = await spawned(
        mapBoard("OpaqueCell<unknown>", false),
        mapEntry(heldMap),
      );
      await start(board);

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(false);
        expect(arrived.has(child.result)).toBe(false);
      }
    });

    it("loads none of the documents a map in the argument links to", async () => {
      const { board, children } = await spawned(
        mapBoard("OpaqueCell<unknown>", true, { held: "argument" }),
        mapEntry(publishedMap),
      );
      await start(board);

      for (const child of children) {
        expect(arrived.has(child.slot)).toBe(false);
        expect(arrived.has(child.result)).toBe(false);
      }
    });

    it("loads the document the handler writes", async () => {
      const { board } = await spawned(
        mapBoard("OpaqueCell<unknown>", false),
        mapEntry(heldMap),
      );
      const map = heldMap(board).resolveAsCell().getAsNormalizedFullLink().id;
      await start(board);

      expect(arrived.has(map)).toBe(true);
    });
  });
});
