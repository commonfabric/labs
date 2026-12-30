/** Checks the session protocol against the native CRAB encoder. */

import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import {
  type Bytes,
  decodeClientMessage,
  decodeMessage,
  decodeServerMessage,
  encodeMessage,
  FrameReader,
  MAX_FRAME_BYTES,
  type RowMessage,
} from "../src/mod.ts";

import { FrameWriter } from "../src/protocol/binary.ts";
import { limits } from "../src/protocol/limits.ts";
import {
  readObservation,
  readResponse,
  type Reason,
  writeObservation,
  writeResponse,
} from "../src/protocol/outcome.ts";
import { textLost } from "../src/render/renderer.ts";
import * as abi from "../../core/abi/browser-codec.ts";

describe("protocol", () => {
  const empty = new Uint8Array();
  const bytes = Uint8Array.of(0, 0xff);
  const text = "\uFEFF\ud800\uFFFD\udc00\uD83D\uDE00";
  const window = { cursor: bytes, count: 50 };
  const positions = { space: 9_007_199_254_740_999n, user: 12n };
  const dictionaries = { plans: bytes, identifiers: bytes, labels: bytes };

  const messages: readonly RowMessage[] = [
    {
      kind: "subscribe",
      subId: 1,
      requestId: 11,
      space: "0100",
      instance: "0080",
      view: 2,
      parameters: bytes,
      window,
      heldPlanHashes: ["a".repeat(64), "b".repeat(64)],
      positions,
      includeChanges: true,
    },
    { kind: "window", subId: 1, requestId: 12, window },
    { kind: "unsubscribe", subId: 1 },
    {
      kind: "event",
      clientEventId: "00d8",
      space: "0100",
      instance: "0080",
      handler: 3,
      createdAtMs: 12.5,
      owningRow: bytes,
      arguments: bytes,
      sessionValues: empty,
      dependencies: ["ff00"],
      evidence: empty,
    },
    {
      kind: "first",
      seq: 1n,
      subId: 1,
      requestId: 11,
      positions,
      ...dictionaries,
      rows: bytes,
      supportRows: bytes,
      changes: empty,
    },
    {
      kind: "frame",
      seq: 2n,
      ...dictionaries,
      deltas: [{ subId: 1, requestId: 12, positions, delta: bytes }],
      outcomes: [
        {
          clientEventId: "61",
          kind: "committed",
          generation: 1n,
          positions,
          result: { kind: "value", value: { kind: "bytes", value: bytes } },
          minted: [],
        },
        {
          clientEventId: "62",
          kind: "refused",
          generation: 1n,
          reason: { class: "handler", detail: text },
        },
        { clientEventId: "63", kind: "fault", generation: 1n },
        { clientEventId: "64", kind: "busy", retryAfterMs: 120 },
        { clientEventId: "65", kind: "plan-changed", generation: 1n },
      ],
    },
    { kind: "refusal", seq: 3n, subId: 1, requestId: 12, reason: "refused" },
    {
      kind: "refusal",
      seq: 4n,
      subId: 1,
      requestId: 12,
      reason: "busy",
      retryAfterMs: 0,
    },
    {
      kind: "refusal",
      seq: 6n,
      subId: 1,
      requestId: 12,
      reason: "refused",
      code: "budget",
      bound: { limit: "elements", value: 4096n },
    },
    { kind: "stream", seq: 5n, subId: 1, hole: bytes, text },
    {
      kind: "designateRoot",
      clientEventId: "00d8",
      space: "0100",
      instance: "0080",
    },
  ];

  it("skips unknown CALL-14 classes and their details", () => {
    const frame = messages.find((m) => m.kind === "frame")!;
    const encoded = encodeMessage({
      ...frame,
      outcomes: [{
        clientEventId: "62",
        kind: "refused",
        generation: 1n,
        reason: { class: "handler", detail: "x" },
      }],
    });
    // The class precedes a six-byte text payload and two extension counts.
    const offset = encoded.length - (1 + 4 + 6 + 4 + 4);
    expect(encoded[offset]).toBe(4);
    encoded[offset] = 255;
    const result = decodeServerMessage(encoded);
    if (result.kind !== "frame") throw new Error("Missing event frame");
    expect(result.outcomes).toEqual([{
      clientEventId: "62",
      kind: "refused",
      generation: 1n,
      reason: { class: "unknown" },
    }]);
  });

  it("reads an outcome of an unknown kind, and the outcome after it (CONN-28)", () => {
    const frame = messages.find((m) => m.kind === "frame")!;
    const outcomes = [
      { clientEventId: "62", kind: "unknown" as const },
      { clientEventId: "63", kind: "fault" as const, generation: 1n },
    ];
    const result = decodeServerMessage(encodeMessage({ ...frame, outcomes }));
    if (result.kind !== "frame") throw new Error("Missing event frame");
    expect(result.outcomes).toEqual(outcomes);
  });

  it("reads a refusal with an unknown reason as a refusal of that request (CONN-28)", () => {
    const refusal = {
      kind: "refusal" as const,
      seq: 3n,
      subId: 1,
      requestId: 12,
      reason: "refused" as const,
    };
    const unknown = { ...refusal, code: "unknown" as const };
    expect(decodeServerMessage(encodeMessage(unknown))).toEqual(unknown);
    expect(decodeServerMessage(encodeMessage(refusal))).toEqual(refusal);
  });

  it("reads that a committed event lost a value, and skips an unknown tag", () => {
    const frame = messages.find((m) => m.kind === "frame")!;
    const committed = {
      clientEventId: "62",
      kind: "committed" as const,
      generation: 1n,
      positions: { space: 3n },
      result: { kind: "withheld" as const },
      minted: [],
    };
    const lost = { ...committed, notKept: { fields: [], others: true } };
    const encoded = encodeMessage({ ...frame, outcomes: [lost] });
    const read = () => {
      const message = decodeServerMessage(encoded);
      if (message.kind !== "frame") throw new Error("Missing event frame");
      return message.outcomes;
    };
    expect(read()).toEqual([lost]);
    // One extension without content, then the frame's own extension count.
    const notice = encoded.length - (1 + 4 + 4);
    expect(encoded.slice(notice - 4, notice + 5)).toEqual(
      new Uint8Array([1, 0, 0, 0, 4, 0, 0, 0, 0]),
    );
    encoded[notice] = 200;
    expect(read()).toEqual([committed]);
  });

  it("reads the names of the lost fields within their limits", () => {
    const frame = messages.find((m) => m.kind === "frame")!;
    const reply = (fields: readonly string[], others = false) => ({
      clientEventId: "62",
      kind: "committed" as const,
      generation: 1n,
      positions: { space: 3n },
      result: { kind: "withheld" as const },
      minted: [],
      notKept: { fields, others },
    });
    const write = (fields: readonly string[], others?: boolean) =>
      encodeMessage({ ...frame, outcomes: [reply(fields, others)] });
    const eight = Array.from({ length: 8 }, (_, n) => `${n}`);
    for (
      const [fields, others] of [
        [["note"], false],
        [["ü".repeat(64)], false],
        [eight, true],
      ] as const
    ) {
      const message = decodeServerMessage(write(fields, others));
      expect(message.kind === "frame" && message.outcomes)
        .toEqual([reply(fields, others)]);
    }
    for (const fields of [[...eight, "8"], [""], ["ü".repeat(65)]]) {
      expect(() => write(fields)).toThrow(RangeError);
    }
    // Without a name, the notice itself says that something was lost.
    expect(() => write([], false)).toThrow(TypeError);

    // The bytes before the content end with its tag and its length.
    const base = encodeMessage({ ...frame, outcomes: [reply(["a"])] });
    const tail = [0, 1, 0, 0, 0, 1, 0, 0, 0, 97];
    const at = base.lastIndexOf(97) - tail.length + 1;
    expect([...base.slice(at, at + tail.length)]).toEqual(tail);
    const refused: [number, number][] = [
      [0, 2], // Not a flag.
      [1, 0], // No name, and bytes after the list.
      [1, 9], // More names than the limit.
      [5, 0], // An empty name.
      [6, 1], // A name that is longer than the content.
      [9, 255], // Not UTF-8.
    ];
    for (const [offset, byte] of refused) {
      const broken = base.slice();
      broken[at + offset] = byte;
      expect(() => decodeServerMessage(broken)).toThrow();
    }
  });

  it("keeps a future session or unsupported case but needs a known role", () => {
    const frame = messages.find((m) => m.kind === "frame")!;
    const encode = (reason: Reason) =>
      encodeMessage({
        ...frame,
        outcomes: [{
          clientEventId: "62",
          kind: "refused",
          generation: 1n,
          reason,
        }],
      });
    const encoded = encode({ class: "session", case: "scope" });
    // The case precedes two extension counts.
    const offset = encoded.length - (1 + 4 + 4);
    expect(encoded[offset]).toBe(1);
    encoded[offset] = 255;
    const result = decodeServerMessage(encoded);
    if (result.kind !== "frame") throw new Error("Missing event frame");
    const [outcome] = result.outcomes;
    if (outcome.kind !== "refused") throw new Error("Missing refusal");
    expect(outcome.reason).toEqual({ class: "session" });
    expect(encode(outcome.reason)).toEqual(encoded);
    for (
      const reason of [
        { class: "role", case: "owner" },
        { class: "unsupported", case: "branch" },
      ] as const
    ) {
      const frame = encode(reason);
      frame[offset] = 255;
      const decoded = decodeServerMessage(frame);
      if (decoded.kind !== "frame") throw new Error("Missing frame");
      const [refused] = decoded.outcomes;
      if (refused.kind !== "refused") throw new Error("Missing refusal");
      expect(refused.reason).toEqual({
        class: reason.class === "role" ? "unavailable" : "unsupported",
      });
    }
  });

  it("round-trips every CALL-29 bound with its value", () => {
    expect([...limits]).toEqual([
      "event-bytes",
      "fuel",
      "commit-pages",
      "elements",
      "value-bytes",
      "rows",
      "hops",
      "call-depth",
      "value-depth",
      "daily-calls",
    ]);
    for (const limit of limits) {
      const message = {
        kind: "refusal" as const,
        seq: 1n,
        subId: 1,
        requestId: 2,
        reason: "refused" as const,
        code: "budget" as const,
        bound: { limit, value: 1n << 40n },
      };
      expect(decodeServerMessage(encodeMessage(message))).toEqual(message);
    }
  });

  it("round trips the label of a refusal without a detail", () => {
    const reply = {
      kind: "refused",
      generation: 1n,
      reason: { class: "budget" },
      dispositionLabel: { id: 1, label: "0000000000000000" },
    } as const;
    const w = new FrameWriter("payload");
    writeResponse(w, reply);
    expect(readResponse(new FrameReader(w.finish(), "payload"))).toEqual(reply);
    expect(() =>
      writeResponse(new FrameWriter("payload"), {
        ...reply,
        kind: "undisclosed",
      })
    ).toThrow();
  });

  it("validates observations even when it skips a future bound", async () => {
    const path = new URL("../../core/server/tests/limits.hex", import.meta.url);
    const vectors = (await Deno.readTextFile(path)).trim().split("\n");
    expect(vectors.length).toBe(limits.length + 6);
    for (const [index, vector] of vectors.entries()) {
      const w = new FrameWriter("payload");
      w.blob(Uint8Array.fromHex(vector));
      const bytes = w.finish();
      const decode = () => readResponse(new FrameReader(bytes, "payload"));
      if (index >= limits.length + 2) {
        expect(decode).toThrow();
        continue;
      }
      const reply = decode();
      const bare = {
        kind: "refused",
        generation: 1n,
        reason: { class: "budget" },
      };
      if (index >= limits.length) {
        expect(reply).toEqual(bare);
        continue;
      }
      expect(reply).toEqual({
        ...bare,
        reason: {
          class: "budget",
          detail: { limit: limits[index], value: 1n << 40n },
        },
        detailLabel: { id: 1, label: "0000000000000000" },
      });
      const encoded = new FrameWriter("payload");
      writeResponse(encoded, reply);
      expect(encoded.finish()).toEqual(bytes);
    }
  });

  it("reads the refusals of a later server as every client does (CONN-6, CALL-28)", async () => {
    // A later class sends what it states as a detail, so its label has tag 2,
    // and the client skips both. A later case of a class that states one keeps
    // tag 5.
    const path = new URL(
      "../../core/server/tests/later-refusals.hex",
      import.meta.url,
    );
    const vectors = (await Deno.readTextFile(path)).trim().split("\n");
    expect(vectors.length).toBe(16);
    const dispositionLabel = { id: 1, label: "0000000000000000" };
    const read = [
      { reason: { class: "unavailable" }, dispositionLabel },
      { reason: { class: "session" }, dispositionLabel },
      { reason: { class: "unsupported" }, dispositionLabel },
      { reason: { class: "unknown" }, dispositionLabel },
      ...Array(4).fill({ reason: { class: "unknown" } }),
    ];
    for (const [index, vector] of vectors.entries()) {
      const w = new FrameWriter("payload");
      w.blob(Uint8Array.fromHex(vector));
      const decode = () => readResponse(new FrameReader(w.finish(), "payload"));
      const line = `line ${index + 1}`;
      if (index >= read.length) expect(decode, line).toThrow();
      else {
        expect(decode(), line).toEqual({
          kind: "refused",
          generation: 1n,
          ...read[index],
        });
      }
    }
  });

  it("reads a label with every kind of integrity claim", async () => {
    const path = new URL(
      "../../core/protocol/tests/label.hex",
      import.meta.url,
    );
    const label = (await Deno.readTextFile(path)).trim();
    const entry = { id: 1, label };
    expect(readObservation(writeObservation(entry))).toEqual(entry);
    expect(() => writeObservation({ id: 1, label: label.slice(0, -2) }))
      .toThrow();
    expect(() => writeObservation({ id: 1, label: `${label}00` })).toThrow();
  });

  it("matches the Rust server vectors byte for byte", async () => {
    const path = new URL(
      "../../core/server/tests/protocol-vectors.hex",
      import.meta.url,
    );
    const vectors = (await Deno.readTextFile(path)).trim().split("\n");
    expect(messages.map((message) => encodeMessage(message).toHex())).toEqual(
      vectors,
    );
  });

  for (const message of messages) {
    const detail = message.kind === "refusal"
      ? ` (${("code" in message && message.code) || message.reason})`
      : "";
    it(`round-trips \`${message.kind}\`${detail}`, () => {
      const encoded = encodeMessage(message);
      const decoded = "seq" in message
        ? decodeServerMessage(encoded)
        : decodeClientMessage(encoded);
      expect(decoded).toEqual(message);
      if (decoded.kind === "unknown") throw new Error("Expected a known kind");
      expect(encodeMessage(decoded)).toEqual(encoded);
    });
  }

  it("preserves individual UTF-16 code units on the wire", () => {
    const message = {
      kind: "stream",
      seq: 1n,
      subId: 1,
      hole: empty,
      text: "\uFEFF\ud800\uFFFD\udc00",
    } as const;
    const encoded = encodeMessage(message);
    expect([...encoded.slice(-12, -4)]).toEqual([
      0xff,
      0xfe,
      0,
      0xd8,
      0xfd,
      0xff,
      0,
      0xdc,
    ]);
    expect(decodeMessage(encoded)).toEqual(message);
  });

  it("uses one encoding for the held plan set", () => {
    const subscribe = messages.find((message) => message.kind === "subscribe")!;
    const encoded = encodeMessage(subscribe);
    expect(encodeMessage({
      ...subscribe,
      heldPlanHashes: [...subscribe.heldPlanHashes].reverse(),
    })).toEqual(encoded);
    expect(() =>
      encodeMessage({
        ...subscribe,
        heldPlanHashes: [
          subscribe.heldPlanHashes[0]!,
          subscribe.heldPlanHashes[0]!,
        ],
      })
    ).toThrow("Duplicate frame field");

    const changed = encoded.slice();
    const firstHash = changed.indexOf(0xaa);
    changed.set(Uint8Array.fromHex("c".repeat(64)), firstHash);
    expect(() => decodeMessage(changed)).toThrow("Unsorted plan hashes");
  });

  it("rejects every truncated prefix and a trailing byte for each message", () => {
    for (const message of messages) {
      const encoded = encodeMessage(message);
      for (let length = 0; length < encoded.length; length++) {
        expect(() => decodeMessage(encoded.subarray(0, length))).toThrow();
      }
      const padded = new Uint8Array(encoded.length + 1);
      padded.set(encoded);
      expect(() => decodeMessage(padded)).toThrow("Trailing frame bytes");
    }
  });

  it("rejects unsupported headers, lengths, and directions", () => {
    const stream = encodeMessage({
      kind: "stream",
      seq: 1n,
      subId: 1,
      hole: empty,
      text: "x",
    });
    const corrupt = (offset: number, value: number): Bytes => {
      const result = stream.slice();
      result[offset] = value;
      return result;
    };
    expect(() => decodeMessage(corrupt(0, 0))).toThrow("Invalid CRAB header");
    expect(() => decodeMessage(corrupt(4, 2))).toThrow("Invalid CRAB header");
    expect(decodeMessage(corrupt(5, 255))).toEqual({
      kind: "unknown",
      tag: 255,
    });
    expect(() => decodeMessage(corrupt(22, 255))).toThrow("Truncated frame");
    expect(() => decodeMessage(corrupt(28, 255))).toThrow(
      "Oversized text field",
    );
    expect(() => decodeClientMessage(stream)).toThrow("Expected a client");
    expect(() =>
      decodeServerMessage(encodeMessage({
        kind: "unsubscribe",
        subId: 1,
      }))
    ).toThrow("Expected a server");
  });

  describe("source messages", () => {
    const planHash = "ab".repeat(32);
    const otherHash = "cd".repeat(32);
    const bundle = {
      entry: "a.ts",
      modules: new Map([
        ["a.ts", Uint8Array.of(97, 13, 10)],
        ["\uE000.ts", empty],
        ["\u{10000}.ts", Uint8Array.of(0)],
      ]),
    };
    const locked = { ...bundle, lock: bytes };
    const save = { kind: "save", space: "0100" } as const;
    const saved = { kind: "saved", requestId: 2 } as const;
    const diagnostic = {
      file: "a.ts",
      line: 12,
      column: 3,
      rule: "D16",
      message: "limit 🪶",
    };
    const reply = { kind: "bundle", requestId: 4 } as const;
    const found = {
      kind: "found",
      planHash,
      bundleHash: "ef".repeat(32),
      compilerVersion: "v1",
    } as const;
    const vectors: readonly RowMessage[] = [
      { ...save, requestId: 1, bundle, lockMode: "init" },
      {
        ...save,
        requestId: 2,
        bundle: locked,
        lockMode: "update",
        expectedPlanHash: planHash,
      },
      { ...save, requestId: 3, bundle: locked, lockMode: "check" },
      { kind: "source", requestId: 4, space: "0100", planHash },
      {
        ...saved,
        seq: 1n,
        result: {
          kind: "accepted",
          outcome: {
            kind: "committed",
            requestId: 2,
            generation: 1n,
            positions: { space: 7n },
            minted: [],
            result: { kind: "value", value: { kind: "bytes", value: bytes } },
          },
          planHash,
          subPlanHashes: [otherHash],
          lock: bytes,
          diagnostics: [{ ...diagnostic, severity: "notice" }],
        },
      },
      {
        ...saved,
        seq: 2n,
        result: {
          kind: "rejected",
          diagnostics: [{ ...diagnostic, severity: "error" }],
        },
      },
      { ...saved, seq: 3n, result: { kind: "busy", retryAfterMs: 250 } },
      {
        ...saved,
        seq: 4n,
        result: {
          kind: "mismatch",
          expectedPlanHash: otherHash,
          planHash,
          compilerVersion: "v1",
        },
      },
      { ...saved, seq: 5n, result: { kind: "refused" } },
      { ...saved, seq: 6n, result: { kind: "fault" } },
      {
        ...reply,
        seq: 7n,
        result: {
          ...found,
          ...locked,
          declaration: { module: "\uE000.ts", export: "part" },
          debug: Uint8Array.of(7, 8),
        },
      },
      { ...reply, seq: 8n, result: { ...found, ...bundle } },
      { ...reply, seq: 9n, result: { kind: "no-source", planHash } },
      {
        ...reply,
        seq: 10n,
        result: { kind: "refused", planHash, reason: "refused" },
      },
    ];

    it("matches the pinned bytes and Rust browser vectors in both directions", {
      ignore:
        Deno.permissions.querySync({ name: "run", command: "cargo" }).state !==
          "granted",
    }, async () => {
      const cwd = new URL("../../core/", import.meta.url);
      const pinned =
        (await Deno.readTextFile(new URL("abi/tests/source.hex", cwd))).trim()
          .split("\n");
      const result = await new Deno.Command("cargo", {
        cwd,
        args: [
          "run",
          "--locked",
          "--offline",
          "-q",
          "--example",
          "browser_vectors",
          "--",
          "--source",
        ],
      }).output();
      if (!result.success) {
        throw new Error(new TextDecoder().decode(result.stderr));
      }
      const rust = new FrameReader(result.stdout, "payload");
      expect(pinned.length).toBe(vectors.length);
      for (const [index, message] of vectors.entries()) {
        const frame = rust.blob();
        expect(frame.toHex()).toBe(pinned[index]);
        expect(encodeMessage(message)).toEqual(frame);
        const decoded = "seq" in message
          ? abi.decodeServerMessage(frame)
          : abi.decodeClientMessage(frame);
        expect(decoded).toEqual(message);
        if (decoded.kind === "unknown") {
          throw new Error("Expected a source message");
        }
        expect(abi.encodeMessage(decoded)).toEqual(frame);
        const wrong = "seq" in message
          ? decodeClientMessage
          : decodeServerMessage;
        expect(() => wrong(frame)).toThrow();
        expect(() => abi.browserCoreCodec.encodeDelivery(frame, 1n, "live"))
          .toThrow();
        for (let n = 0; n < frame.length; n++) {
          expect(() => decodeMessage(frame.subarray(0, n))).toThrow();
        }
        const padded = new Uint8Array(frame.length + 1);
        padded.set(frame);
        expect(() => decodeMessage(padded)).toThrow("Trailing frame bytes");
      }
      rust.end();
    });

    it("sorts modules in UTF-8 order and rejects duplicate or unsorted wire keys", () => {
      const message = {
        ...save,
        requestId: 1,
        bundle,
        lockMode: "init",
      } as const;
      const frame = encodeMessage(message);
      const reversed = new Map([...bundle.modules].reverse());
      expect(
        encodeMessage({ ...message, bundle: { ...bundle, modules: reversed } }),
      ).toEqual(frame);
      for (const byte of [97, 65]) {
        const changed = frame.slice();
        changed.set([byte, 0], 59);
        expect(() => decodeMessage(changed)).toThrow(
          "Unsorted or duplicate modules",
        );
      }
      for (
        const entry of [
          "b.ts",
          "../a.ts",
          "/a.ts",
          "a//b.ts",
          "a\\b.ts",
          "\ud800.ts",
          "x".repeat(1025),
        ]
      ) {
        const modules = entry === "b.ts"
          ? bundle.modules
          : new Map([[entry, bytes]]);
        expect(() => encodeMessage({ ...message, bundle: { entry, modules } }))
          .toThrow();
      }
    });

    it("rejects invalid flags, tags, identifiers, locations and lengths", () => {
      const corrupt = (index: number, offset: number, value: number) => {
        const frame = encodeMessage(vectors[index]!);
        frame[offset] = value;
        expect(() => decodeMessage(frame)).toThrow();
      };
      corrupt(0, 24, 98);
      corrupt(0, 35, 1);
      corrupt(0, 40, 47);
      corrupt(0, 51, 1);
      corrupt(0, 52, 0xff);
      corrupt(0, 60, 0xd8);
      corrupt(0, 90, 2);
      corrupt(0, 91, 3);
      corrupt(0, 92, 2);
      corrupt(3, 10, 0);
      corrupt(4, 10, 0);
      corrupt(5, 39, 0);
      corrupt(5, 43, 0);
      corrupt(5, 57, 1);
      corrupt(5, 57, 2);
      corrupt(6, 22, 6);
      corrupt(13, 54, 3);
      for (const hash of ["ab", planHash.toUpperCase(), planHash + "00"]) {
        expect(() =>
          encodeMessage({
            kind: "source",
            requestId: 1,
            space: "01",
            planHash: hash,
          })
        ).toThrow();
      }
      const modules = new Map(
        Array.from({ length: 4097 }, (_, i) => [i + ".ts", empty] as const),
      );
      expect(() =>
        encodeMessage({
          ...save,
          requestId: 1,
          lockMode: "init",
          bundle: { entry: "0.ts", modules },
        })
      ).toThrow("Too many modules");
      const huge = new Uint8Array(MAX_FRAME_BYTES + 1);
      huge.set(encodeMessage(vectors[0]!));
      expect(() => decodeMessage(huge)).toThrow("Oversized frame");
      expect(() =>
        encodeMessage({
          ...save,
          requestId: 1,
          lockMode: "check",
          bundle: { ...bundle, lock: huge },
        })
      ).toThrow("Oversized frame");
    });
  });
});

describe("CLIENT-7", () => {
  it("requires the exact page export after the opening choice", () => {
    const message = {
      kind: "subscribe" as const,
      subId: 1,
      requestId: 2,
      space: "0100",
      instance: "0080",
      view: 0,
      page: "private" as const,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 10 },
      heldPlanHashes: [],
      includeChanges: false,
    };
    const bytes = encodeMessage(message);
    expect(decodeClientMessage(bytes)).toEqual(message);
    // Keep the field length valid and prepend a UTF-8 byte order mark.
    const marked = Uint8Array.of(
      ...bytes.slice(0, -4),
      0xef,
      0xbb,
      0xbf,
      ...bytes.slice(-4),
    );
    const lengths = new DataView(marked.buffer);
    lengths.setUint32(6, marked.length - 10, true);
    lengths.setUint32(bytes.length - 9, 8, true);
    expect(() => decodeClientMessage(marked)).toThrow(
      "Invalid page subscription",
    );
  });

  it("subscribes with the values of the tab", () => {
    const message = {
      kind: "subscribe" as const,
      subId: 1,
      requestId: 2,
      space: "0100",
      instance: "0080",
      view: 0,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 10 },
      heldPlanHashes: [],
      includeChanges: false,
      sessionValues: Uint8Array.of(0, 0xff),
    };
    expect(decodeClientMessage(encodeMessage(message))).toEqual(message);
    const stated = { ...message, provenance: new Uint8Array(16) };
    expect(decodeClientMessage(encodeMessage(stated))).toEqual(stated);
  });
});

describe("CLIENT-88", () => {
  it("subscribes to a space without naming an instance", () => {
    const message = {
      kind: "subscribe" as const,
      space: "0100",
      subId: 1,
      requestId: 1,
      view: 0,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 10 },
      positions: { space: 0n, user: 0n },
      heldPlanHashes: [],
      includeChanges: false,
    };
    expect(decodeClientMessage(encodeMessage(message))).toEqual(message);
  });
});

describe("DATA-89", () => {
  it("requests a designation or removal without supplying an owner", () => {
    const message = {
      kind: "designateRoot" as const,
      clientEventId: "04",
      space: "0200",
    };
    for (const event of [message, { ...message, instance: "0300" }]) {
      expect(decodeClientMessage(encodeMessage(event))).toEqual(event);
    }
  });
});

describe("browserCoreCodec.decodeSubmit", () => {
  it("gives the message of a handler that refused in the browser", () => {
    const write = new FrameWriter("payload");
    write.u32(0);
    write.u32(1);
    write.u8(11);
    write.text("The list is full.");
    write.u8(0);
    const { changes, event } = abi.browserCoreCodec.decodeSubmit(
      write.finish(),
    );
    expect(event).toBeUndefined();
    expect(changes).toEqual([{
      kind: "Refused",
      event: undefined,
      reason: { class: "handler", detail: "The list is full." },
    }]);
  });

  it("names the pending events that a new one can run before", () => {
    const message = {
      kind: "event" as const,
      clientEventId: "07",
      instance: "0300",
      space: "0200",
      planHash: "11".repeat(32),
      handler: 1,
      createdAtMs: 5,
      arguments: new Uint8Array(),
      dependencies: [],
      sessionValues: new Uint8Array(),
    };
    const write = new FrameWriter("payload");
    write.u32(0);
    write.u32(0);
    write.u8(1);
    write.u32(7);
    write.blob(encodeMessage(message));
    write.list(["05", "0600"], (id) => write.identifier(id));
    const result = abi.browserCoreCodec.decodeSubmit(write.finish());
    expect(result).toMatchObject({
      subId: 7,
      event: message,
      independentOf: ["05", "0600"],
    });
  });
});

describe("browserCoreCodec.decodeChanges", () => {
  it("distinguishes lost text from a refusal of one view", () => {
    const write = new FrameWriter("payload");
    write.u32(0);
    write.u32(4);
    write.u8(15);
    write.u8(16);
    write.u32(7);
    write.u8(17);
    write.u32(8);
    write.u8(8);
    write.bool(true);
    write.identifier("ab");
    write.u8(12);
    write.blob(Uint8Array.of(0));
    const { changes } = abi.browserCoreCodec.decodeChanges(write.finish());
    expect(changes).toEqual([
      { kind: "Refused", event: undefined, reason: textLost },
      { kind: "ViewRefused", subId: 7 },
      { kind: "Ended", subId: 8 },
      {
        kind: "Refused",
        event: "ab",
        reason: { class: "session", case: "ended" },
      },
    ]);
  });

  it("gives the reason of a list that has no rows", () => {
    // A list that is pending or syncing still loads. The others failed.
    for (
      const [code, reason] of [
        [undefined, undefined],
        [0, "loading"],
        [1, "loading"],
        [2, "failed"],
        [3, "failed"],
      ] as const
    ) {
      const write = new FrameWriter("payload");
      write.u32(0);
      write.u32(1);
      write.u8(14);
      write.u8(0);
      write.u32(7);
      write.u32(2);
      write.u8(code === undefined ? 0 : 1);
      if (code !== undefined) write.u8(code);
      const { changes } = abi.browserCoreCodec.decodeChanges(write.finish());
      expect(changes).toEqual([{
        kind: "ListReason",
        list: { instance: 7, list: 2 },
        reason,
      }]);
    }
  });

  it("refuses a list reason that it does not know", () => {
    const write = new FrameWriter("payload");
    write.u32(0);
    write.u32(1);
    write.u8(14);
    write.u8(0);
    write.u32(7);
    write.u32(2);
    write.u8(1);
    write.u8(5);
    expect(() => abi.browserCoreCodec.decodeChanges(write.finish())).toThrow(
      "Invalid list reason",
    );
  });
});

describe("browserCoreCodec.encodeGesture", () => {
  const gesture = (payload: Record<string, unknown>) =>
    ({
      instance: 1,
      subId: 1,
      bindingIndex: 0,
      eventType: "click",
      handles: {},
      payload,
    }) as Parameters<typeof abi.browserCoreCodec.encodeGesture>[0];

  it("rejects out-of-range integers, null, unsupported values, and non-u32 Map keys", () => {
    for (
      const bad of [
        { n: 1n << 63n },
        { n: -(1n << 63n) - 1n },
        { a: null },
        { obj: { a: 1 } },
        { sym: Symbol("x") },
        { map: new Map<unknown, unknown>([["field", 1]]) },
        { map: new Map<unknown, unknown>([[-1, 1]]) },
        { map: new Map<unknown, unknown>([[1.5, 1]]) },
        { map: new Map<unknown, unknown>([[0x1_0000_0000, 1]]) },
      ]
    ) {
      expect(() => abi.browserCoreCodec.encodeGesture(gesture(bad)))
        .toThrow(RangeError);
    }
  });

  it("sorts record Map entries and appends the number of new baselines", () => {
    const encoded = abi.browserCoreCodec.encodeGesture(
      gesture({ rec: new Map([[3, "b"], [1, "a"]]) }),
      2,
    );
    const reader = new FrameReader(encoded);
    expect(reader.u8()).toBe(0);
    expect(reader.u32()).toBe(1);
    expect(reader.u32()).toBe(0);
    expect(reader.text()).toBe("click");
    expect(reader.u32()).toBe(0);
    expect(reader.u32()).toBe(1);
    expect(reader.text()).toBe("rec");
    expect(reader.u8()).toBe(9);
    expect(reader.u32()).toBe(2);
    expect([reader.u32(), reader.u8(), reader.text()]).toEqual([1, 4, "a"]);
    expect([reader.u32(), reader.u8(), reader.text()]).toEqual([3, 4, "b"]);
    expect(reader.u32()).toBe(2);
    reader.end();
  });
});
