import { expect } from "@std/expect";
import { dirname, fromFileUrl, join } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import { Database } from "jsr:@db/sqlite@0.13.0";

import { sha256 } from "@commonfabric/content-hash";
import { type FabricValue, taggedHashStringOf } from "@commonfabric/data-model";
import { jsonFromFabricValue } from "@commonfabric/data-model/codecs";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { SigningKey } from "../../row-client/src/identity/mod.ts";
import { TransitionFailure } from "../mod.ts";
import { rehearse } from "../rehearsal.ts";
import { loadProbe } from "../src/load-probe.ts";
import { buildServer } from "../src/native.ts";
import { submit } from "../src/target.ts";

/** A local argument with both comment layouts and two untrusted lookalikes. */
function fixture(path: string) {
  const db = new Database(path);
  const schema = { type: "object", properties: { title: { type: "string" } } };
  const link = (id: string) => ({ "/": { "link@1": { id, path: [] } } });
  try {
    db.exec(
      "CREATE TABLE revision(branch TEXT,id TEXT,scope_key TEXT,seq INTEGER,op_index INTEGER,op TEXT,data TEXT,commit_seq INTEGER)",
    );
    const stmt = db.prepare(
      "INSERT INTO revision VALUES ('',?,'space',1,0,'set',?,1)",
    );
    try {
      const put = (id: string, value: FabricValue) =>
        stmt.run(id, jsonFromFabricValue(value));
      const piece = {
        patternIdentity: { identity: "fixture" },
        schema,
        argument: link("state"),
        value: { $UI: true },
      };
      put("result", piece);
      put("other", { ...piece, patternIdentity: { identity: "other" } });
      put("topic/1", { ...piece, schema: { type: "boolean" } });
      put("state", {
        value: {
          createdByName: "Example",
          title: "Private title",
          body: "Private body",
          comments: [link("reply"), { body: "Inline", authorName: "Other" }],
        },
      });
      put("reply", {
        value: { body: "Secret reply", author: { name: "Reader" } },
      });
    } finally {
      stmt.finalize();
    }
  } finally {
    db.close();
  }
  return [{
    kind: "topic-view",
    state: "view" as const,
    pattern: "fixture",
    schemaHash: taggedHashStringOf(schema),
  }];
}

describe("rehearse()", () => {
  let dir: string;
  let build: Awaited<ReturnType<typeof buildServer>>;
  beforeAll(async () => {
    dir = Deno.makeTempDirSync();
    build = await buildServer(dir, true);
  });
  afterAll(() => Deno.removeSync(dir, { recursive: true }));
  for (const extension of [".sqlite", ".sqlite.gz"]) {
    it(
      "preserves a `" + extension +
        "` source and separates missing labels from signed synthetic writes",
      async () => {
        const root = Deno.makeTempDirSync();
        try {
          const plain = join(root, "source.sqlite");
          const file = join(root, "source" + extension);
          const scratch = join(root, "scratch");
          Deno.mkdirSync(scratch);
          const catalog = fixture(plain);
          if (file !== plain) {
            await (await Deno.open(plain)).readable.pipeThrough(
              new CompressionStream("gzip"),
            ).pipeTo((await Deno.create(file)).writable);
            Deno.removeSync(plain);
          }
          const before = sha256(Deno.readFileSync(file)).toHex();
          const owner = join(dir, "owner");
          const member = join(dir, "member");
          Deno.writeFileSync(owner, new Uint8Array(32).fill(1));
          Deno.writeFileSync(member, new Uint8Array(32).fill(2));
          const report = await rehearse(file, scratch, 1, {
            compiled: build,
            inventory: {
              legacy: "example",
              owner,
              member,
              bindings: [],
              catalog,
            },
          });
          expect(report.integrity).toEqual({
            before,
            after: before,
            sidecars: false,
          });
          expect(sha256(Deno.readFileSync(file)).toHex()).toBe(before);
          expect(report.scan.documents).toBe(5);
          expect(report.tables.revision).toBe(5);
          expect(report.scan.topics.missingLabels).toBe(1);
          expect(report.scan.comments.missingLabels).toBe(2);
          expect(report.scan.linked).toBe(1);
          expect(report.scan.inline).toBe(1);
          expect(report.actual.compared).toBe(false);
          expect(report.actual.dispositions).toEqual({
            topics: "empty-unlabeled-held-for-LIFE-34",
            comments: "empty-unlabeled-held-for-LIFE-34",
          });
          expect(report.actual.reads.cold50.rows).toBe(0);
          expect(report.rowsPerSecond).toBeGreaterThan(0);
          const load = report.synthetic!;
          expect(load.topics.carried).toBe(1);
          expect(load.comments.carried).toBe(2);
          expect(load.parity.map((v) => [v.matches, v.differences])).toEqual([
            [12, 0],
            [12, 0],
            [3, 0],
          ]);
          expect(load.entitiesPerSecond).toBeGreaterThan(0);
          expect(load.databaseBytes).toBeGreaterThan(0);
          expect(load.reads.cold50.rows).toBe(1);
          expect(load.reads.warm50.rows).toBe(1);
          expect(JSON.stringify(report)).not.toMatch(
            /Private|Secret|Example|did:|source\.sqlite/,
          );
          expect(Array.from(Deno.readDirSync(scratch))).toEqual([]);
          expect(Array.from(Deno.readDirSync(root), (e) => e.name).sort())
            .toEqual(["scratch", "source" + extension]);
        } finally {
          Deno.removeSync(root, { recursive: true });
        }
      },
    );
  }
  async function strict(file: string, inventory: string, ...extra: string[]) {
    const result = await new Deno.Command(Deno.execPath(), {
      args: [
        "run",
        "--config",
        fromFileUrl(new URL("../../../deno.jsonc", import.meta.url)),
        "-A",
        "--frozen",
        fromFileUrl(new URL("../rehearsal.ts", import.meta.url)),
        "--snapshot",
        file,
        "--inventory",
        inventory,
        "--require-actual-carry",
        "--json",
        ...extra,
      ],
      env: { CARGO_TARGET_DIR: dirname(dirname(build.binary)) },
    }).output();
    const report = JSON.parse(new TextDecoder().decode(result.stdout));
    return { report, code: result.code };
  }

  it("exits unsuccessfully when only the synthetic workload carries rows in strict mode", async () => {
    const file = join(dir, "strict.sqlite");
    const catalog = fixture(file);
    const inventory = join(dir, "strict.json");
    const owner = join(dir, "strict-owner");
    const member = join(dir, "strict-member");
    Deno.writeFileSync(owner, new Uint8Array(32).fill(1));
    Deno.writeFileSync(member, new Uint8Array(32).fill(2));
    Deno.writeTextFileSync(
      inventory,
      JSON.stringify({
        legacy: "example",
        owner,
        member,
        bindings: [],
        catalog,
      }),
    );
    const { report, code } = await strict(file, inventory);
    expect(report.actual.compared).toBe(false);
    expect(report.synthetic.compared).toBe(true);
    expect(code).toBe(1);
    expect(report.strict.missing).toEqual(["topics", "comments"]);
  });

  it("requires actual comments even when the topic comparison succeeds", async () => {
    const file = join(dir, "topics-only.sqlite");
    const inventory = join(dir, "topics-only.json");
    const owner = join(dir, "probe-owner");
    const member = join(dir, "probe-member");
    const seed = new Uint8Array(32).fill(1);
    const other = new Uint8Array(32).fill(2);
    Deno.writeFileSync(owner, seed);
    Deno.writeFileSync(member, other);
    const size = { length: 10, blank: false, trimmed: false };
    const data = await loadProbe(
      file,
      [{
        title: size,
        author: size,
        body: size,
        comments: [],
      }],
      new SigningKey(seed),
      new SigningKey(other),
    );
    Deno.writeTextFileSync(
      inventory,
      JSON.stringify({ owner, member, ...data }),
    );
    const { report, code } = await strict(file, inventory);
    expect(report.actual.topics.carried).toBe(1);
    expect(report.actual.comments.carried).toBe(0);
    expect(report.actual.dispositions).toEqual({
      topics: "compared",
      comments: "empty",
    });
    expect(report.strict.missing).toEqual(["comments"]);
    expect(code).toBe(1);
    const exception = await strict(
      file,
      inventory,
      "--allow-empty-kind",
      "comments",
    );
    expect(exception.report.strict).toEqual({
      allowedEmpty: ["comments"],
      missing: [],
    });
    expect(exception.code).toBe(0);
  });

  it("checks a two-part continuation and parent references through signed views within the topic limit", async () => {
    const root = Deno.makeTempDirSync();
    try {
      const file = join(root, "public.sqlite");
      const owner = join(root, "owner");
      const member = join(root, "member");
      const scratch = join(root, "scratch");
      Deno.mkdirSync(scratch);
      const seed = new Uint8Array(32).fill(1);
      const other = new Uint8Array(32).fill(2);
      Deno.writeFileSync(owner, seed);
      Deno.writeFileSync(member, other);
      const size = { length: 10, blank: false, trimmed: false };
      const thread = {
        title: size,
        author: size,
        body: { ...size, length: 65537 },
        comments: [{ author: size, body: { ...size, trimmed: true } }],
      };
      const fixture = await loadProbe(
        file,
        [thread, thread],
        new SigningKey(seed),
        new SigningKey(other),
      );
      const report = await rehearse(file, scratch, 1, {
        compiled: build,
        inventory: { owner, member, ...fixture },
      });
      expect(report.synthetic).toBeUndefined();
      expect(report.actual.compared).toBe(true);
      expect(report.actual.dispositions).toEqual({
        topics: "compared",
        comments: "compared",
      });
      expect(report.actual.topics.carried).toBe(1);
      expect(report.actual.topics.reasons.limit).toBe(1);
      expect(report.actual.comments.carried).toBe(1);
      expect(report.actual.comments.reasons["missing-reference"]).toBe(1);
      expect(report.actual.parity.map((v) => [v.matches, v.fields])).toEqual([
        [7, { text: 1 }],
        [7, { text: 1 }],
        [2, {}],
      ]);
      expect(Array.from(Deno.readDirSync(scratch))).toEqual([]);
    } finally {
      Deno.removeSync(root, { recursive: true });
    }
  });

  it("resubmits the same event once on backpressure and reports a second busy response", async () => {
    const sent: string[] = [];
    const waits: number[] = [];
    const id = "01".repeat(32);
    const result = await submit({
      invoke(wire, clientEventId) {
        sent.push(clientEventId + wire.toHex());
        return Promise.resolve({
          kind: "busy" as const,
          clientEventId,
          retryAfterMs: sent.length === 1 ? 0 : 1000,
        });
      },
    }, {
      kind: "event",
      clientEventId: id,
      space: id,
      instance: id,
      planHash: id,
      handler: 0,
      createdAtMs: 0,
      arguments: new Uint8Array(),
      sessionValues: new Uint8Array(),
      dependencies: [],
    }, (ms) => waits.push(ms));
    expect(sent).toHaveLength(2);
    expect(sent[1]).toBe(sent[0]);
    expect(waits).toEqual([0]);
    expect(result).toEqual({
      kind: "busy",
      clientEventId: id,
      retryAfterMs: 1000,
    });
  });

  it("removes partial copies and refuses uncheckpointed inputs", async () => {
    const root = Deno.makeTempDirSync();
    try {
      const scratch = join(root, "scratch");
      Deno.mkdirSync(scratch);
      const file = join(root, "broken.sqlite.gz");
      Deno.writeTextFileSync(file, "broken");
      await expect(rehearse(file, scratch)).rejects.toBeInstanceOf(
        TransitionFailure,
      );
      const plain = join(root, "source.sqlite");
      fixture(plain);
      Deno.writeTextFileSync(plain + "-wal", "pending");
      await expect(rehearse(plain, scratch)).rejects.toBeInstanceOf(
        TransitionFailure,
      );
      expect(Deno.readTextFileSync(plain + "-wal")).toBe("pending");
      expect(Array.from(Deno.readDirSync(scratch))).toEqual([]);
    } finally {
      Deno.removeSync(root, { recursive: true });
    }
  });
});
