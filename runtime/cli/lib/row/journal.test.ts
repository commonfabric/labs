import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  encodeMessage,
  type EventMessage,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { didFromDigest } from "../../../row-client/src/identity/mod.ts";
import { rowAddress, rowName } from "./address.ts";
import { EventJournal } from "./journal.ts";

const principal = didFromDigest(new Uint8Array(32));
const binding = { origin: "https://example.org", principal, server: principal };
const event: EventMessage = {
  kind: "event",
  clientEventId: "aa".repeat(16),
  space: "00".repeat(32),
  instance: "bb".repeat(32),
  handler: 1,
  planHash: "cc".repeat(32),
  createdAtMs: 123,
  arguments: Uint8Array.of(1, 2),
  sessionValues: new Uint8Array(),
  dependencies: [],
};
const target = rowName(
  rowAddress("cf://example.org/" + principal),
  event.instance,
  ["add"],
);

describe("journal", () => {
  it("publishes only complete private records and recovers identical bytes after restart", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const journal = new EventJournal(dir);
      expect(await journal.listPendingJournalEntries()).toEqual([]);
      await Deno.writeTextFile(join(dir, "abandoned.tmp"), "{");
      const entry = await journal.record(binding, event, target, "add", []);
      const path = join(dir, event.clientEventId + ".json");
      const info = await Deno.stat(path);
      if (info.mode !== null) expect(info.mode & 0o777).toBe(0o600);
      const restarted = new EventJournal(dir);
      expect(await restarted.listPendingJournalEntries()).toEqual([entry]);
      expect((await restarted.recoverJournalEntry(event.clientEventId)).wireHex)
        .toBe(encodeMessage(event).toHex());
      await restarted.settle(event.clientEventId);
      expect(await journal.listPendingJournalEntries()).toEqual([]);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
  it("refuses unsafe IDs and wire images that disagree with their metadata", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const journal = new EventJournal(dir);
      await expect(journal.recoverJournalEntry("../other")).rejects.toThrow(
        "Invalid journal ID",
      );
      const entry = await journal.record(binding, event, target, "add", []);
      await Deno.writeTextFile(
        join(dir, event.clientEventId + ".json"),
        JSON.stringify({ ...entry, createdAtMs: 456 }),
      );
      await expect(journal.recoverJournalEntry(event.clientEventId)).rejects
        .toThrow("Invalid journal event");
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
