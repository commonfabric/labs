import { expect } from "@std/expect";

import { parseAddressStrict } from "@commonfabric/row-client/address";
import {
  type Bytes,
  decodeClientMessage,
  decodeDescription,
  decodeResolution,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  type EventMessage,
  type EventOutcome,
  FrameReader,
  FrameWriter,
  type InterfaceExport,
  type SubscribeMessage,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { didFromDigest } from "../../row-client/src/identity/mod.ts";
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
const positions = { space: 1n, generation: 1n };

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
      callable: "atCommit",
      event: record("title"),
      result: { kind: "scalar", name: "unit" },
    }];

function ids(sub: SubscribeMessage) {
  const w = new FrameWriter("payload");
  w.u32(sub.subId);
  w.bytes(Uint8Array.fromHex(sub.instance!));
  w.bytes(Uint8Array.fromHex(plan));
  w.u32(sub.view);
  w.bool(false);
  return w.finish();
}

/** A packet-scoped label class is defined once and reused by every column. */
function rows(values: string[], delta = false) {
  const w = new FrameWriter("payload");
  w.u32(delta ? 1 : 0);
  if (delta) w.u8(3);
  w.u32(1);
  w.u32(0);
  w.u32(0);
  w.u32(values.length);
  for (const [index, text] of values.entries()) {
    w.u8(2);
    w.bytes(Uint8Array.fromHex(index ? second : first));
    w.bool(true);
    w.u32(0);
    if (!index) w.blob(Uint8Array.of(171));
    w.u32(1);
    w.u32(1);
    w.bool(true);
    w.bool(false);
    w.bool(true);
    w.u8(4);
    w.text(text);
    w.u32(1);
    w.u32(0);
    w.u32(0);
  }
  return w.finish();
}

/** A binary peer whose event delivery and settlement can be separated. */
function setup(binding = "owner", reopen?: () => Promise<RowPeer>) {
  let seq = 0n;
  let send: (bytes: Bytes) => void, close: () => void;
  const subscriptions = new Map<number, SubscribeMessage>();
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
      if (bytes[5] === 20) {
        const request = decodeResolution(bytes);
        if (request.kind !== "resolve") throw new Error();
        const { entity } = parseAddressStrict(request.address);
        const id = entity?.kind === "spaceInstance" ? admin : instance;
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
                target: entity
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
            exports: exportsFor(request.instance),
          }),
        );
        return;
      }
      const m = decodeClientMessage(bytes);
      if (m.kind === "event") sent.resolve(m);
      else if (m.kind === "subscribe") {
        subscriptions.set(m.view, m);
        send(encodeMessage({
          kind: "first",
          seq: ++seq,
          subId: m.subId,
          requestId: m.requestId,
          identifiers: ids(m),
          positions,
          plans: empty,
          labels: empty,
          supportRows: empty,
          rows: rows(
            m.view === 1 ? ["orders"] : m.view === 2 ? ["one", "two"] : ["2"],
          ),
        }));
      } else throw new Error("Unexpected request");
    },
  };
  const mount = new RowMountVfs(peer, {
    reopen,
    spaces: [did],
    authority: { host: "example.test", port: null },
    invalidate: (path) => invalidated.push(path),
    clientEventId: () => "ab",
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
  function update(replacement = false) {
    const sub = subscriptions.get(2)!;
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
              delta: rows(["changed"], true),
            }],
          },
      ),
    );
  }
  function revoke() {
    const { subId, requestId } = subscriptions.get(2)!;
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
    settle,
    update,
    revoke,
    invalidated,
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
  it("projects resolved names, views, label evidence, outputs and verb permissions", async () => {
    const { mount } = setup();
    expect(await mount.readdir("/")).toEqual([did]);
    expect(await mount.readdir(prefix)).toEqual(["~root", "~space", "orders"]);
    expect(await mount.readdir(prefix + "/~space")).toEqual(["names"]);
    expect(await mount.readdir(prefix + "/~root")).toEqual([
      "all",
      "total",
      "add",
    ]);
    expect(await mount.readdir(base)).toEqual(["all", "total", "add"]);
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

  it("withholds even a cached row and its label after access is lost", async () => {
    const { mount, revoke } = setup();
    await mount.read(row);
    revoke();
    await expect(mount.read(row)).rejects.toThrow("EACCES");
    await expect(mount.getxattr(row, "user.cf.label")).rejects.toThrow(
      "EACCES",
    );
    await expect(mount.write(verb, '{"title":"no"}')).rejects.toThrow("EACCES");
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

  it("delivers a refused verb as EACCES through the low-level FUSE callbacks", async () => {
    const { mount, sent, settle } = setup();
    const replies: number[] = [];
    const done = Promise.withResolvers<void>();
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
      fuse_reply_open: unused,
      fuse_reply_readlink: unused,
      fuse_reply_create: unused,
      fuse_reply_xattr: unused,
      fuse_reply_none: unused,
      fuse_add_direntry: unused,
    });
    let ino = 1n;
    const encoder = new TextEncoder();
    for (const name of [did, "orders", "add"]) {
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
    const data = encoder.encode('{"title":"refuse"}');
    handlers.write(
      null,
      ino,
      Deno.UnsafePointer.of(data),
      BigInt(data.length),
      0n,
      null,
    );
    await Promise.race([sent, done.promise]);
    expect(replies).toEqual([]);
    settle({
      kind: "refused",
      clientEventId: "ab",
      generation: 1n,
      reason: { class: "handler" },
    });
    await done.promise;
    expect(replies).toEqual([13]);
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
});
