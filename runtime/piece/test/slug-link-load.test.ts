import { expect } from "@std/expect";

import { createSession, Identity } from "@commonfabric/identity";
import type * as MemoryV2Server from "@commonfabric/memory/v2/server";
import { type Cell, type JSONSchema, Runtime } from "@commonfabric/runner";
import { rawMetaWriteAuthorization } from "@commonfabric/runner/meta-seam";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "@commonfabric/runner/storage/cache.deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { PiecesController } from "../src/ops/pieces-controller.ts";
import {
  readSlugBinding,
  resolvePieceReference,
  setSlugLink,
} from "../src/slugs.ts";

const signer = await Identity.fromPassphrase("slug link load");

/** The member names of the collection, one item each. */
const MEMBERS = ["1", "2", "3"];

// The schema of the position a slug is bound to: the collection as a map of
// items read by value, which is what the cell at a result path carries.
const collectionSchema = {
  type: "object",
  additionalProperties: {
    type: "object",
    properties: { title: { type: "string" } },
  },
} as const satisfies JSONSchema;

describe("slug-link-load", () => {
  // A board a writer stored, whose collection names an item document for
  // each member, bound to a name by a client that holds none of it.

  let server: MemoryV2Server.Server;
  let writer: Runtime;
  let reader: Runtime;
  let pieces: PiecesController;
  let board: Cell<unknown>;
  let items: Cell<unknown>[];

  /** The ids of the documents the reader has received. */
  const arrived = new Set<string>();

  const newRuntime = (): Runtime =>
    new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: EmulatedStorageManager.connectTo(server, { as: signer }),
    });

  const idOf = (cell: Cell<unknown>): string =>
    cell.getAsNormalizedFullLink().id;

  /** The collection as the reader addresses it, under its value schema. */
  const collection = (): Cell<unknown> =>
    reader.getCellFromLink(board.getAsNormalizedFullLink())
      .key("names").asSchema(collectionSchema) as Cell<unknown>;

  beforeEach(async () => {
    server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
    writer = newRuntime();
    const space = await writer.createSpace();

    /** A document stamped as a piece, which is what the resolvers read. */
    const pieceDocument = async (
      cause: string,
      content: unknown,
    ): Promise<Cell<unknown>> => {
      const cell = writer.getCell(space, { space, random: cause });
      const committed = await writer.editWithRetry((tx) => {
        const withTx = cell.withTx(tx);
        withTx.set(content);
        withTx.setMetaRaw(
          "patternIdentity",
          { identity: `pattern-${cause}`, symbol: "default" },
          rawMetaWriteAuthorization,
        );
      });
      expect(committed.error).toBeUndefined();
      return cell;
    };

    items = [];
    for (const member of MEMBERS) {
      items.push(
        await pieceDocument(`item-${member}`, { title: `Item ${member}` }),
      );
    }
    board = await pieceDocument("board", {
      names: Object.fromEntries(
        MEMBERS.map((member, index) => [member, items[index]]),
      ),
    });
    // A name the writer bound, for a reader that has loaded nothing of it.
    const writerPieces = new PiecesController(
      createSession({ identity: signer, spaceDid: space }),
      writer,
    );
    await writerPieces.synced();
    await setSlugLink(
      writerPieces,
      "bound",
      board.key("names").asSchema(collectionSchema) as Cell<unknown>,
    );
    await writer.storageManager.synced();

    reader = newRuntime();
    pieces = new PiecesController(
      createSession({ identity: signer, spaceDid: space }),
      reader,
    );
    await pieces.synced();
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

  describe("setSlugLink()", () => {
    it("loads none of the members of the collection it binds a name to", async () => {
      await setSlugLink(pieces, "top", collection());
      await reader.storageManager.synced();

      for (const item of items) expect(arrived.has(idOf(item))).toBe(false);
    });

    it("binds a name that resolves to the member a segment selects", async () => {
      await setSlugLink(pieces, "top", collection());

      const resolved = await resolvePieceReference(pieces, "top", [
        "2",
        "title",
      ]);
      expect(`of:${resolved.piece}`).toBe(idOf(items[1]));
      expect(resolved.pathAfter).toEqual(["title"]);
    });
  });

  describe("readSlugBinding()", () => {
    it("loads none of the members of the collection a name is bound to", async () => {
      expect(await readSlugBinding(pieces, "bound")).toMatch(/ piece$/);
      await reader.storageManager.synced();
      for (const item of items) expect(arrived.has(idOf(item))).toBe(false);
    });
  });
});
