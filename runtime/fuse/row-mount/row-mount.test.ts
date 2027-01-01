import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import { parseAddressStrict } from "@commonfabric/client/address";
import {
  type Bytes,
  decodeClientMessage,
  decodeDescription,
  decodeOutcomeQuery,
  decodeResolution,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  encodeSettled,
  type EventMessage,
  type EventOutcome,
  FrameReader,
  FrameWriter,
  type InterfaceExport,
  type SavePattern,
  type SettledState,
  type SubscribeMessage,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { didFromDigest } from "../../client/src/identity/mod.ts";
import { readCeiling } from "./connection.ts";
import { O_WRONLY } from "../platform.ts";
import linuxPlatform from "../platform-linux.ts";
import {
  MountError,
  rowHandlers,
  RowMountVfs,
  type RowPeer,
  rowServer,
} from "./mod.ts";

const space = "01".repeat(32);
const did = didFromDigest(Uint8Array.fromHex(space));
const instance = "02".repeat(32),
  admin = "03".repeat(32),
  plan = "04".repeat(32),
  lineage = "05".repeat(32);
const first = "06".repeat(32), second = "07".repeat(32);
const prefix = "/" + did;
const base = prefix + "/orders",
  view = base + "/all",
  row = view + "/cfrow1:" + first,
  verb = base + "/add";
const empty = new Uint8Array();
const positions = { space: 0n, generation: 1n };

const common = {
  parameters: [],
  effects: [],
  requirements: [],
  work: {
    rowsReturned: true,
    changesSinceRead: false,
    relationsScanned: [],
    referenceHops: 0,
    otherSpaces: 0,
    firstResultRoundTrips: 1,
  },
};
function record(name: string) {
  return {
    kind: "record",
    fields: [{
      id: 1,
      name,
      optional: false,
      label: "policy(7)",
      type: { kind: "scalar", name: "string" },
    }],
  } as const;
}
const exportsFor = (id: string): InterfaceExport[] =>
  id === admin
    ? [{ ...common, id: 1, name: "names", kind: "view", rows: record("name") }]
    : [{ ...common, id: 2, name: "all", kind: "view", rows: record("title") }, {
      ...common,
      id: 3,
      name: "total",
      kind: "output",
      rows: record("value"),
    }, {
      ...common,
      id: 4,
      name: "add",
      kind: "verb",
      needsPerson: false,
      callable: "atCommit",
      event: record("title"),
      result: { kind: "scalar", name: "unit" },
    }];

function ids(sub: SubscribeMessage, more = false) {
  const w = new FrameWriter("payload");
  w.u32(sub.subId);
  w.bytes(Uint8Array.fromHex(sub.instance!));
  w.bytes(Uint8Array.fromHex(plan));
  w.u32(sub.view);
  w.bool(more);
  return w.finish();
}

/**
 * Encodes one title per row. A null title is one whose computation failed. A
 * packet-scoped label class is defined once and reused by every column.
 */
function rows(
  values: (string | null)[],
  delta = false,
  reference = false,
  row = first,
) {
  const w = new FrameWriter("payload");
  w.u32(delta ? 1 : 0);
  if (delta) w.u8(3);
  w.u32(1);
  w.u32(0);
  w.u32(0);
  w.u32(values.length);
  for (const [index, text] of values.entries()) {
    w.u8(2);
    w.bytes(Uint8Array.fromHex(index ? second : row));
    w.bool(true);
    w.u32(0);
    if (!index) w.blob(Uint8Array.of(171));
    w.u32(1);
    w.u32(1);
    w.bool(true);
    if (text === null) {
      w.bytes(Uint8Array.of(2, 3));
    } else {
      w.bool(false);
      w.bool(true);
    }
    if (reference) {
      w.u8(6);
      w.bytes(Uint8Array.fromHex(second));
    } else if (text !== null) {
      w.u8(4);
      w.text(text);
    }
    w.u32(1);
    w.u32(0);
    w.u32(0);
  }
  return w.finish();
}

/** A binary peer whose event delivery and settlement can be separated. */
function setup(
  binding = "owner",
  reopen?: () => Promise<RowPeer>,
  options: {
    journalDirectory?: string;
    /**
     * "changed" sends a change in the first page before the third one, and
     * "restored" gives the second page another generation.
     */
    pages?: boolean | "changed" | "restored";
    /** Refuses the page that is read as this one, counted from zero. */
    refusedPage?: number;
    busyPage?: number;
    refusedSource?: boolean;
    refusedView?: number;
    code?: "not-found" | "no-view" | "unavailable" | "not-supported";
    links?: boolean;
    source?: boolean;
    /** What the server answers to a query about an event. */
    state?: SettledState;
  } = {},
) {
  const saves: SavePattern[] = [];
  const queries: string[] = [];
  let revision = 9n;
  const pages: Bytes[] = [];
  const source = new TextEncoder();
  const modules = new Map([["main.ts", source.encode("import './src/a.ts';")], [
    "src/a.ts",
    source.encode("export default 1;"),
  ]]);
  const exports = (id: string): InterfaceExport[] => {
    const list = exportsFor(id);
    if (options.links) {
      const fields = [{
        ...record("other").fields[0],
        type: { kind: "reference" as const, rowType: 1 },
      }];
      list.push({
        ...common,
        id: 5,
        name: "links",
        kind: "view",
        rows: { kind: "record", fields },
      }, {
        ...common,
        id: 6,
        name: "row",
        kind: "query",
        parameters: fields,
        rows: record("title"),
      });
    }
    return list;
  };
  let seq = 0n;
  let send: (bytes: Bytes) => void, close: (error?: MountError) => void;
  const subscriptions = new Map<number, SubscribeMessage>();
  let firstPage: SubscribeMessage | undefined;
  const sent = Promise.withResolvers<EventMessage>();
  const invalidated: string[] = [];
  const peer: RowPeer = {
    binding,
    listen(deliver, lost) {
      send = deliver;
      close = lost;
    },
    close() {
      close();
    },
    send(bytes) {
      if (bytes[5] === 24) {
        const request = decodeOutcomeQuery(bytes);
        queries.push(request.clientEventId);
        send(encodeSettled({
          kind: "settled",
          requestId: request.requestId,
          seq: ++seq,
          state: options.state ?? {
            kind: "found",
            outcome: {
              ...committed,
              clientEventId: request.clientEventId,
              kind: "committed",
              positions,
              generation: 1n,
              minted: [],
              result: { kind: "withheld" },
            },
          },
        }));
        return;
      }
      if (bytes[5] === 20) {
        const request = decodeResolution(bytes);
        if (request.kind !== "resolve") throw new Error();
        const { entity } = parseAddressStrict(request.address);
        const id = entity?.kind === "spaceInstance"
          ? admin
          : entity?.kind === "row"
          ? entity.id.toHex()
          : instance;
        send(
          encodeResolution({
            kind: "resolved",
            requestId: request.requestId,
            seq: ++seq,
            result: entity?.kind === "name" && entity.name !== "orders"
              ? entity.name === "busy"
                ? { kind: "unavailable", retryAfterMs: 0 }
                : { kind: "notFound" }
              : {
                kind: "found",
                space,
                entity: id,
                canonical: request.address,
                target: entity?.kind === "row" && id === second
                  ? { kind: "row" }
                  : entity
                  ? { kind: "instance", lineage, plan }
                  : { kind: "space" },
              },
          }),
        );
        return;
      }
      if (bytes[5] === 22) {
        const request = decodeDescription(bytes);
        if (request.kind !== "describe") throw new Error();
        send(
          encodeDescription({
            kind: "described",
            seq: ++seq,
            requestId: request.requestId,
            lineage,
            planHash: plan,
            exports: exports(request.instance),
          }),
        );
        return;
      }
      const m = decodeClientMessage(bytes);
      if (m.kind === "source") {
        send(encodeMessage({
          kind: "bundle",
          requestId: m.requestId,
          revision,
          seq: ++seq,
          result: options.refusedSource
            ? { kind: "refused", reason: "refused", planHash: plan }
            : {
              kind: "found",
              planHash: plan,
              entry: "main.ts",
              modules,
              bundleHash: plan,
              compilerVersion: "fixture",
              lock: source.encode("{}"),
            },
        }));
      } else if (m.kind === "save") {
        saves.push(m);
        send(encodeMessage({
          kind: "saved",
          requestId: m.requestId,
          seq: ++seq,
          clientEventId: m.clientEventId,
          result: saves.length > 1 ? { kind: "refused" } : {
            kind: "accepted",
            diagnostics: [],
            lock: empty,
            planHash: plan,
            subPlanHashes: [],
            outcome: {
              kind: "committed",
              requestId: m.requestId,
              generation: 1n,
              positions,
              minted: [],
              result: { kind: "value", value: { kind: "unit" } },
            },
          },
        }));
      } else if (m.kind === "event") sent.resolve(m);
      else if (m.kind === "subscribe") {
        subscriptions.set(m.view, m);
        if (options.pages) {
          pages.push(m.window.cursor);
          firstPage ??= m;
          if (options.pages === "changed" && pages.length === 3) {
            update(false, "changed", firstPage);
          }
        }
        if (options.busyPage === pages.length - 1) {
          send(
            encodeMessage({
              kind: "refusal",
              seq: ++seq,
              subId: m.subId,
              requestId: m.requestId,
              reason: "busy",
              retryAfterMs: 1,
            }),
          );
          return;
        }
        if (
          options.refusedPage === pages.length - 1 ||
          options.refusedView === m.view
        ) {
          const { subId, requestId } = m;
          const reason = "refused";
          send(encodeMessage({
            kind: "refusal",
            seq: ++seq,
            subId,
            requestId,
            reason,
            code: options.code,
          }));
          return;
        }
        const more = options.pages && pages.length === 1;
        const page = () => {
          const writer = new FrameWriter("payload");
          const start = pages.findLastIndex((cursor) => !cursor.length);
          const offset = (pages.length - 1 - start) * m.window.count;
          const n = Math.min(m.window.count, 65537 - offset);
          for (const v of [0, 1, 1, 0, n]) writer.u32(v);
          for (let i = 0; i < n; i++) {
            writer.u8(1);
            writer.u32(offset + i);
            writer.bytes(new Uint8Array(28));
            writer.u32(i);
          }
          return writer.finish();
        };
        send(encodeMessage({
          kind: "first",
          seq: ++seq,
          subId: m.subId,
          requestId: m.requestId,
          identifiers: ids(m, more),
          positions: options.pages === "restored" && pages.length === 2
            ? { ...positions, generation: 2n }
            : positions,
          plans: empty,
          labels: empty,
          supportRows: empty,
          rows: options.pages
            ? page()
            : m.view === 5
            ? rows(["other"], false, true)
            : m.view === 6
            ? rows(["hidden"], false, false, second)
            : rows(
              m.view === 1 ? ["orders"] : m.view === 2 ? ["one", "two"] : ["2"],
            ),
        }));
      } else if (m.kind !== "unsubscribe") {
        throw new Error("Unexpected request");
      }
    },
  };
  const mount = new RowMountVfs(peer, {
    reopen,
    spaces: [did],
    authority: { host: "example.test", port: null },
    invalidate: (path) => invalidated.push(path),
    journalDirectory: options.journalDirectory,
    clientEventId: options.source || options.journalDirectory
      ? undefined
      : () => "ab",
  });
  function settle(outcome: EventOutcome) {
    send(
      encodeMessage({
        kind: "frame",
        seq: ++seq,
        plans: empty,
        labels: empty,
        identifiers: empty,
        deltas: [],
        outcomes: [outcome],
      }),
    );
  }
  function update(
    replacement = false,
    title: string | null = "changed",
    sub = subscriptions.get(2)!,
  ) {
    const shared = {
      seq: ++seq,
      plans: empty,
      labels: empty,
      identifiers: ids(sub),
    };
    send(
      encodeMessage(
        replacement
          ? {
            ...shared,
            kind: "first",
            subId: sub.subId,
            requestId: sub.requestId,
            positions,
            rows: rows(["fresh"]),
            supportRows: empty,
          }
          : {
            ...shared,
            kind: "frame",
            outcomes: [],
            deltas: [{
              subId: sub.subId,
              positions,
              delta: rows([title], true),
            }],
          },
      ),
    );
  }
  function revoke(view = 2) {
    const { subId, requestId } = subscriptions.get(view)!;
    send(
      encodeMessage({
        kind: "refusal",
        seq: ++seq,
        subId,
        requestId,
        reason: "refused",
      }),
    );
  }
  return {
    peer,
    mount,
    sent: sent.promise,
    saves,
    queries,
    pages,
    subscriptions,
    advance: () => revision++,
    settle,
    update,
    revoke,
    withdraw() {
      const { subId, requestId } = subscriptions.get(2)!;
      send(encodeMessage({
        kind: "frame",
        seq: ++seq,
        plans: empty,
        labels: empty,
        identifiers: empty,
        refusals: [{ subId, requestId, code: "not-found" }],
        deltas: [],
        outcomes: [],
      }));
    },
    invalidated,
    end: (error: MountError) => close(error),
  };
}
const committed: EventOutcome = {
  clientEventId: "ab",
  kind: "committed",
  positions: { space: 1n },
  generation: 1n,
  result: { kind: "withheld" },
  minted: [],
};

describe("RowMountVfs", () => {
  it("follows continuation cursors across 65,537 rows", async () => {
    const { mount, pages } = setup("owner", undefined, { pages: true });
    const result = await mount.readdir(view);
    expect(result.length).toBe(65537);
    expect(pages.map((p) => p.toHex())).toEqual([
      "",
      ...[16383, 32767, 49151, 65535].map((i) => result[i].slice(7)),
    ]);
    expect(new Set(result).size).toBe(65537);
  });

  it("reads a list again if the row before a page was removed", async () => {
    const options: { pages: boolean; refusedPage?: number } = {
      pages: true,
      refusedPage: 1,
    };
    const { mount, pages } = setup("owner", undefined, options);
    expect((await mount.readdir(view)).length).toBe(65537);
    expect(pages.filter((cursor) => !cursor.length)).toHaveLength(2);
  });

  it("does not restart a busy page or offer a partial listing", async () => {
    const { mount, pages } = setup("owner", undefined, {
      pages: true,
      busyPage: 1,
    });
    await expect(mount.readdir(view)).rejects.toThrow("EAGAIN");
    expect(pages).toHaveLength(2);
  });

  it("reports a refusal without a code on the first page", async () => {
    const { mount } = setup("owner", undefined, {
      pages: true,
      refusedPage: 0,
    });
    await expect(mount.readdir(view)).rejects.toThrow("EACCES");
  });

  it("discards all pages when a loaded page changes before the last one arrives", async () => {
    const { mount, pages } = setup("owner", undefined, { pages: "changed" });
    await expect(mount.readdir(view)).rejects.toThrow("EAGAIN");
    expect(pages.length).toBe(3);
  });

  it("discards all pages when the space is restored between two of them", async () => {
    const { mount, pages } = setup("owner", undefined, { pages: "restored" });
    await expect(mount.readdir(view)).rejects.toThrow("EAGAIN");
    expect(pages.length).toBe(2);
  });

  it("resolves a reference link and queries the referenced row outside its view", async () => {
    const { mount, subscriptions } = setup("owner", undefined, { links: true });
    const links = base + "/links/cfrow1:" + first + ".links";
    const path = links + "/other";
    expect(await mount.readdir(links)).toEqual(["other"]);
    expect((await mount.getattr(path)).mode).toBe(0o120500);
    expect(await mount.readlink(path)).toBe(
      "cf://example.test/" + did + "/cfrow1:" + second,
    );
    expect(await mount.read(prefix + "/~space/row/cfrow1:" + second)).toBe(
      '{"title":"hidden"}',
    );
    expect(subscriptions.get(6)!.once).toBe(true);
    const args = new FrameReader(subscriptions.get(6)!.parameters, "payload");
    expect([args.u32(), args.u8(), args.blob().toHex()]).toEqual([
      1,
      5,
      second,
    ]);
    args.end();
  });

  it("times out concurrent saves and events stalled on one signing lookup", async () => {
    using time = new FakeTime();
    const { mount, peer, saves } = setup("owner", undefined, { source: true });
    const lookup = Promise.withResolvers<void>();
    const waiting = Promise.withResolvers<void>();
    const signals: AbortSignal[] = [];
    peer.sign = async (request, signal) => {
      signals.push(signal);
      if (signals.length === 2) waiting.resolve();
      await lookup.promise;
      return encodeMessage(request);
    };
    const path = base + "/~source/src/a.ts";
    const save = mount.write(path, "export default 2;");
    const event = mount.write(verb, '{"title":"pending"}');
    await waiting.promise;
    time.tick(29_999);
    expect(signals.every((signal) => !signal.aborted)).toBe(true);
    time.tick(1);
    await Promise.all(
      [save, event].map((write) => expect(write).rejects.toThrow("EAGAIN")),
    );
    expect(signals.every((signal) => signal.aborted)).toBe(true);
    expect(mount.unsettled).toHaveLength(2);
    lookup.resolve();
    // A fresh save completes behind the late signatures.
    peer.sign = undefined;
    await mount.write(path, "export default 3;");
    expect(saves).toHaveLength(1);
    expect(new TextDecoder().decode(saves[0].bundle.modules.get("src/a.ts")))
      .toBe("export default 3;");
    mount.close();
  });

  it("keeps the original save time when another session recovers the journal", async () => {
    using time = new FakeTime(1234);
    const journalDirectory = await Deno.makeTempDir();
    try {
      const options = { source: true, journalDirectory };
      const original = setup("owner", undefined, options);
      const signed = Promise.withResolvers<SavePattern>();
      original.peer.sign = (request) => {
        if (request.kind !== "save") throw new Error("Expected a save");
        signed.resolve(request);
        original.peer.close();
        return Promise.resolve(encodeMessage(request));
      };
      const write = original.mount.write(base + "/~source/src/a.ts", "edit");
      await expect(write).rejects.toThrow("EAGAIN");
      const first = await signed.promise;
      expect(first.createdAtMs).toBe(1234n);
      time.tick(10_000);
      const restored = setup("owner", undefined, options);
      await restored.mount.recover();
      expect(restored.saves).toHaveLength(1);
      expect(restored.saves[0].clientEventId).toBe(first.clientEventId);
      expect(restored.saves[0].createdAtMs).toBe(first.createdAtMs);
      expect(restored.mount.unsettled).toEqual([]);
      restored.mount.close();
    } finally {
      await Deno.remove(journalDirectory, { recursive: true });
    }
  });

  it("saves the full source at the revision read and reports stale and refused writes", async () => {
    const { mount, saves, advance } = setup("owner", undefined, {
      source: true,
    });
    const root = base + "/~source";
    const path = root + "/src/a.ts";
    expect(await mount.readdir(root)).toEqual(["main.ts", "src"]);
    expect(await mount.readdir(prefix + "/cfrow1:" + instance + "/~source"))
      .toEqual(["main.ts", "src"]);
    expect(await mount.read(path)).toBe("export default 1;");
    const text = "export default 2;";
    expect(await mount.write(path, text)).toBe(text.length);
    expect(saves[0].condition).toEqual({
      kind: "expectedRevision",
      revision: 9n,
    });
    expect(saves[0].clientEventId).toHaveLength(64);
    expect(new TextDecoder().decode(saves[0].bundle.modules.get("src/a.ts")))
      .toBe(text);
    expect(saves[0].bundle.modules.has("main.ts")).toBe(true);
    expect(saves[0].bundle.lock).toEqual(new TextEncoder().encode("{}"));
    await mount.read(path, 1n);
    advance();
    await expect(mount.write(path, text)).rejects.toThrow("EAGAIN");
    await mount.read(path, 2n);
    await expect(mount.write(path, text, 1n)).rejects.toThrow("EAGAIN");
    expect(saves.length).toBe(1);
    await mount.read(path);
    await expect(mount.write(path, text)).rejects.toThrow("EACCES");
    expect(saves[1].condition).toEqual({
      kind: "expectedRevision",
      revision: 10n,
    });
  });

  it("accepts only public or distinct principal DIDs for a read bound", () => {
    expect(readCeiling("public")).toEqual([]);
    expect(readCeiling(did)).toEqual([did]);
    for (const bad of ["", "did:bad", did + ",", did + "," + did]) {
      expect(() => readCeiling(bad)).toThrow("EINVAL");
    }
  });

  it("recovers from disk by outcome query under the original authority without another event", async () => {
    const journalDirectory = await Deno.makeTempDir();
    try {
      const start = (binding = "owner") =>
        setup(binding, undefined, { journalDirectory });
      const original = start();
      const write = original.mount.write(verb, '{"title":"durable"}');
      const event = await original.sent;
      const [dir] = Array.from(Deno.readDirSync(journalDirectory));
      const path = journalDirectory + "/" + dir.name + "/" +
        event.clientEventId + ".crab";
      const record = new FrameReader(await Deno.readFile(path), "payload");
      expect(record.text()).toBe(verb);
      expect(record.blob()).toEqual(encodeMessage(event));
      record.end();
      original.mount.close();
      await expect(write).rejects.toThrow("EAGAIN");
      expect(start("other").mount.unsettled).toEqual([]);
      const restored = start();
      expect(restored.mount.unsettled).toEqual([event.clientEventId]);
      await restored.mount.recover();
      expect(restored.queries).toEqual([event.clientEventId]);
      expect(JSON.parse(await restored.mount.read(verb)).kind).toBe(
        "committed",
      );
      expect(
        JSON.parse(
          await restored.mount.read(
            prefix + "/~outcomes/" + event.clientEventId,
          ),
        ).kind,
      ).toBe("committed");
      expect(start().mount.unsettled).toEqual([]);
    } finally {
      await Deno.remove(journalDirectory, { recursive: true });
    }
  });

  it("projects resolved names, views, label evidence, outputs and verb permissions", async () => {
    const { mount } = setup();
    expect(await mount.readdir("/")).toEqual([did]);
    expect(await mount.readdir(prefix)).toEqual(["~root", "~space", "orders"]);
    expect(await mount.readdir(prefix + "/~space")).toEqual(["names"]);
    expect(await mount.readdir(prefix + "/~root")).toEqual([
      "all",
      "total",
      "add",
      "~source",
    ]);
    expect(await mount.readdir(base)).toEqual([
      "all",
      "total",
      "add",
      "~source",
    ]);
    expect(await mount.readdir(view)).toEqual([
      "cfrow1:" + first,
      "cfrow1:" + second,
    ]);
    expect(await mount.read(row)).toBe('{"title":"one"}');
    expect(await mount.listxattr(row)).toEqual(["user.cf.label"]);
    expect(JSON.parse(await mount.getxattr(row, "user.cf.label"))).toEqual({
      row: "ab",
      fields: { title: { declared: "policy(7)", classes: ["ab"] } },
    });
    expect(await mount.read(base + "/total")).toBe('{"value":"2"}');
    expect((await mount.getattr(verb)).mode).toBe(0o100600);
    expect((await mount.getattr(row)).mode).toBe(0o100400);
    await expect(mount.readdir(prefix + "/absent")).rejects.toThrow("ENOENT");
    await expect(mount.readdir(prefix + "/busy")).rejects.toThrow("EAGAIN");
  });

  it("updates just one row on a delta and replaces the image on a new first", async () => {
    const { mount, invalidated, update } = setup();
    await mount.readdir(view);
    invalidated.length = 0;
    update();
    expect(invalidated).toEqual([row]);
    expect(await mount.read(row)).toBe('{"title":"changed"}');
    expect(await mount.read(view + "/cfrow1:" + second)).toBe(
      '{"title":"two"}',
    );
    update(true);
    expect(await mount.readdir(view)).toEqual(["cfrow1:" + first]);
    expect(await mount.read(row)).toBe('{"title":"fresh"}');
  });

  it("evicts a withdrawn subscription when a frame ends it", async () => {
    const { mount, withdraw, invalidated, subscriptions } = setup();
    await mount.readdir(view);
    const before = subscriptions.get(2);
    invalidated.length = 0;
    withdraw();
    expect(invalidated).toContain(view);
    expect(await mount.read(row)).toBe('{"title":"one"}');
    expect(subscriptions.get(2)).not.toBe(before);
  });

  it("distinguishes a refused source from an invalid name or file operation", async () => {
    const { mount } = setup("owner", undefined, {
      source: true,
      refusedSource: true,
    });
    await expect(mount.readdir(base + "/~source")).rejects.toThrow("EACCES");
    await expect(mount.readdir(prefix + "/bad--name")).rejects.toThrow(
      "ENOENT",
    );
    await expect(mount.readdir(row)).rejects.toThrow("ENOTDIR");
    await expect(mount.read(view)).rejects.toThrow("EISDIR");
    await expect(mount.readlink(row)).rejects.toThrow("EINVAL");
    await expect(mount.getxattr(row, "user.unknown")).rejects.toThrow(
      "ENODATA",
    );
    await expect(mount.retry("never")).rejects.toThrow("ENOENT");
  });

  it("states why a field has no value beside its label", async () => {
    const { mount, update } = setup();
    await mount.readdir(view);
    update(false, null);
    expect(await mount.read(row)).toBe("{}");
    expect(JSON.parse(await mount.getxattr(row, "user.cf.label"))).toEqual({
      row: "ab",
      fields: {
        title: {
          declared: "policy(7)",
          classes: ["ab"],
          unavailable: "error",
        },
      },
    });
  });

  it("drops a refused view and reads it again without closing other files", async () => {
    const options: { refusedView?: number } = {};
    const { mount, update, revoke, invalidated } = setup(
      "owner",
      undefined,
      options,
    );
    await mount.read(row);
    update();
    options.refusedView = 2;
    revoke();
    expect(invalidated).toContain(view);
    await expect(mount.read(row)).rejects.toThrow("EACCES");
    await expect(mount.getxattr(row, "user.cf.label")).rejects.toThrow(
      "EACCES",
    );
    expect(await mount.read(base + "/total")).toBe('{"value":"2"}');
    options.refusedView = undefined;
    expect(await mount.read(row)).toBe('{"title":"one"}');
  });

  it("keeps the reserved paths when the list of names is refused", async () => {
    const options: { refusedView?: number } = { refusedView: 1 };
    const { mount } = setup("owner", undefined, options);
    expect(await mount.readdir(prefix)).toEqual(["~root", "~space"]);
    await expect(mount.readdir(prefix + "/~space/names")).rejects.toThrow(
      "EACCES",
    );
    options.refusedView = undefined;
    expect(await mount.readdir(prefix)).toContain("orders");
  });

  it("reports the cause of a refused subscription at its directory", async () => {
    for (
      const [code, errno] of [
        ["not-found", "ENOENT"],
        ["no-view", "ENOENT"],
        ["unavailable", "EAGAIN"],
        ["not-supported", "ENOTSUP"],
      ] as const
    ) {
      const { mount } = setup("owner", undefined, { refusedView: 2, code });
      await expect(mount.readdir(view)).rejects.toThrow(errno);
    }
  });

  it("returns a byte count only after the correlated durable receipt", async () => {
    const { mount, sent, settle } = setup();
    const input = '{"title":"café"}';
    let returned = false;
    const written = mount.write(verb, input, 7n).then((n) => {
      returned = true;
      return n;
    });
    const event = await sent;
    expect(event).toMatchObject({
      clientEventId: "ab",
      space,
      instance,
      handler: 4,
      planHash: plan,
    });
    const args = new FrameReader(event.arguments, "payload");
    expect([args.u32(), args.u32(), args.u8(), args.text()]).toEqual([
      1,
      1,
      4,
      "café",
    ]);
    args.end();
    settle({ ...committed, clientEventId: "ff" });
    expect(await mount.read(verb, 7n)).toBe("null");
    expect(returned).toBe(false);
    expect(mount.unsettled).toEqual(["ab"]);
    settle(committed);
    expect(await written).toBe(new TextEncoder().encode(input).byteLength);
    expect(mount.unsettled).toEqual([]);
    expect(JSON.parse(await mount.read(verb, 7n)).kind).toBe("committed");
    expect(await mount.read(verb, 8n)).toBe("null");
    expect((await mount.getattr(verb)).size).toBe(
      (await mount.read(verb, 7n)).length,
    );
    expect((await mount.getattr(verb, 8n)).size).toBe(4);
    mount.release(7n);
    expect((await mount.getattr(verb)).size).toBe(4);
  });

  it("turns refusal classes, faults and admission failures into write errors", async () => {
    const cases: [EventOutcome, string][] = [
      ...([
        "invalid",
        "not-found",
        "handler",
        "guard",
        "policy",
        "budget",
        "expired",
        "evidence",
        "dependency",
        "unavailable",
      ] as const).map((
        reason,
        i,
      ): [EventOutcome, string] => [
        {
          clientEventId: "ab",
          generation: 1n,
          kind: "refused",
          reason: { class: reason },
        },
        [
          "EINVAL",
          "ENOENT",
          "EACCES",
          "EACCES",
          "EACCES",
          "EAGAIN",
          "EINVAL",
          "EACCES",
          "EAGAIN",
          "EAGAIN",
        ][i],
      ]),
      [{ clientEventId: "ab", generation: 1n, kind: "fault" }, "EIO"],
      [{ clientEventId: "ab", generation: 1n, kind: "undisclosed" }, "EACCES"],
      [
        { clientEventId: "ab", kind: "rejected", reason: { class: "invalid" } },
        "EINVAL",
      ],
      [{ clientEventId: "ab", kind: "busy", retryAfterMs: 3 }, "EAGAIN"],
    ];
    for (const [result, code] of cases) {
      const { mount, sent, settle } = setup();
      const write = mount.write(verb, '{"title":"refuse"}');
      await sent;
      settle(result);
      await expect(write).rejects.toThrow(code);
      expect(JSON.parse(await mount.read(verb)).kind).toBe(result.kind);
      expect(mount.unsettled).toEqual(result.kind === "busy" ? ["ab"] : []);
    }
  });

  it("keeps an event with an unknown outcome for the next session (T-CONN-19)", async () => {
    const journalDirectory = await Deno.makeTempDir();
    try {
      const start = (state?: SettledState) =>
        setup("owner", undefined, { journalDirectory, state });
      const { mount, sent, settle, queries } = start();
      const write = mount.write(verb, '{"title":"unclear"}');
      const { clientEventId } = await sent;
      settle({ kind: "unknown", clientEventId });
      await expect(write).rejects.toThrow("EIO");
      expect(mount.unsettled).toEqual([clientEventId]);

      // This session neither asks about the event nor sends it again.
      await mount.recover();
      expect(queries).toEqual([]);
      await expect(mount.retry(clientEventId)).rejects.toThrow("EIO");

      const next = start({ kind: "unknown" });
      expect(next.mount.unsettled).toEqual([clientEventId]);
      await next.mount.recover();
      await next.mount.recover();
      expect(next.queries).toEqual([clientEventId]);
      expect(next.mount.unsettled).toEqual([clientEventId]);

      const replacement = start();
      mount.reconnect(replacement.peer);
      await mount.recover();
      expect(replacement.queries).toEqual([clientEventId]);
      expect(mount.unsettled).toEqual([]);
      expect(start().mount.unsettled).toEqual([]);
    } finally {
      await Deno.remove(journalDirectory, { recursive: true });
    }
  });

  it("resends an interrupted event unchanged only under the same session binding", async () => {
    const { mount, sent, peer } = setup();
    const write = mount.write(verb, '{"title":"interrupted"}');
    const event = await sent;
    peer.close();
    await expect(write).rejects.toThrow("EAGAIN");
    expect(mount.unsettled).toEqual(["ab"]);
    expect(() => mount.reconnect(setup("other").peer)).toThrow(MountError);
    const replacement = setup();
    mount.reconnect(replacement.peer);
    const retry = mount.retry("ab");
    expect(await replacement.sent).toEqual(event);
    replacement.settle(committed);
    expect(await retry).toEqual(committed);
    expect(mount.unsettled).toEqual([]);
  });

  it("reconnects once without returning a short write or minting another event", async () => {
    const replacement = setup();
    const { mount, sent, peer } = setup(
      "owner",
      () => Promise.resolve(replacement.peer),
    );
    const input = '{"title":"retry"}';
    const write = mount.write(verb, input);
    const event = await sent;
    peer.close();
    expect(await replacement.sent).toEqual(event);
    replacement.settle(committed);
    expect(await write).toBe(input.length);
    expect(mount.unsettled).toEqual([]);
  });

  it("keeps an unsettled write in its journal for the next mount when the session ends for good", async () => {
    const journalDirectory = await Deno.makeTempDir();
    try {
      let reopened = 0;
      const { mount, sent, end } = setup("owner", () => {
        reopened++;
        return Promise.reject(new MountError("EAGAIN"));
      }, { journalDirectory });
      const write = mount.write(verb, '{"title":"kept"}');
      const { clientEventId } = await sent;
      end(new MountError("EACCES", undefined, "authority"));
      await expect(write).rejects.toMatchObject({ code: "EACCES" });
      await expect(mount.retry(clientEventId)).rejects.toThrow("authority");
      expect(reopened).toBe(0);
      expect(mount.unsettled).toEqual([clientEventId]);
      mount.close();

      const next = setup("owner", undefined, { journalDirectory });
      expect(next.mount.unsettled).toEqual([clientEventId]);
      await next.mount.recover();
      expect(next.queries).toEqual([clientEventId]);
      expect(next.mount.unsettled).toEqual([]);
    } finally {
      await Deno.remove(journalDirectory, { recursive: true });
    }
  });

  it("handles links, refused verbs and chunked source writes through FUSE callbacks", async () => {
    const { mount, sent, settle, saves } = setup("owner", undefined, {
      links: true,
      source: true,
    });
    const link = Promise.withResolvers<string>();
    const replies: number[] = [];
    let done = Promise.withResolvers<void>();
    const unused = (): never => {
      throw new Error("Unexpected reply");
    };
    let entry = Promise.withResolvers<bigint>();
    const handlers = rowHandlers(mount, linuxPlatform, {
      fuse_reply_err(_req, error) {
        replies.push(error);
        done.resolve();
        return 0;
      },
      fuse_reply_entry(_req, value) {
        entry.resolve(new Deno.UnsafePointerView(value!).getBigUint64(0));
        return 0;
      },
      fuse_reply_write(_req, bytes) {
        replies.push(-Number(bytes));
        done.resolve();
        return 0;
      },
      fuse_reply_attr: unused,
      fuse_reply_buf: unused,
      fuse_reply_open: () => 0,
      fuse_reply_readlink(_req, target) {
        link.resolve(new TextDecoder().decode(target ?? undefined));
        return 0;
      },
      fuse_reply_create: unused,
      fuse_reply_xattr: unused,
      fuse_reply_none: unused,
      fuse_add_direntry: unused,
    });
    const encoder = new TextEncoder();
    async function lookup(...names: string[]) {
      let ino = 1n;
      for (const name of [did, "orders", ...names]) {
        entry = Promise.withResolvers<bigint>();
        handlers.lookup(
          null,
          ino,
          Deno.UnsafePointer.of(encoder.encode(name + "\0")),
        );
        ino = await Promise.race([
          entry.promise,
          done.promise.then((): never => {
            throw new Error("Lookup failed with errno " + replies[0]);
          }),
        ]);
      }
      return ino;
    }
    handlers.readlink(
      null,
      await lookup("links", "cfrow1:" + first + ".links", "other"),
    );
    expect(await Promise.race([link.promise, done.promise])).toBe(
      "cf://example.test/" + did + "/cfrow1:" + second + "\0",
    );
    const ino = await lookup("add");
    const info = new Uint8Array(64);
    info[0] = O_WRONLY;
    const fi = Deno.UnsafePointer.of(info);
    handlers.open(null, ino, fi);
    const data = encoder.encode('{"title":"refuse"}');
    handlers.write(
      null,
      ino,
      Deno.UnsafePointer.of(data),
      BigInt(data.length),
      0n,
      fi,
    );
    await Promise.race([sent, done.promise]);
    expect(replies).toEqual([]);
    settle({
      kind: "refused",
      clientEventId: (await sent).clientEventId,
      generation: 1n,
      reason: { class: "handler" },
    });
    await done.promise;
    expect(replies).toEqual([13]);
    done = Promise.withResolvers<void>();
    const file = await lookup("~source", "src", "a.ts");
    handlers.open(null, file, fi);
    const bytes = encoder.encode("éclair");
    for (const offset of [0, 1]) {
      const chunk = offset ? bytes.subarray(1) : bytes.subarray(0, 1);
      handlers.write(
        null,
        file,
        Deno.UnsafePointer.of(chunk),
        BigInt(chunk.length),
        BigInt(offset),
        fi,
      );
      await done.promise;
      expect(replies.at(-1)).toBe(-chunk.length);
      expect(saves).toHaveLength(0);
      done = Promise.withResolvers<void>();
    }
    handlers.flush(null, file, fi);
    await done.promise;
    expect(replies.at(-1)).toBe(0);
    done = Promise.withResolvers<void>();
    handlers.release(null, file, fi);
    await done.promise;
    expect(saves).toHaveLength(1);
    expect(saves[0].bundle.modules.get("src/a.ts")).toEqual(bytes);
    await handlers.shutdown();
  });

  it("refuses field, output, label and namespace mutations and malformed arguments", async () => {
    const { mount } = setup();
    for (const file of [row, base + "/total", view]) {
      await expect(mount.write(file, "{}")).rejects.toThrow("EROFS");
    }
    for (
      const action of [
        () => mount.unlink(row),
        () => mount.rename(row, verb),
        () => mount.mkdir(view),
        () => mount.setxattr(row, "user.cf.label", "public"),
      ]
    ) expect(action).toThrow("EROFS");
    for (const bad of ["{", "{}", '{"title":2}', "null"]) {
      await expect(mount.write(verb, bad)).rejects.toThrow("EINVAL");
    }
    expect(mount.unsettled).toEqual([]);
  });

  it("leaves an unadvertised legacy endpoint on its own adapter", async () => {
    expect(
      await rowServer(
        "https://example.test",
        () => Promise.resolve(new Response(null, { status: 404 })),
      ),
    ).toBeUndefined();
  });

  it("returns the advertised identity whatever form its signature takes", async () => {
    // Session discovery verifies the signature. When it cannot read it, it
    // reports `update-required` naming the features the client lacks.
    const advertise = (description: object) => () =>
      Promise.resolve(
        Response.json({ identity: did, socket: "/s", ...description }),
      );
    for (const signature of [{ form: "later" }, "abc"]) {
      expect(await rowServer("https://example.test", advertise({ signature })))
        .toBe(did);
    }
    await expect(
      rowServer("https://example.test", advertise({ identity: "not a did" })),
    ).rejects.toThrow("EACCES");
  });
});
