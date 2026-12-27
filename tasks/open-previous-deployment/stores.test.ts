// deno-lint-ignore no-external-import -- Deno's own SQLite needs no download.
import { DatabaseSync } from "node:sqlite";

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { Folder } from "./run.ts";
import { grantRecord, queueState } from "./stores.ts";

describe("stores", () => {
  describe("queueState()", () => {
    it("names the spaces of the calls that wait", async () => {
      const path = await Deno.makeTempDir();
      try {
        const folder = new Folder(path, new Map([["ab".repeat(32), "orders"]]));
        const spaces = `${folder.deployment}/data/spaces`;
        await Deno.mkdir(spaces, { recursive: true });
        {
          using store = new DatabaseSync(`${spaces}/catalog.sqlite`);
          store.exec("CREATE TABLE rule_queue(id, consumer, source)");
          store.prepare("INSERT INTO rule_queue VALUES (7, ?, ?)").run(
            new Uint8Array(32).fill(0xcd),
            new Uint8Array(32).fill(0xab),
          );
        }
        expect(queueState(folder)).toEqual([
          "rule_queue: 1 rows",
          "  id 7, consumer cdcdcdcdcdcd, source abababababab (orders)",
        ]);
      } finally {
        await Deno.remove(path, { recursive: true });
      }
    });

    it("says why the catalog cannot be read", () => {
      const [line] = queueState(new Folder("/no/such/folder"));
      expect(line).toMatch(/^The catalog cannot be read: ./);
    });
  });

  describe("grantRecord()", () => {
    it("encodes a version, a tag and a map of five fields", () => {
      const record = new TextDecoder("latin1").decode(grantRecord("did:x"));
      expect(record.slice(0, 3)).toBe("\u0001\u0000\u2026");
      expect(record).toContain("\u00a4kind\u00a4send");
      expect(record).toContain("\u00a4user\u00a5did:x");
      expect(record.endsWith("\u00a8deadline\u00c0")).toBe(true);
    });
  });
});
