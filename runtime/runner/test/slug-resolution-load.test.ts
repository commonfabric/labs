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
import type { Cell } from "../src/cell.ts";
import { entityIdFrom } from "../src/create-ref.ts";
import { rawMetaWriteAuthorization } from "../src/meta-seam.ts";
import { Runtime } from "../src/runtime.ts";
import {
  resolveSlugReference,
  SlugResolutionError,
} from "../src/slug-resolution.ts";
import { slugIdForSpace } from "../src/slugs.ts";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "../src/storage/v2-emulate.ts";

const signer = await Identity.fromPassphrase("slug resolution load");
const space = signer.did();

/** The member names of the collection, one item each. */
const MEMBERS = ["1", "2", "3"];

// The schema the slug's redirect carries: the collection as a map of items
// read by value, which is what a link to a typed position records.
const collectionSchema = {
  type: "object",
  additionalProperties: {
    type: "object",
    properties: { title: { type: "string" } },
  },
} as const satisfies JSONSchema;

describe("slug-resolution-load", () => {
  // A board a writer stored, whose collection names an item document for
  // each member, resolved by a reader that holds none of it.

  let server: MemoryV2Server.Server;
  let writer: Runtime;
  let reader: Runtime;
  let items: Cell<unknown>[];

  /** The ids of the documents the reader has received. */
  const arrived = new Set<string>();

  const newRuntime = (): Runtime =>
    new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: EmulatedStorageManager.connectTo(server, { as: signer }),
    });

  /** A document stamped as a piece, which is what the resolver reads. */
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

  const idOf = (cell: Cell<unknown>): string =>
    cell.getAsNormalizedFullLink().id;

  beforeEach(async () => {
    server = newLoopbackServer({ subscriptionRefreshDelayMs: 0 });
    writer = newRuntime();
    items = [];
    for (const member of MEMBERS) {
      items.push(
        await pieceDocument(`item-${member}`, { title: `Item ${member}` }),
      );
    }
    const board = await pieceDocument("board", {
      names: Object.fromEntries(
        MEMBERS.map((member, index) => [member, items[index]]),
      ),
    });
    const slugCell = writer.getCellFromEntityId(
      space,
      entityIdFrom(slugIdForSpace(space, "top")),
    );
    const committed = await writer.editWithRetry((tx) => {
      const slugWithTx = slugCell.withTx(tx);
      slugWithTx.setRawUntyped(
        board.withTx(tx).key("names").asSchema(collectionSchema)
          .getAsWriteRedirectLink({ base: slugWithTx, includeSchema: true }),
      );
    });
    expect(committed.error).toBeUndefined();
    await writer.storageManager.synced();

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

  describe("resolveSlugReference()", () => {
    it("returns the member a segment selects", async () => {
      const resolved = await resolveSlugReference(reader, space, "top", [
        "2",
        "title",
      ]);

      expect(idOf(resolved.piece)).toBe(idOf(items[1]));
      expect(resolved.pathAfter).toEqual(["title"]);
    });

    it("loads the member it resolves and none of the collection's others", async () => {
      await resolveSlugReference(reader, space, "top", ["2"]);
      await reader.storageManager.synced();

      expect(arrived.has(idOf(items[1]))).toBe(true);
      expect(arrived.has(idOf(items[0]))).toBe(false);
      expect(arrived.has(idOf(items[2]))).toBe(false);
    });

    it("loads none of the collection's members for a name it does not hold", async () => {
      await expect(resolveSlugReference(reader, space, "top", ["999999"]))
        .rejects.toThrow(SlugResolutionError);
      await reader.storageManager.synced();

      for (const item of items) expect(arrived.has(idOf(item))).toBe(false);
    });
  });
});
