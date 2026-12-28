/** T-CONN-1 checks the same CRAB vectors as the Rust server and source codecs. */

import { sha256 } from "@commonfabric/content-hash";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import corpus from "../../../core/abi/vectors/messages.json" with {
  type: "json",
};
import {
  type Bytes,
  FrameReader,
  FrameWriter,
  MAX_FRAME_BYTES,
  MAX_TEXT_UNITS,
} from "./binary.ts";
import {
  decodeClientMessage,
  decodeMessage,
  decodeOutcomeQuery,
  decodeServerMessage,
  decodeSettled,
  encodeMessage,
  encodeOutcomeQuery,
  encodeSettled,
  hasRoute,
  outcomeQuery,
  outcomeTarget,
  withoutDelivery,
} from "./codec.ts";
import {
  decodeTextEdit,
  editorField,
  editorFields,
  encodeTextEdit,
  maxEditors,
} from "./collaborative.ts";
import { COMPRESSED } from "./compressed.ts";
import { readCoseRecord } from "@commonfabric/identity/cose";
import {
  decodeMaterialMessage,
  decodeMaterialResponse,
  encodeMaterialMessage,
} from "./material.ts";
import type { RowMessage } from "./messages.ts";
import {
  decodeSpaceMessage,
  encodeSpaceMessage,
  genesisSigningBytes,
  inviteArguments,
  spaceReviewEvidence,
  spaceReviewSigningBytes,
} from "./space.ts";

/** Reads frames that a test of the Rust codec checks too. */
function frames(...files: string[]): Bytes[] {
  const core = new URL("../../../core/", import.meta.url);
  return files.flatMap((file) =>
    Deno.readTextFileSync(new URL(file, core)).trim().split("\n")
  ).map((hex) => Uint8Array.fromHex(hex));
}

/**
 * Messages about an editor, first as they are and then with `at`. The five
 * requests are before the updates. Then come the reasons for closing an editor
 * that only one with `at` gets, and one message with all updates.
 */
function editorFrames() {
  const all = frames("protocol/tests/collaborative.hex").slice(0, -2);
  const together = all.pop()!;
  const reasons = all.splice(-4);
  const half = all.length / 2;
  const pairs = all.slice(0, half).map((plain, i) => ({
    plain,
    placed: all[half + i]!,
  }));
  return {
    requests: pairs.slice(0, 5),
    updates: pairs.slice(5),
    reasons,
    together,
  };
}

/** The updates of a message for editors with `at`. */
function editorUpdates(frame: Bytes) {
  const message = decodeServerMessage(frame);
  if (message.kind !== "editors") throw new Error(message.kind);
  expect(encodeMessage(message)).toEqual(frame);
  const routed = { ...message, session: 7 };
  expect(decodeMessage(encodeMessage(routed))).toEqual(routed);
  return message.updates;
}

/** The editor of the shared vectors. */
const editor = { subId: 3, view: 2, hole: 1 };

/** What the editor of template 5 belongs to, mounted sixth in its tab. */
const at = {
  space: "a1".repeat(32),
  instance: "a2".repeat(32),
  path: [{ template: 7, row: "a4".repeat(32), slot: 8 }],
  planHash: "a3".repeat(32),
  template: 5,
  row: "a5".repeat(32),
  mount: 6,
};

/** Reads complete CRAB frames shared by every session codec check. */
function vectors(): Bytes[] {
  const { requests, updates, together } = editorFrames();
  return frames("server/tests/protocol-vectors.hex", "abi/tests/source.hex")
    .concat(
      [...requests, ...updates].map((frame) => frame.plain),
      together,
    );
}

/** Replaces the empty field list and accounts for it in the body length. */
function withFields(frame: Bytes, count: number, fields: number[]): Bytes {
  const result = new Uint8Array(frame.length + fields.length);
  result.set(frame);
  const view = new DataView(result.buffer);
  view.setUint32(6, result.length - 10, true);
  view.setUint32(frame.length - 4, count, true);
  result.set(fields, frame.length);
  return result;
}

describe("codec", () => {
  it("gives the envelope of a compressed message a kind that no other message has", () => {
    const envelope = new FrameWriter();
    envelope.messageKind(COMPRESSED);
    expect(hasRoute(COMPRESSED)).toBe(false);
    expect(decodeMessage(envelope.finishMessage([])).kind).toBe("unknown");
  });

  it("checks published material and skips unknown server fields", () => {
    const { accepted, skipped, invalid } = corpus.material;
    for (const hex of accepted) {
      const m = decodeMaterialMessage(Uint8Array.fromHex(hex));
      expect(encodeMaterialMessage(m).toHex()).toBe(hex);
    }
    const query = decodeMaterialMessage(Uint8Array.fromHex(skipped[0]));
    if (query.kind !== "materialRequest") throw new Error("Expected request");
    expect(query).toMatchObject({
      sourceSpace: "61".repeat(32),
      lineage: "62".repeat(32),
      generation: (1n << 63n) + 1n,
    });
    expect(encodeMaterialMessage(query).toHex()).toBe(accepted[0]);
    const reply = decodeMaterialResponse(Uint8Array.fromHex(skipped[1]), query);
    expect(reply.material).toEqual(Uint8Array.of(1, 255, 0));
    expect(encodeMaterialMessage(reply).toHex()).toBe(accepted[2]);
    expect(
      decodeMaterialResponse(Uint8Array.fromHex(accepted[3]), query).material,
    ).toBeNull();
    expect(() => decodeMaterialResponse(Uint8Array.fromHex(accepted[4]), query))
      .toThrow();
    expect(() =>
      decodeMaterialResponse(Uint8Array.fromHex(accepted[2]), {
        ...query,
        generation: 1n,
      })
    ).toThrow();
    for (const hex of invalid) {
      expect(() => decodeMaterialMessage(Uint8Array.fromHex(hex))).toThrow();
    }
  });

  it("preserves conditional saves, checks, receipts and invitation records", () => {
    const v = corpus.administration;
    const frames = v.frames.map((hex) => {
      const message = decodeMessage(Uint8Array.fromHex(hex));
      if (message.kind === "unknown") throw new Error("Missing decoder");
      expect(encodeMessage(message).toHex()).toBe(hex);
      return message;
    });
    expect(frames[0]).toMatchObject({ condition: { kind: "first" } });
    expect(frames[1]).toMatchObject({
      branch: 42n,
      check: true,
      condition: { kind: "expectedRevision", revision: 9n },
    });
    expect(frames[2]).toMatchObject({
      condition: { kind: "expectedPlan", planHash: "08".repeat(32) },
    });
    expect(frames[3]).toMatchObject({ revision: 10n });
    expect(frames[4]).toMatchObject({
      report: { refusal: "guard", changes: ["field π"] },
    });
    expect(frames[5]).toMatchObject({
      edits: [
        { section: "fields/42", name: "profile", renameTo: "principal" },
        { section: "exports", name: "output:π" },
      ],
    });
    expect(frames[6]).toMatchObject({
      check: true,
      result: { kind: "refused" },
      checkNotices: [{
        file: "a.ts",
        line: 12,
        column: 4,
        rule: "D18",
        severity: "notice",
        message: "Mixed π",
      }],
    });
    for (const hex of v.invalid) {
      expect(() => decodeMessage(Uint8Array.fromHex(hex))).toThrow();
    }
    const invite = {
      id: new Uint8Array(16).fill(7),
      role: 1,
      addressee: "02".repeat(32),
      uses: 1,
      expiresAtMs: 45000n,
      note: "Join π",
    } as const;
    expect(inviteArguments(invite).toHex()).toBe(v.invite);
    const named = inviteArguments({
      ...invite,
      spaceName: "Café",
      inviterName: "Renée",
    });
    expect(named.toHex()).toBe(v.namedInvite);
    expect(() => inviteArguments({ ...invite, spaceName: "🌻".repeat(201) }))
      .toThrow();
    const review = {
      space: "09".repeat(32),
      verbId: 5,
      arguments: Uint8Array.fromHex(v.invite),
      nonce: "08".repeat(32),
      gestureTimeMs: 101n,
      surface: "terminal",
    } as const;
    const signed = spaceReviewSigningBytes(review);
    const offset = new TextEncoder().encode("cf-space-review/v2\0").length +
      32 + 4;
    expect(signed.subarray(offset, offset + 32).toHex()).toBe(v.inviteDigest);
    const signedNames = spaceReviewSigningBytes({
      ...review,
      arguments: named,
    });
    expect(signedNames.subarray(offset, offset + 32).toHex()).toBe(
      v.namedInviteDigest,
    );
  });
  describe("space messages", () => {
    it("round-trips a template review and both positions (T-CLIENT-24)", () => {
      const { hex, value } = corpus.templateReview;
      const request = {
        ...value,
        kind: "review",
        action: { ...value.action, positions: { space: 31n, user: 42n } },
      } as const;
      expect(encodeSpaceMessage(request).toHex()).toEqual(hex);
      expect(decodeSpaceMessage(Uint8Array.fromHex(hex))).toEqual(request);
    });
    it("binds a pattern review to the instance and full verb ID", () => {
      const request = {
        kind: "review",
        space: "55".repeat(32),
        instance: "42".repeat(32),
        verbId: 0xf000_0001,
        requestId: 31,
      } as const;
      expect(decodeSpaceMessage(encodeSpaceMessage(request))).toEqual(request);
    });
    it("preserves the signed facts and canonical tags across Rust and TypeScript", () => {
      for (const v of [...corpus.spaces.accepted, ...corpus.spaces.skipped]) {
        const m = decodeSpaceMessage(Uint8Array.fromHex(v.hex));
        const tagged = { ...m, session: 42 };
        expect(decodeSpaceMessage(encodeSpaceMessage(tagged))).toEqual(tagged);
        expect(
          JSON.parse(
            JSON.stringify(m, (_, x) => typeof x === "bigint" ? String(x) : x),
          ),
        ).toEqual(v.value);
        expect(encodeSpaceMessage(m).toHex()).toBe(
          "canonical" in v ? v.canonical : v.hex,
        );
        if (m.kind === "create" && "signing" in v) {
          expect(genesisSigningBytes(m.genesis).toHex()).toBe(v.signing);
        }
      }
    });
    it("binds each surface to the core grant signing domain (T-SPACE-12)", () => {
      const grant = {
        space: "09".repeat(32),
        arguments: Uint8Array.fromHex(
          "02000000010000000520000000" + "02".repeat(32) + "020000000701000000",
        ),
        nonce: "08".repeat(32),
        gestureTimeMs: 101n,
        verbId: 1 as const,
      };
      const signed = spaceReviewSigningBytes({ ...grant, surface: "terminal" });
      expect(spaceReviewSigningBytes({ ...grant, surface: "shell" }).at(-1))
        .toBe(1);
      expect(spaceReviewSigningBytes({ ...grant, surface: "native" }).toHex())
        .toBe(
          corpus.spaces.nativeGrant,
        );
      expect(new Uint8Array(sha256(signed)).toHex()).toBe(
        "3c08ac2dba076150a31f008e7679d44752933d93750365e7f3f8f14500217e28",
      );
      const evidence = spaceReviewEvidence(
        signed,
        new Uint8Array(3309).fill(1),
        new Uint8Array(1952).fill(2),
      );
      const record = readCoseRecord(evidence);
      expect(record.payload).toEqual(signed);
      expect(record.signature).toEqual(new Uint8Array(3309).fill(1));
      expect(record.key).toEqual(new Uint8Array(1952).fill(2));
      expect(() =>
        spaceReviewEvidence(
          signed,
          new Uint8Array(3308),
          new Uint8Array(1952),
        )
      ).toThrow();
      expect(() =>
        spaceReviewEvidence(
          signed,
          new Uint8Array(3309),
          new Uint8Array(1951),
        )
      ).toThrow();
    });
    it("retains ended subscriptions alongside surviving deltas", () => {
      for (const [count, hex] of corpus.spaces.batches.entries()) {
        const frame = decodeServerMessage(Uint8Array.fromHex(hex));
        if (frame.kind !== "frame") throw new Error("Expected a batch");
        expect(frame.refusals).toEqual([{
          subId: 3,
          requestId: 9,
          code: "not-found",
        }]);
        expect(frame.deltas.length).toBe(count);
        expect(frame.deltas[0]?.positions.generation ?? frame.generation).toBe(
          8n,
        );
        expect(encodeMessage(frame).toHex()).toBe(hex);
        expect(() =>
          encodeMessage({
            ...frame,
            refusals: [...frame.refusals!, ...frame.refusals!],
          })
        ).toThrow();
      }
    });
    for (const v of corpus.spaces.refused) {
      it("rejects " + v.name, () => {
        expect(() => decodeSpaceMessage(Uint8Array.fromHex(v.hex))).toThrow();
      });
    }
  });

  describe("CALL-18", () => {
    it("distinguishes a missing space from a missing record", () => {
      const refusal = {
        kind: "refusal",
        seq: 2n,
        requestId: 9,
        subId: 0,
        reason: "refused",
        code: "not-found",
      } as const;
      expect(decodeServerMessage(encodeMessage(refusal))).toEqual(refusal);
      const subscription = { ...refusal, subId: 1 };
      const bytes = encodeMessage(subscription);
      expect(decodeServerMessage(bytes)).toEqual(subscription);
      // A request-scoped tag cannot close a subscription.
      bytes[26] = 2;
      expect(() => decodeServerMessage(bytes)).toThrow();
    });

    it("keeps the reason for an instance that the server cannot run", () => {
      for (const subId of [0, 1]) {
        const refusal = {
          kind: "refusal",
          seq: 2n,
          requestId: 9,
          subId,
          reason: "refused",
          code: "unavailable",
        } as const;
        expect(decodeServerMessage(encodeMessage(refusal))).toEqual(refusal);
      }
    });

    it("includes handler and owner in the target digest", () => {
      const site = { instance: "22".repeat(32), handler: 7 };
      const query = decodeOutcomeQuery(
        Uint8Array.fromHex(corpus.outcomes.accepted[0].hex),
      );
      expect(outcomeTarget(site)).toBe(query.target);
      expect(outcomeTarget({ ...site, handler: 8 })).not.toBe(query.target);
      expect(outcomeTarget({ ...site, owningRow: new Uint8Array(32) })).not
        .toBe(query.target);
    });
    it("matches browser gesture and provisional owner keys", async () => {
      const owner = new FrameWriter("payload");
      owner.identifier("42");
      owner.bytes(new Uint8Array(32).fill(11));
      owner.u64(17n);
      const event = {
        kind: "event",
        space: "11".repeat(32),
        instance: "22".repeat(32),
        handler: 7,
        createdAtMs: 1,
        owningRow: owner.finish(),
        dependencies: ["42"],
        clientEventId: "33".repeat(40),
        arguments: new Uint8Array(),
        sessionValues: new Uint8Array(),
      } as const;
      const query = await outcomeQuery(9, event);
      expect(await outcomeQuery(9, { ...event, session: 42 })).toEqual({
        ...query,
        session: 42,
      });
      expect(query.target).toBe(
        "5bca61d3f5e4a179825691c11264072beb2aec6a766326d95e049e968c1bda65",
      );
      expect(query.clientEventId).toBe(
        "e69e5e6f3541ea47026a711c50e1b0f79537e2898c0a72af9909c1702821ca6c",
      );
      const literal = await outcomeQuery(9, {
        ...event,
        clientEventId: query.clientEventId,
      });
      expect(literal.target).not.toBe(query.target);
      await expect(outcomeQuery(9, { ...event, dependencies: [] })).rejects
        .toThrow("Unknown allocation cause");
    });

    it("agrees with Rust on every query and settlement byte", () => {
      for (
        const v of [...corpus.outcomes.accepted, ...corpus.outcomes.skipped]
      ) {
        const bytes = Uint8Array.fromHex(v.hex);
        const m = bytes[5] === 24
          ? decodeOutcomeQuery(bytes)
          : decodeSettled(bytes);
        const tagged = { ...m, session: 42 };
        expect(
          tagged.kind === "outcome"
            ? decodeOutcomeQuery(encodeOutcomeQuery(tagged))
            : decodeSettled(encodeSettled(tagged)),
        ).toEqual(tagged);
        const encoded = m.kind === "outcome"
          ? encodeOutcomeQuery(m)
          : encodeSettled(m);
        const text = JSON.stringify(
          m,
          (_, value) => typeof value === "bigint" ? String(value) : value,
        );
        expect(JSON.parse(text)).toEqual(v.value);
        expect(encoded.toHex()).toBe("canonical" in v ? v.canonical : v.hex);
      }
    });
    for (const v of corpus.outcomes.refused) {
      it("rejects " + v.name, () => {
        const bytes = Uint8Array.fromHex(v.hex);
        expect(() =>
          bytes[5] === 24 ? decodeOutcomeQuery(bytes) : decodeSettled(bytes)
        ).toThrow();
      });
    }
  });

  it("preserves every UTF-16 code unit at the text limit", () => {
    const text = "\ufeff\ud800\0\udc00😀A\uffff".repeat(1_048_576 / 8);
    expect(text.length).toBe(MAX_TEXT_UNITS);
    const writer = new FrameWriter("payload");
    writer.text(text);
    const bytes = writer.finish();
    expect(bytes.length).toBe(4 + 2 * text.length);
    const reader = new FrameReader(bytes, "payload");
    expect(reader.text()).toBe(text);
    reader.end();

    expect(() => writer.text(text + "x")).toThrow(RangeError);
    const oversized = new Uint8Array(bytes.length + 2);
    oversized.set(bytes);
    new DataView(oversized.buffer).setUint32(0, text.length + 1, true);
    expect(() => new FrameReader(oversized, "payload").text()).toThrow(
      "Oversized text field",
    );
  });

  it("round-trips identifiers through the four-delegation open byte limit", () => {
    for (const length of [5_261, 65_536]) {
      const writer = new FrameWriter();
      const id = "ab".repeat(length);
      writer.identifier(id);
      expect(new FrameReader(writer.finish()).identifier()).toBe(id);
    }
    const oversized = new Uint8Array(65_537);
    const writer = new FrameWriter();
    expect(() => writer.identifier(oversized.toHex())).toThrow(
      "Invalid hex identifier",
    );
    writer.blob(oversized);
    expect(() => new FrameReader(writer.finish()).identifier()).toThrow(
      "Invalid identifier length",
    );
  });

  it("preserves unpaired UTF-16 units and disjoint editor changes", () => {
    const edit = {
      view: 2,
      subId: 3,
      hole: 1,
      base: 1n << 63n,
      changes: [
        { from: 0, to: 3, insert: "🦊" },
        { from: 5, to: 6, insert: "\ud800" },
      ],
    };
    const bytes = encodeTextEdit(edit);
    expect(bytes[0]).toBe(33);
    expect(decodeTextEdit(bytes)).toEqual(edit);
    expect(() => decodeTextEdit(bytes.subarray(0, -1))).toThrow();
    expect(() =>
      encodeTextEdit({ ...edit, changes: [...edit.changes].reverse() })
    ).toThrow();
    expect(() => encodeTextEdit({ ...edit, changes: [] })).toThrow();
  });

  it("says why an editor is closed only if its address has `at`", () => {
    const frames = editorFrames().reasons;
    const reasons = frames.map((frame) => {
      const update = editorUpdates(frame)[0]!.update;
      if (update.kind !== "editorClosed") throw new Error(update.kind);
      const plain = { ...editor, seq: 1n, ...update };
      expect(decodeMessage(encodeMessage(plain)))
        .toEqual({ ...plain, reason: "withheld" });
      return update.reason;
    });
    expect(reasons)
      .toEqual(["limit", "changed", "unsupported", "unavailable"]);
    // The reason follows the header, the sequence, the length and two kinds.
    const later = frames[0]!;
    for (const count of [0, maxEditors + 1]) {
      const bytes = later.slice();
      new DataView(bytes.buffer).setUint32(10 + 8 + 4 + 3, count, true);
      expect(() => decodeMessage(bytes)).toThrow();
    }
    later[10 + 8 + 4 + 2] = 0;
    expect(() => decodeMessage(later)).toThrow();
    later[10 + 8 + 4 + 2] = 99;
    expect(decodeMessage(later)).toEqual({
      kind: "editors",
      seq: 1n,
      updates: [{
        update: { kind: "editorClosed", reason: "unknown" },
        editors: [{ ...editor, at }],
      }],
    });
  });

  it("bounds the number of groups and editors in a delivery", () => {
    const update = { kind: "snapshot", version: 1n, text: "Milk" } as const;
    const encode = (count: number, groups = 1) => {
      const editors = Array(count).fill({ ...editor, at });
      return encodeMessage({
        kind: "editors",
        seq: 1n,
        updates: Array(groups).fill({ update, editors }),
      });
    };
    expect(() => encode(0)).toThrow();
    expect(() => encode(maxEditors + 1)).toThrow();
    expect(() => encode(1, 65_537)).toThrow();
    expect(decodeMessage(encode(maxEditors)).kind).toBe("editors");
  });

  it("names the instance and the template of an editor in a request", () => {
    for (const { plain, placed } of editorFrames().requests) {
      const message = decodeMessage(placed);
      expect(message).toEqual({ ...decodeMessage(plain), at });
      if (message.kind === "unknown") throw new Error("Missing decoder");
      expect(encodeMessage(message)).toEqual(placed);
      const routed = { ...message, session: 7 };
      expect(decodeMessage(encodeMessage(routed))).toEqual(routed);
      const field = Array.from(placed.subarray(plain.length));
      expect(() => decodeMessage(withFields(plain, 2, [...field, ...field])))
        .toThrow("Duplicate editor address");
      const [tag, length, ...rest] = field;
      expect(() =>
        decodeMessage(
          withFields(plain, 1, [tag!, length! - 1, ...rest.slice(0, -1)]),
        )
      ).toThrow();
    }
  });

  it("reads the updates of many editors from one message", () => {
    const { updates, reasons, together } = editorFrames();
    const each = updates.map(({ plain, placed }) => {
      const [group, ...others] = editorUpdates(placed);
      expect(others).toEqual([]);
      expect(group!.editors).toEqual([{ ...editor, at }]);
      expect(decodeMessage(plain))
        .toEqual({ ...editor, seq: 1n, ...group!.update });
      return group!.update;
    });
    for (const frame of reasons) each.push(editorUpdates(frame)[0]!.update);
    const editors = [6, 7].map((mount) => ({
      ...editor,
      at: { ...at, mount },
    }));
    expect(editorUpdates(together))
      .toEqual(each.map((update) => ({ update, editors })));

    // The kind of the first update follows the sequence and the length.
    together[10 + 8 + 4] = 35;
    expect(() => decodeMessage(together)).toThrow("Invalid editor delivery");
  });

  it("names the instance and the template of an editor in an edit", () => {
    const edit = {
      subId: 3,
      view: 2,
      hole: 1,
      base: 1n,
      changes: [{ from: 0, to: 0, insert: "A" }],
    };
    const [plain, placed] = frames("protocol/tests/collaborative.hex")
      .slice(-2);
    expect(encodeTextEdit(edit)).toEqual(plain);
    expect(encodeTextEdit({ ...edit, at })).toEqual(placed);
    expect(decodeTextEdit(plain!)).toEqual(edit);
    expect(decodeTextEdit(placed!)).toEqual({ ...edit, at });
    expect(() => decodeTextEdit(placed!.subarray(0, 60))).toThrow();
    expect(() => encodeTextEdit({ ...edit, at: { ...at, space: "a1" } }))
      .toThrow("Invalid editor address");
  });

  it("reads at most 32 nested patterns around an editor", () => {
    const [step] = at.path;
    const place = (depth: number) => ({
      subId: 3,
      view: 2,
      hole: 1,
      at: { ...at, path: new Array<typeof step>(depth).fill(step) },
    });
    const [[tag, deepest]] = editorFields(place(32)) as [[number, Bytes]];
    expect(editorField(tag, deepest)).toEqual({ at: place(32).at });
    expect(() => editorFields(place(33))).toThrow("Too many patterns");

    // The number of patterns comes after the space and the instance.
    const deeper = new Uint8Array(deepest.length + 40);
    deeper.set(deepest);
    deeper.copyWithin(108, 68, deepest.length);
    new DataView(deeper.buffer).setUint32(64, 33, true);
    expect(() => editorField(tag, deeper)).toThrow("Invalid collection length");
  });

  it("rejects sibling records after admission is lost", () => {
    const bytes = editorFrames().updates[3]!.plain;
    bytes[30] = 0;
    expect(() => decodeServerMessage(bytes)).toThrow("Unadmitted presence");
  });

  describe("T-CONN-1", () => {
    it("round-trips every Rust kind and skips unknown tagged fields", () => {
      const kinds = {
        subscribe: 0,
        window: 1,
        unsubscribe: 2,
        event: 3,
        first: 4,
        frame: 5,
        refusal: 6,
        stream: 7,
        save: 8,
        source: 9,
        saved: 10,
        bundle: 11,
        designateRoot: 12,
        snapshot: 34,
        edit: 34,
        editorClosed: 34,
        editor: 35,
        presence: 36,
        editors: 45,
      } satisfies Record<RowMessage["kind"], number>;
      const seen = new Set<string>();
      for (const frame of vectors()) {
        const message = decodeMessage(frame);
        if (message.kind === "unknown") throw new Error("Missing decoder");
        seen.add(message.kind);
        expect(frame[5]).toBe(kinds[message.kind]);
        expect(new DataView(frame.buffer).getUint32(6, true)).toBe(
          frame.length - 10,
        );
        expect(encodeMessage(message)).toEqual(frame);
        expect(encodeMessage({ ...message, session: 0 })).toEqual(frame);
        const tagged = { ...message, session: 0xffff_ffff };
        expect(decodeMessage(encodeMessage(tagged))).toEqual(tagged);
        if (message.kind === "subscribe" || message.kind === "event") {
          const scoped = { ...message, branch: 1n << 63n };
          expect(decodeClientMessage(encodeMessage(scoped))).toEqual(scoped);
        }
        const decode = "seq" in message
          ? decodeServerMessage
          : decodeClientMessage;
        const fields = [87, 0, 0, 0, 0, 255, 3, 0, 0, 0, 1, 0, 2];
        const extended = withFields(frame, 2, fields);
        expect(decode(extended)).toEqual(message);
        expect(decode(frame)).toEqual(message);
      }
      expect(seen).toEqual(new Set(Object.keys(kinds)));
    });

    it("keeps the event plan separate from the instance and rejects ambiguous versions", () => {
      const frame = vectors().find((bytes) => bytes[5] === 3)!;
      const event = decodeClientMessage(frame);
      if (event.kind !== "event") throw new Error("Expected event");
      const versioned = { ...event, planHash: "ab".repeat(32) };
      const field = [1, 32, 0, 0, 0, ...new Array(32).fill(171)];
      expect(encodeMessage(versioned)).toEqual(withFields(frame, 1, field));
      expect(
        decodeClientMessage(withFields(frame, 2, [87, 0, 0, 0, 0, ...field])),
      ).toEqual(versioned);
      expect(() =>
        decodeClientMessage(withFields(frame, 2, [...field, ...field]))
      ).toThrow();
      expect(() => decodeClientMessage(withFields(frame, 1, [1, 0, 0, 0, 0])))
        .toThrow();
    });

    it("requires session values with subscription provenance in either field order", () => {
      const frame = vectors().find((bytes) => bytes[5] === 0)!;
      const sub = decodeClientMessage(frame);
      if (sub.kind !== "subscribe") throw new Error("Expected subscription");
      const provenance = new Uint8Array(16);
      const field = [12, 16, 0, 0, 0, ...provenance];
      expect(() => encodeMessage({ ...sub, provenance })).toThrow();
      expect(() => decodeClientMessage(withFields(frame, 1, field))).toThrow();
      const paired = { ...sub, provenance, sessionValues: Uint8Array.of(1) };
      expect(decodeClientMessage(encodeMessage(paired))).toEqual(paired);
      expect(
        decodeClientMessage(
          withFields(frame, 2, [...field, 10, 1, 0, 0, 0, 1]),
        ),
      ).toEqual(paired);
    });

    it("carries what the core states with an event, and removes its delivery number", () => {
      const frame = vectors().find((bytes) => bytes[5] === 3)!;
      const event = decodeClientMessage(frame);
      if (event.kind !== "event") throw new Error("Expected event");
      const statement = Uint8Array.of(7, 1, 0, 0, 0, 0, 0, 0, 2, 3);
      const stated = { ...event, statement };
      const bytes = encodeMessage(stated);
      const field = [12, 10, 0, 0, 0, ...statement];
      expect(bytes).toEqual(withFields(frame, 1, field));
      expect(decodeClientMessage(bytes)).toEqual(stated);
      // The bytes can be a part of a larger buffer.
      const part = new Uint8Array(bytes.length + 3);
      part.set(bytes, 3);
      const again = withoutDelivery(part.subarray(3));
      expect(again).toEqual(encodeMessage({
        ...event,
        statement: Uint8Array.of(0, 0, 0, 0, 0, 0, 0, 0, 2, 3),
      }));
      expect(part.subarray(3)).toEqual(bytes);
      expect(withoutDelivery(frame)).toBe(frame);
      expect(() =>
        decodeClientMessage(withFields(frame, 1, [12, 1, 0, 0, 0, 0]))
      )
        .toThrow();
      expect(() =>
        decodeClientMessage(withFields(frame, 2, [...field, ...field]))
      ).toThrow();
    });

    it("skips an unknown field of a text stream with the tag of an editor's place", () => {
      const message = {
        kind: "stream",
        seq: 1n,
        subId: 1,
        hole: Uint8Array.of(2),
        text: "A",
      } as const;
      const frame = withFields(encodeMessage(message), 1, [1, 1, 0, 0, 0, 9]);
      expect(decodeServerMessage(frame)).toEqual(message);
    });

    it("skips one opaque frame without interpreting its body", () => {
      const writer = new FrameWriter();
      writer.u8(254);
      writer.blob(Uint8Array.of(1, 255, 2));
      const unknown = writer.finish();
      const next = { kind: "unsubscribe", subId: 7 } as const;
      const skipped = { kind: "unknown", tag: 254 };
      expect(decodeServerMessage(unknown)).toEqual(skipped);
      expect([unknown, encodeMessage(next)].map(decodeClientMessage)).toEqual([
        skipped,
        next,
      ]);
      for (const length of [0, 2, 4, 0xffff_ffff]) {
        const invalid = unknown.slice();
        new DataView(invalid.buffer).setUint32(6, length, true);
        expect(() => decodeMessage(invalid)).toThrow();
      }
    });

    it("rejects incomplete or overflowing lengths and unclaimed bytes", () => {
      const malformed = [
        [],
        [87, 0],
        [87, 1, 0, 0, 0],
        [87, 255, 255, 255, 255, 0],
      ];
      for (const frame of vectors()) {
        for (const fields of malformed) {
          expect(() => decodeMessage(withFields(frame, 1, fields))).toThrow();
        }
        expect(() => decodeMessage(withFields(frame, 0xffff_ffff, [])))
          .toThrow();
        expect(() => decodeMessage(withFields(frame, 0, [1]))).toThrow();
        const bad = frame.slice();
        bad.fill(255, 6, 10);
        expect(() => decodeMessage(bad)).toThrow();
      }
    });

    it("counts the envelope and field list against the frame limit", () => {
      const message = {
        kind: "stream",
        seq: 1n,
        subId: 1,
        text: "",
        hole: new Uint8Array(),
      } as const;
      const capacity = MAX_FRAME_BYTES - encodeMessage(message).length;
      const hole = new Uint8Array(capacity + 1);
      const full = encodeMessage({ ...message, hole: hole.subarray(1) });
      expect(full.length).toBe(MAX_FRAME_BYTES);
      expect(decodeServerMessage(full).kind).toBe("stream");
      expect(() => encodeMessage({ ...message, hole })).toThrow(
        "Oversized frame",
      );
    });
  });
});
