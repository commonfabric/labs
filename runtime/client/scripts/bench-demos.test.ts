import { expect } from "@std/expect";
import { resolve } from "@std/path";

import { isObjectNotArray } from "@commonfabric/js-values/types";
import { describe, it } from "@commonfabric/test-support/test";

import { didFromDigest } from "../src/identity/mod.ts";
import {
  encodeMessage,
  type FrameMessage,
  FrameWriter,
} from "../src/protocol/mod.ts";
import { chatLayout, messages, roomRows } from "./bench-chat.ts";
import { discussion, mentionTarget, switches } from "./bench-discussion.ts";
import { core, entries } from "./bench-fixtures.ts";
import { checkEnvironment, installed } from "./bench-installed.ts";
import {
  directorySizes,
  fixtureResources,
  parseRss,
  resourceTable,
  rssBytes,
  runResources,
} from "./bench-resources.ts";
import {
  aggregate,
  appendHistory,
  compare,
  previous,
  readHistory,
  summarize,
  targetFor,
} from "./bench-stats.ts";
import { checkTopic } from "./bench-topics.ts";
import type { SnapshotTopic } from "../bench/bench-topics-snapshot.ts";
import { wireReply } from "./bench-wire.ts";

const canWrite = (await Deno.permissions.query({ name: "write" })).state ===
  "granted";

describe("bench-demos", () => {
  describe("published shell inputs", () => {
    const space = "cf://watershed.saga-castor.ts.net/" +
      didFromDigest(new Uint8Array(32));
    const address = space + "/cfrow1:" + "11".repeat(32);
    const target = {
      app: "board",
      entry: "ui.tsx",
      addressHash:
        "1a8bf24e52842a21f9a068a139b0dba91103eba0d8653f2172bf0b749ee2eca5",
    };
    const plan_hash = "22".repeat(32);
    const lineage = "33".repeat(32);
    const description = { address, plan_hash, lineage, everyone: "writer" };
    const source = {
      address: space,
      plan_hash,
      status: "found",
      entry: target.entry,
      revision: 1,
      modules: { "ui.tsx": "export {}" },
      lock: JSON.stringify({ lineage }),
    };
    function capture(desc = description, src: unknown = source) {
      const files: Record<string, string> = {
        "board.addr": desc.address,
        "board.desc": JSON.stringify(desc),
        "board.source": JSON.stringify(src),
      };
      return installed(target, (name) => files[name]);
    }
    it("refuses inherited server settings, including new overrides", () => {
      checkEnvironment(["HOME", "TOPICS_CF", "CHAT_CF"]);
      for (
        const variable of [
          "CF_DATA_DIR",
          "CF_LISTEN",
          "CF_SIGNING_SEED_FILE",
          "CF_NEW_SETTING",
        ]
      ) {
        expect(() => checkEnvironment(["HOME", variable])).toThrow(variable);
      }
    });
    it("accepts the named installation and its saved source", () => {
      expect(capture().plan).toBe(plan_hash);
    });
    it("rejects a second instance of the same plan in the same space", () => {
      expect(() =>
        capture({
          ...description,
          address: space + "/cfrow1:" + "44".repeat(32),
        })
      ).toThrow();
    });
    it("rejects a different role, plan, entry, space or lineage", () => {
      expect(() => capture({ ...description, everyone: "reader" })).toThrow();
      for (
        const change of [{ plan_hash: lineage }, { entry: "main.tsx" }, {
          address: space + "/other",
        }, { lock: JSON.stringify({ lineage: plan_hash }) }]
      ) {
        expect(() => capture(description, { ...source, ...change })).toThrow();
      }
    });
    it("rejects missing entries and module paths outside the capture", () => {
      expect(() => capture(description, { ...source, modules: {} })).toThrow();
      expect(() =>
        capture(description, {
          ...source,
          modules: { ...source.modules, "../outside.ts": "" },
        })
      ).toThrow();
    });
  });
  const pattern = "patterns/apps/topics/ui.tsx";
  describe("Topics discussions", () => {
    const author = { name: "Taylor" };
    function topic(numericId: number): SnapshotTopic {
      return {
        numericId,
        id: "top/" + numericId,
        title: "Meeting",
        body: "Agenda " + numericId,
        author,
        confidentiality: "public",
        comments: [],
        links: [],
        mentions: [],
      };
    }

    it("selects the Topics application entry for compilation", () => {
      expect(entries.topics).toBe(
        resolve(core, "../../patterns/apps/topics/ui.tsx"),
      );
    });

    it("switches between populated discussions in the activity window", () => {
      const topics = [topic(1), topic(2), topic(3), topic(4)];
      const reply = { author, body: "A reply" };
      topics[0].comments = [reply, reply, reply];
      topics[1].comments = [reply];
      topics[3].comments = [
        reply,
        { author, body: "  Last reply " },
        { ...reply, removedAt: "today" },
      ];
      const [a, b] = switches(topics, [2, 3, 4]);
      expect(a.numericId).toBe(4);
      expect(b.numericId).toBe(2);
      expect(discussion(a)).toEqual({
        heading: "#4 Meeting",
        body: "Agenda 4",
        count: 2,
        last: "Last reply",
      });
    });

    it("rejects an activity window with fewer than two live discussions", () => {
      const topics = [topic(1), topic(2)];
      expect(() => switches(topics, [1, 2])).toThrow();
      topics[0].comments.push({ author, body: "Live" });
      topics[1].comments.push({ author, body: "Gone", removedAt: "today" });
      expect(() => switches(topics, [1, 2])).toThrow();
    });

    it("rejects duplicate or unknown activity entries", () => {
      const topics = [topic(1), topic(2)];
      topics[0].comments.push({ author, body: "Live" });
      expect(() => switches(topics, [1, 1])).toThrow();
      expect(() => switches(topics, [1, 3])).toThrow();
    });

    it("opens a searchable mention from the first 50 filings", () => {
      const topics = Array.from({ length: 51 }, (_, i) => topic(i + 1));
      topics[0].mentions = ["top/2"];
      const { target, matches } = mentionTarget(topics, topics[0]);
      expect(target.numericId).toBe(3);
      expect(matches).toContain(target.numericId);
      topics[0].mentions = topics.slice(1, 50).map((t) => t.id);
      expect(() => mentionTarget(topics, topics[0])).toThrow();
    });
  });

  describe("wireReply()", () => {
    it("waits through a peer follow frame for the selection receipt", async () => {
      const frame: FrameMessage = {
        kind: "frame",
        seq: 1n,
        plans: new Uint8Array(),
        identifiers: new Uint8Array(),
        labels: new Uint8Array(),
        deltas: [{
          subId: 1,
          positions: { space: 1n },
          delta: Uint8Array.of(7),
        }],
        outcomes: [],
      };
      const receipt = encodeMessage({
        ...frame,
        seq: 2n,
        deltas: [],
        outcomes: [{
          clientEventId: "ab",
          kind: "committed",
          generation: 1n,
          positions: { space: 1n },
          result: { kind: "value", value: { kind: "unit" } },
          minted: [],
        }],
      });
      const replies = [encodeMessage(frame), receipt];
      const response = await wireReply(() => Promise.resolve(replies.shift()!));
      expect(response.reply).toEqual(receipt);
    });
  });

  describe("roomRows()", () => {
    it("seeds one conversation and no fabricated provider instances", () => {
      const catalog = roomRows(false);
      expect(catalog.map((r) => r.relation)).toEqual([
        "members",
        "cards",
        "cards",
        "cards",
        "cards",
        "cards",
      ]);
      for (const row of catalog) {
        expect(row.fields.room).toBe("studio");
        expect(row.fields.item).toBeUndefined();
      }
      const rows = roomRows(true);
      const messages = rows.filter((r) => r.relation === "messages");
      expect(messages.length).toBe(32);
      expect(messages.filter((r) => r.fields.card).length).toBe(5);
      expect(messages[31].fields.root).toEqual({ ref: messages[30].id });
    });
  });

  describe("messages()", () => {
    /** Checks both sides of each reference against the expected room sequence. */
    function checkRoom(
      size: number,
      partitions: [string, string, number][],
    ) {
      const rows = messages(size);
      expect(rows.length).toBe(size * 2);
      let index = 0;
      for (const [bodyRelation, messageRelation, end] of partitions) {
        for (; index < end; index++) {
          const body = rows[index * 2];
          const message = rows[index * 2 + 1];
          const id = "body" + index;
          expect(body.relation).toBe(bodyRelation);
          expect(body.id).toBe(id);
          expect(body.fields.text).toBe("Message " + (index + 1));
          expect(message.relation).toBe(messageRelation);
          expect(message.fields.sent).toBe(index);
          expect(message.fields.room).toBe("studio");
          expect(message.fields.body).toEqual({ ref: id });
        }
      }
      expect(index).toBe(size);
    }

    it("keeps 9,000 archived and 1,000 recent messages in one room", () => {
      checkRoom(10000, [
        ["oldBodies0", "history0", 3000],
        ["oldBodies1", "history1", 6000],
        ["oldBodies2", "history2", 9000],
        ["bodies", "messages", 10000],
      ]);
    });

    it("keeps the entire 60-message quick fixture in the active timeline", () => {
      checkRoom(60, [["bodies", "messages", 60]]);
    });
  });

  describe("directorySizes()", { ignore: !canWrite }, () => {
    it("returns zero counts for an empty tree", async () => {
      const dir = await Deno.makeTempDir();
      try {
        await Deno.mkdir(resolve(dir, "empty"));
        expect(await directorySizes(dir)).toEqual({
          dbBytes: 0,
          walBytes: 0,
          totalDirBytes: 0,
          fileCount: 0,
        });
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });

    it("counts nested databases and sidecars once and skips symbolic links", async () => {
      const dir = await Deno.makeTempDir();
      try {
        const shard = "spaces/data/ab/cd/";
        await Deno.mkdir(resolve(dir, shard), { recursive: true });
        const files = {
          "index.db": 1,
          "catalog.sqlite3": 2,
          [shard + "space.sqlite"]: 4,
          [shard + "space.sqlite-wal"]: 8,
          [shard + "space.sqlite-shm"]: 16,
          "index.db-wal": 32,
          "records.log": 64,
          "archive.db.bak": 128,
          "empty": 0,
        };
        for (const [name, length] of Object.entries(files)) {
          await Deno.writeFile(resolve(dir, name), new Uint8Array(length));
        }
        await Deno.symlink(dir, resolve(dir, "loop"));
        await Deno.symlink(resolve(dir, "index.db"), resolve(dir, "alias.db"));
        expect(await directorySizes(dir)).toEqual({
          dbBytes: 7,
          walBytes: 56,
          totalDirBytes: 255,
          fileCount: 9,
        });
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });

  describe("parseRss()", () => {
    it("converts one whitespace-padded KiB count to bytes", () => {
      expect(parseRss("   12345\n")).toBe(12345 * 1024);
      expect(parseRss("1")).toBe(1024);
    });

    it("returns `null` for missing, invalid or ambiguous samples", () => {
      for (
        const value of [
          "",
          "  ",
          "0",
          "-1",
          "1.5",
          "42 KB",
          "1\n2",
          "1e4",
          "99999999999999",
        ]
      ) {
        expect(parseRss(value)).toBeNull();
      }
    });
  });

  const canRun =
    Deno.permissions.querySync({ name: "run" }).state === "granted";
  describe("rssBytes()", {
    ignore: !canRun || !["darwin", "linux"].includes(Deno.build.os),
  }, () => {
    it("reads a live PID and returns `null` for a reaped child", async () => {
      expect(await rssBytes(Deno.pid)).toBeGreaterThan(0);
      const child = new Deno.Command("true").spawn();
      await child.status;
      expect(await rssBytes(child.pid)).toBeNull();
    });
  });

  describe("runResources()", () => {
    const MiB = 1024 ** 2;
    const prepared = {
      dbBytes: MiB,
      walBytes: 0,
      totalDirBytes: MiB + 10,
      fileCount: 2,
    };
    const sampled = {
      dbBytes: MiB,
      walBytes: 1024,
      totalDirBytes: MiB + 1034,
      fileCount: 3,
    };
    const servers = [
      { phase: "seed", startRssBytes: 2 * MiB, endRssBytes: null },
      { phase: "server", startRssBytes: 3 * MiB, endRssBytes: 9 * MiB },
      { phase: "browser.0ms", startRssBytes: null, endRssBytes: 4 * MiB },
    ];
    const home = fixtureResources(prepared, servers, sampled);
    const full = {
      schemaVersion: 1,
      layers: "both",
      quick: false,
      snapshot: { digest: "a", count: 4222, pattern },
      rttMs: 0,
      resources: runResources({ home }),
    };

    it("takes the maximum across restarts and counts each fixture once", () => {
      const chat = fixtureResources(prepared, [{
        phase: "server",
        startRssBytes: 12 * MiB,
        endRssBytes: 5 * MiB,
      }], prepared);
      const run = runResources({ home, "chat.scale.10000": chat });
      expect(run.fixtures.home).toEqual({
        prepared,
        ...sampled,
        servers,
        startRssBytes: 2 * MiB,
        peakRssBytes: 9 * MiB,
        endRssBytes: 4 * MiB,
      });
      expect(run.totals).toEqual({
        peakRssBytes: 12 * MiB,
        prepared: {
          dbBytes: 2 * MiB,
          walBytes: 0,
          totalDirBytes: 2 * MiB + 20,
          fileCount: 4,
        },
        dbBytes: 2 * MiB,
        walBytes: 1024,
        totalDirBytes: 2 * MiB + 1044,
        fileCount: 5,
      });
    });

    it("prints unavailable memory and zero WAL distinctly", () => {
      const note = fixtureResources(prepared, [{
        phase: "server",
        startRssBytes: null,
        endRssBytes: null,
      }], prepared);
      const resources = runResources({ note });
      expect(resources.totals.peakRssBytes).toBeNull();
      const table = resourceTable({ ...full, resources }, []);
      expect(table).toContain("Memory & Database Size");
      expect(table).toContain("Peak RSS (MiB)");
      expect(table).toContain("End RSS (MiB)");
      expect(table).toMatch(/note +- +- +1.00 MiB +0 B +1.00 MiB/);
    });

    it("prints signed size changes only against matching runs", () => {
      const old = {
        ...home,
        peakRssBytes: 8 * MiB,
        endRssBytes: 6 * MiB,
        ...prepared,
      };
      const prior = { ...full, resources: runResources({ home: old }) };
      const table = resourceTable(full, [
        { ...full, backfill: true },
        { ...full, quick: true },
        { ...full, layers: "server" },
        { ...full, rttMs: [0, 50] },
        { ...full, mbps: 15 },
        { ...full, resources: undefined },
        prior,
      ]);
      expect(table).toContain("9.00 (+1.00 MiB)");
      expect(table).toContain("4.00 (-2.00 MiB)");
      expect(table).toContain("1.00 MiB (0 B)");
      expect(table).toContain("1.0 KiB (+1.0 KiB)");
      expect(table).toMatch(/Overall +9.00 \(\+1.00 MiB\)/);
    });

    it("matches generated boards independently and keeps partial totals separate", () => {
      const generated = "topics.scale.100";
      const current = {
        ...full,
        resources: runResources({
          topics: home,
          [generated]: home,
          "chat.scale.10000": home,
        }),
      };
      const old = { ...home, peakRssBytes: MiB };
      const prior = {
        ...full,
        snapshot: { digest: "b", count: 4222, pattern },
        resources: runResources({
          topics: old,
          [generated]: old,
          "chat.scale.10000": old,
        }),
      };
      const table = resourceTable(current, [prior]);
      expect(table.match(/\+8.00 MiB/g)).toHaveLength(1);
      expect(table).toMatch(/topics\.scale\.100 +9.00 \(\+8.00 MiB\)/);
      const partial = {
        ...full,
        chatScale10000: chatLayout,
        resources: runResources({ "chat.scale.10000": old }),
      };
      expect(resourceTable(current, [partial]).match(/\+8.00 MiB/g))
        .toHaveLength(1);
    });

    it("round-trips resources alongside timing-only JSONL records", {
      ignore: !canWrite,
    }, async () => {
      const path = await Deno.makeTempFile();
      try {
        const timing = { medianMs: 10, p95Ms: 20 };
        const legacy = {
          schemaVersion: 1,
          quick: false,
          layers: "both",
          rttMs: 0,
          server: { "home.read": timing },
        };
        await appendHistory(path, legacy);
        await appendHistory(path, full);
        const rows = await readHistory(path);
        expect(rows).toEqual([legacy, full]);
        expect(resourceTable(full, [rows[0]])).toBe(resourceTable(full, []));
        const prior = previous(
          rows.reverse(),
          "server.home.read",
          false,
          full.snapshot,
        );
        expect(prior).toEqual(timing);
        expect(compare("server.home.read", timing, prior).deltaMs).toBe(0);
      } finally {
        await Deno.remove(path);
      }
    });
  });

  describe("summarize()", () => {
    it("uses numeric order and keeps repeated observations", () => {
      expect(summarize([11, 2, 2, 0, 9])).toEqual({ medianMs: 2, p95Ms: 11 });
    });

    it("averages the two middle samples and selects the nearest rank for p95", () => {
      const values = Array.from({ length: 20 }, (_, index) => 20 - index);
      expect(summarize(values)).toEqual({ medianMs: 10.5, p95Ms: 19 });
      expect(summarize([...values, 31])).toEqual({ medianMs: 11, p95Ms: 20 });
    });

    it("returns the sole observation for a single sample", () => {
      expect(summarize([0.125])).toEqual({ medianMs: 0.125, p95Ms: 0.125 });
    });

    it("throws on missing or nonfinite observations", () => {
      expect(() => summarize([])).toThrow();
      expect(() => summarize([1, NaN, 2])).toThrow();
      expect(() => summarize([Infinity])).toThrow();
    });
  });

  describe("aggregate()", () => {
    const sample = (ms: number) => ({
      ms,
      sentBytes: 2,
      payloadBytes: 10 + ms,
    });

    it("counts whole bursts separately from their individual durable commits", () => {
      const result = aggregate([
        { settle: sample(30), commit: [1, 1, 28].map(sample) },
        { settle: sample(80), commit: [3, 18, 59].map(sample) },
      ]);
      expect(result.settle).toEqual({
        samples: 2,
        medianMs: 55,
        p95Ms: 80,
        minMs: 30,
        avgMs: 55,
        p75Ms: 80,
        maxMs: 80,
        sentBytes: 2,
        payloadBytes: 65,
      });
      expect(result.commit).toEqual({
        samples: 6,
        medianMs: 10.5,
        p95Ms: 59,
        minMs: 1,
        avgMs: 110 / 6,
        p75Ms: 28,
        maxMs: 59,
        sentBytes: 2,
        payloadBytes: 20.5,
      });
    });

    it("throws on empty bursts or mismatched event counts", () => {
      const one = { commit: [sample(1)] };
      const two = { commit: [sample(2), sample(3)] };
      expect(() => aggregate([{ commit: [] }])).toThrow();
      expect(() => aggregate([one, two])).toThrow();
      expect(() => aggregate([two, one])).toThrow();
    });

    it("throws when an endpoint is missing from either iteration", () => {
      const settle = sample(4);
      const burst = { settle, commit: [sample(1), sample(3)] };
      expect(() => aggregate([{ settle }, burst])).toThrow();
      expect(() => aggregate([burst, { settle }])).toThrow();
    });

    it("computes independent medians for time, sent bytes and transfers", () => {
      const result = aggregate([
        {
          cold: {
            ms: 12,
            sentBytes: 4,
            payloadBytes: 50,
            http: { jsBytes: 600, wasmBytes: 700, totalInitialBytes: 1400 },
          },
        },
        {
          cold: {
            ms: 8,
            sentBytes: 5,
            payloadBytes: 80,
            http: { jsBytes: 900, wasmBytes: 500, totalInitialBytes: 1500 },
          },
        },
        {
          cold: {
            ms: 15,
            sentBytes: 8,
            payloadBytes: 70,
            http: { jsBytes: 300, wasmBytes: 800, totalInitialBytes: 1200 },
          },
        },
      ]);
      expect(result.cold).toEqual({
        samples: 3,
        medianMs: 12,
        p95Ms: 15,
        minMs: 8,
        avgMs: 35 / 3,
        p75Ms: 15,
        maxMs: 15,
        sentBytes: 5,
        payloadBytes: 70,
        jsBytes: 600,
        wasmBytes: 700,
        totalInitialBytes: 1400,
      });
    });
  });

  describe("checkTopic()", () => {
    it("requires the same minted reference in the expected direction", () => {
      const id = "a1".repeat(32);

      /** Encodes a list placement and a single backlink field. */
      function delivery(mode: "insert" | "remove" | "support"): FrameMessage {
        const w = new FrameWriter("payload");
        w.u32(1);
        w.u8(3);
        w.u32(1);
        w.u32(8);
        w.u32(1);
        w.u32(mode === "remove" ? 3 : 2);
        w.u8(1);
        w.bytes(Uint8Array.fromHex(id));
        w.u32(0);
        w.u8(mode === "support" ? 4 : 2);
        w.bytes(Uint8Array.fromHex(id));
        if (mode === "support") w.u32(7);
        w.bool(false);
        w.u32(1);
        w.u32(1);
        w.bool(true);
        w.bool(false);
        w.bool(true);
        w.u8(3);
        w.f64(17);
        w.u32(0);
        w.u32(0);
        if (mode === "remove") {
          w.u8(0);
          w.bytes(Uint8Array.fromHex(id));
        }
        return {
          kind: "frame",
          seq: 2n,
          plans: new Uint8Array(),
          identifiers: new Uint8Array(),
          labels: new Uint8Array(),
          outcomes: [],
          deltas: [{ subId: 1, positions: { space: 1n }, delta: w.finish() }],
        };
      }

      const frame = delivery("insert");
      checkTopic(frame, 8, id, { 1: 17 });
      for (const mode of ["remove", "support"] as const) {
        expect(() => checkTopic(delivery(mode), 8, id, { 1: 17 })).toThrow();
      }
      expect(() => checkTopic(frame, 9, id, { 1: 17 })).toThrow();
      expect(() => checkTopic(frame, 8, "b2".repeat(32), { 1: 17 })).toThrow();
      expect(() => checkTopic(frame, 8, id, { 1: 18 })).toThrow();
      expect(() => checkTopic({ ...frame, deltas: [] }, 8, id, { 1: 17 }))
        .toThrow();
    });
  });

  describe("previous()", () => {
    const snapshot = { digest: "a", count: 4222, pattern };
    const full = { schemaVersion: 1, quick: false, snapshot };
    const timing = { medianMs: 20, p95Ms: 35 };

    it("matches the 10,000-message timeline only when its partitions agree", () => {
      const layout = { history: [3000, 3000, 3000], recent: 1000 };
      const row = {
        ...full,
        server: {
          "chat.scale.10000.read": timing,
          "chat.scale.300.read": timing,
        },
        browser: { "0ms.chat.scale.10000.send.ack": timing },
      };
      const matching = {
        ...row,
        chatScale10000: { recent: 1000, history: [3000, 3000, 3000] },
      };
      const other = [
        row,
        { ...row, chatScale10000: { history: [3000, 3000], recent: 4000 } },
        {
          ...row,
          chatScale10000: { history: [2500, 3500, 3000], recent: 1000 },
        },
        {
          ...row,
          chatScale10000: { history: [3000, 3000, 3000], recent: 999 },
        },
      ];
      for (
        const key of [
          "server.chat.scale.10000.read",
          "browser.0ms.chat.scale.10000.send.ack",
        ]
      ) {
        expect(previous(other, key, false, snapshot, layout)).toBeUndefined();
        expect(previous([matching], key, false, snapshot)).toBeUndefined();
        expect(previous([...other, matching], key, false, snapshot, layout))
          .toEqual(
            timing,
          );
      }
      expect(
        previous([row], "server.chat.scale.300.read", false, snapshot, layout),
      )
        .toEqual(timing);
    });

    it("finds compatible endpoints in the initial record across a partial stress run", async () => {
      const [initial] = await readHistory(
        resolve(
          import.meta.dirname!,
          "../../core/workloads/demo-timings.jsonl",
        ),
      );
      const board = initial.snapshot;
      if (
        !isObjectNotArray(board) || typeof board.digest !== "string" ||
        typeof board.count !== "number"
      ) throw new Error("Missing initial Topics snapshot");
      const identity = { digest: board.digest, count: board.count, pattern };
      const stress = { ...full, server: { "chat.scale.10000.read": timing } };
      for (const layer of ["server", "browser"]) {
        const metrics = initial[layer];
        if (!isObjectNotArray(metrics)) {
          throw new Error("Missing initial metrics");
        }
        expect(Object.keys(metrics).length).toBeGreaterThan(0);
        for (const [name, value] of Object.entries(metrics)) {
          const key = layer + "." + name;
          const prior = previous([stress, initial], key, false, identity);
          if (
            key.startsWith("server.topics.") ||
            (layer === "browser" && name.includes(".topics."))
          ) {
            expect(prior).toBeUndefined();
            continue;
          }
          expect(prior).toEqual(value);
          if (!isObjectNotArray(value) || typeof value.medianMs !== "number") {
            throw new Error("Missing median in the initial demo record");
          }
          const slower = value.medianMs * 2 + 30;
          const result = compare(
            key,
            { medianMs: slower, p95Ms: slower },
            prior,
          );
          expect(result.regression).toBe(true);
        }
      }
      expect(
        previous([initial], "server.chat.scale.10000.read", false, identity),
      )
        .toBeUndefined();
    });

    it("keeps navigation distinct from new references for matching patterns", async () => {
      const [initial, stress] = await readHistory(
        resolve(
          import.meta.dirname!,
          "../../core/workloads/demo-timings.jsonl",
        ),
      );
      const board = stress.snapshot;
      if (
        !isObjectNotArray(board) || typeof board.digest !== "string" ||
        typeof board.count !== "number"
      ) {
        throw new Error("Missing stress snapshot");
      }
      const identity = { digest: board.digest, count: board.count, pattern };
      const history = [stress, initial].map((row) => {
        if (!isObjectNotArray(row.snapshot)) throw new Error("Missing board");
        return { ...row, snapshot: { ...row.snapshot, pattern } };
      });
      for (
        const endpoint of [
          "crossref",
          "backlink",
          "comment.peer",
          "scale.1000.search",
        ]
      ) {
        expect(
          previous(history, "browser.0ms.topics." + endpoint, false, identity),
        ).toBeDefined();
      }
      for (
        const key of [
          "server.topics.add",
          "server.topics.comment",
          "server.topics.scale.100.reference",
          "browser.0ms.topics.reference.ack",
        ]
      ) {
        expect(previous(history, key, false, identity)).toBeUndefined();
      }
    });

    it("separates Topics application timings for exports and generated boards", () => {
      const run = {
        ...full,
        snapshot: { digest: snapshot.digest, count: snapshot.count },
        browser: { "0ms.topics.switchWarm": timing },
        server: { "topics.scale.100.search": timing },
      };
      for (
        const key of [
          "browser.0ms.topics.switchWarm",
          "server.topics.scale.100.search",
        ]
      ) {
        expect(previous([run], key, false, snapshot)).toBeUndefined();
        expect(previous([{ ...run, snapshot }], key, false, snapshot))
          .toEqual(timing);
      }
    });

    it("matches generated Topics boards by size independently of the snapshot", () => {
      const row = {
        ...full,
        server: { "topics.scale.10000.search": timing },
        browser: { "0ms.topics.scale.10000.cold": timing },
      };
      const other = { digest: "b", count: 100, pattern };
      for (
        const key of [
          "server.topics.scale.10000.search",
          "browser.0ms.topics.scale.10000.cold",
        ]
      ) {
        expect(previous([row], key, false, other)).toEqual(timing);
        expect(previous([row], key.replace("10000", "100"), false, other))
          .toBeUndefined();
      }
    });

    it("keeps timings at a limited download rate apart from the others", () => {
      const key = "browser.50ms-15mbps.topics.search";
      const row = { ...full, browser: { "50ms-15mbps.topics.search": timing } };
      expect(previous([row], key, false, snapshot)).toEqual(timing);
      expect(previous([row], "browser.50ms.topics.search", false, snapshot))
        .toBeUndefined();
      expect(previous([row], key, false, { ...snapshot, digest: "other" }))
        .toBeUndefined();
    });

    it("returns `undefined` for a generated Topics board of another shape", () => {
      const key = "server.topics.scale.100.search";
      const row = { ...full, server: { "topics.scale.100.search": timing } };
      const shaped = { ...snapshot, generated: "a" };
      expect(previous([row], key, false, shaped)).toBeUndefined();
      expect(previous([{ ...row, snapshot: shaped }], key, false, shaped))
        .toEqual(timing);
      expect(
        previous([{ ...row, snapshot: shaped }], key, false, {
          ...shaped,
          generated: "b",
        }),
      ).toBeUndefined();
    });

    it("requires both the snapshot digest and row count for Topics", () => {
      const row = {
        ...full,
        server: { "topics.search": timing },
        browser: { "50ms.topics.cold": timing },
      };
      for (const key of ["server.topics.search", "browser.50ms.topics.cold"]) {
        expect(previous([row], key, false, snapshot)).toEqual(timing);
        expect(previous([row], key, false, { ...snapshot, digest: "b" }))
          .toBeUndefined();
        expect(previous([row], key, false, { ...snapshot, count: 42 }))
          .toBeUndefined();
      }
    });

    it("skips backfills even when they are the latest or only sample", () => {
      const key = "server.home.commit";
      const row = { ...full, server: { "home.commit": timing } };
      const backfill = {
        ...full,
        backfill: true,
        server: { "home.commit": { medianMs: 70, p95Ms: 85 } },
      };
      expect(previous([backfill, row], key, false, snapshot)).toEqual(timing);
      expect(previous([backfill], key, false, snapshot)).toBeUndefined();
    });

    it("keeps quick and full runs separate", () => {
      const key = "server.home.commit";
      const row = { ...full, server: { "home.commit": timing } };
      expect(previous([row], key, true, snapshot)).toBeUndefined();
      const quick = { ...row, quick: true };
      expect(previous([quick], key, true, snapshot)).toEqual(timing);
      expect(previous([quick], key, false, snapshot)).toBeUndefined();
    });

    it("returns the latest measurement for each RTT across partial runs", () => {
      const slow = { medianMs: 70, p95Ms: 85 };
      const older = { medianMs: 60, p95Ms: 90 };
      const newestFirst = [
        { ...full, browser: { "0ms.home.cold": timing } },
        { ...full, browser: { "50ms.home.cold": slow } },
        {
          ...full,
          browser: { "0ms.home.cold": older, "50ms.home.cold": older },
        },
      ];
      expect(previous(newestFirst, "browser.0ms.home.cold", false, snapshot))
        .toEqual(timing);
      expect(previous(newestFirst, "browser.50ms.home.cold", false, snapshot))
        .toEqual(slow);
    });
  });

  describe("targetFor()", () => {
    it("returns the Module 01 budgets in milliseconds for distinct endpoints", () => {
      const budgets: [string, number, number][] = [
        ["browser.home.cold", 250, 500],
        ["browser.chat.send.local", 1000 / 60, 50],
        ["browser.poll.vote.ack", 100, 200],
        ["browser.note.edit.peer", 100, 250],
        ["server.topics.wake", 15, 40],
        ["server.topics.read", 0.1, 0.4],
        ["server.topics.search", 8, 20],
        ["server.home.commit", 1.5, 4],
        ["server.poll.burst.10x10.settle", 25, 60],
        ["server.poll.burst.10x10.commit", 1.5, 4],
        ["server.poll.readScale.74.wake", 15, 40],
        ["server.poll.readScale.296.read", 0.1, 0.4],
        ["browser.0ms.poll.readScale.1184.cold", 250, 500],
        ["browser.0ms.poll.burst.10x10.peer", 100, 250],
        ["server.chat.burst.4x2.settle", 25, 60],
        ["server.chat.scale.10000.commit", 1.5, 4],
        ["server.chat.scale.10000.read", 0.1, 0.4],
        ["browser.0ms.chat.scale.10000.send.local", 1000 / 60, 50],
        ["browser.50ms.chat.scale.10000.send.ack", 100, 200],
        ["browser.50ms.chat.scale.10000.send.peer", 100, 250],
        ["server.topics.scale.10000.wake", 15, 40],
        ["server.topics.scale.10000.search", 8, 20],
        ["browser.0ms.topics.scale.10000.cold", 250, 500],
        ["browser.0ms.topics.comment.local", 1000 / 60, 50],
        ["browser.0ms.topics.comment.ack", 100, 200],
        ["browser.0ms.topics.comment.peer", 100, 250],
      ];
      for (const [key, medianMs, p95Ms] of budgets) {
        expect(targetFor(key)).toEqual({ medianMs, p95Ms });
      }
    });

    it("checks both budget points for each Topics write and viewer", () => {
      for (
        const board of [
          "topics",
          "topics.scale.100",
          "topics.scale.1000",
          "topics.scale.10000",
        ]
      ) {
        for (const verb of ["add", "comment", "reference"]) {
          const name = board + "." + verb;
          const endpoints: [string, number, number][] = [[
            "server." + name,
            1.5,
            4,
          ]];
          for (const rtt of ["0ms", "50ms"]) {
            const prefix = "browser." + rtt + "." + name + ".";
            endpoints.push([prefix + "local", 1000 / 60, 50], [
              prefix + "ack",
              100,
              200,
            ], [prefix + "peer", 100, 250]);
          }
          for (const [key, medianMs, p95Ms] of endpoints) {
            const limit = { medianMs, p95Ms };
            expect(targetFor(key)).toEqual(limit);
            expect(compare(key, limit).status).toBe("PASS");
            expect(
              compare(key, { medianMs: medianMs + 0.01, p95Ms }, limit)
                .regression,
            ).toBe(true);
            expect(
              compare(key, { medianMs, p95Ms: p95Ms + 0.01 }, limit).status,
            ).toBe("OVER");
          }
        }
      }
      expect(targetFor("server.rust.board.rows.1000.1.add")).toEqual({
        medianMs: 2,
        p95Ms: 5,
      });
      expect(targetFor("browser.0ms.topics.crossref")).toBeUndefined();
      expect(targetFor("browser.0ms.topics.backlink")).toBeUndefined();
    });

    it("returns `undefined` for an unrecognized endpoint", () => {
      expect(targetFor("browser.unknown")).toBeUndefined();
    });
  });

  describe("compare()", () => {
    const key = "browser.unknown";
    const timing = (medianMs: number, p95Ms = medianMs) => ({
      medianMs,
      p95Ms,
    });

    it("reports a signed change relative to the previous median", () => {
      const result = compare(key, timing(150), timing(200));
      expect(result.status).toBe("WARN");
      expect(result.deltaMs).toBe(-50);
      expect(result.deltaPct).toBe(-25);
      expect(result.regression).toBe(false);
    });

    it("requires more than 20 ms of change below a 100 ms baseline", () => {
      expect(compare(key, timing(119), timing(99)).regression).toBe(false);
      expect(compare(key, timing(119.1), timing(99)).regression).toBe(true);
    });

    it("uses a strict 15% threshold from a 100 ms baseline onward", () => {
      expect(compare(key, timing(116), timing(100)).regression).toBe(true);
      expect(compare(key, timing(230), timing(200)).regression).toBe(false);
      expect(compare(key, timing(230.1), timing(200)).regression).toBe(true);
    });

    it("flags either target crossing even with a small or unchanged median", () => {
      const read = "server.topics.read";
      const limit = timing(0.1, 0.4);
      expect(compare(read, limit).status).toBe("PASS");
      for (const miss of [timing(0.101, 0.4), timing(0.1, 0.401)]) {
        const result = compare(read, miss, limit);
        expect(result.status).toBe("OVER");
        expect(result.regression).toBe(true);
        expect(compare(read, miss, miss).regression).toBe(false);
      }
    });

    it("marks a first miss without inventing a baseline", () => {
      const first = compare("server.topics.wake", timing(16, 30));
      expect(first.status).toBe("OVER");
      expect(first.deltaMs).toBeUndefined();
      expect(first.deltaPct).toBeUndefined();
      expect(first.regression).toBe(false);
    });
  });

  describe("readHistory()", () => {
    it("skips unmarked Topics endpoints in the four timing-only benchmark records", async () => {
      const history = await readHistory(
        resolve(
          import.meta.dirname!,
          "../../core/workloads/demo-timings.jsonl",
        ),
      );
      const legacy = history.slice(0, 4);
      expect(legacy).toHaveLength(4);
      for (const row of legacy) {
        expect(row.resources).toBeUndefined();
        const board = row.snapshot;
        if (
          !isObjectNotArray(board) || typeof board.digest !== "string" ||
          typeof board.count !== "number"
        ) throw new Error("Missing Topics snapshot");
        const identity = { digest: board.digest, count: board.count, pattern };
        for (const layer of ["server", "browser"]) {
          const metrics = row[layer];
          if (!isObjectNotArray(metrics)) throw new Error("Missing metrics");
          for (const [name, metric] of Object.entries(metrics)) {
            const key = layer + "." + name;
            const prior = previous(
              [row],
              key,
              false,
              identity,
              row.chatScale10000 ? chatLayout : undefined,
            );
            if (
              key.startsWith("server.topics.") ||
              (layer === "browser" && name.includes(".topics."))
            ) {
              expect(prior).toBeUndefined();
              continue;
            }
            expect(prior).toEqual(metric);
            if (!prior) throw new Error("Missing timing baseline");
            expect(compare(key, prior, prior).regression).toBe(false);
          }
        }
      }
    });

    it("returns an empty history for a missing file", async () => {
      expect(await readHistory(crypto.randomUUID() + ".jsonl")).toEqual([]);
    });
  });

  describe("appendHistory()", { ignore: !canWrite }, () => {
    // The standalone benchmark test has write permission for temporary files.

    it("appends one JSON line per run and preserves nested data", async () => {
      const path = await Deno.makeTempFile();
      try {
        const first = { gitSha: "a", server: { wake: { medianMs: 0.05 } } };
        const second = { gitSha: "b", regressions: ["one\ntwo"], rttMs: 50 };
        await appendHistory(path, first);
        await appendHistory(path, second);
        expect(await Deno.readTextFile(path)).toBe(
          JSON.stringify(first) + "\n" + JSON.stringify(second) + "\n",
        );
        expect(await readHistory(path)).toEqual([first, second]);
      } finally {
        await Deno.remove(path);
      }
    });

    it("fails to read a truncated run after a valid run", async () => {
      const path = await Deno.makeTempFile();
      try {
        await appendHistory(path, { gitSha: "a" });
        await Deno.writeTextFile(path, "{", { append: true });
        await expect(readHistory(path)).rejects.toThrow();
      } finally {
        await Deno.remove(path);
      }
    });

    it("preserves the last complete run without a trailing newline", async () => {
      const path = await Deno.makeTempFile();
      try {
        await Deno.writeTextFile(path, '{"gitSha":"a"}');
        await appendHistory(path, { gitSha: "b" });
        expect(await readHistory(path)).toEqual([{ gitSha: "a" }, {
          gitSha: "b",
        }]);
      } finally {
        await Deno.remove(path);
      }
    });

    it("refuses a symbolic link or either name of a hard-linked file", async () => {
      const dir = await Deno.makeTempDir();
      try {
        const path = dir + "/history.jsonl";
        const alias = dir + "/alias.jsonl";
        const hard = dir + "/hard.jsonl";
        await Deno.writeTextFile(path, "{}\n");
        await Deno.symlink(path, alias);
        await expect(appendHistory(alias, {})).rejects.toThrow();
        await Deno.link(path, hard);
        await expect(appendHistory(path, {})).rejects.toThrow();
        await expect(appendHistory(hard, {})).rejects.toThrow();
        expect(await Deno.readTextFile(path)).toBe("{}\n");
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });
});
