import { expect } from "@std/expect";

import type { FabricPlainObject, FabricValue } from "@commonfabric/data-model";
import {
  JsonCodecEngine,
  membersWritten,
} from "@commonfabric/data-model/codec-json";
import { describe, it } from "@commonfabric/test-support/test";

import {
  decodeMemoryBoundary,
  encodeMemoryBoundary,
  MAX_UNTRUSTED_MESSAGE_SLOTS,
} from "../../v2.ts";
import {
  encodeGroupedCommitReads,
  expandCommitReads,
} from "../../v2/grouped-commit-reads.ts";
import { parseClientMessage } from "../../v2/server.ts";

describe("grouped commit reads", () => {
  const reads = Array.from({ length: 12 }, (_, index) => ({
    id: "of:grouped-document",
    seq: 11,
    scope: "user",
    branch: "branch",
    path: ["value", "", "~/", String(index)],
    ...(index % 3 === 0 ? {} : { nonRecursive: index % 3 === 1 }),
  }));
  const request: FabricPlainObject = {
    type: "transact",
    requestId: "submit",
    space: "space",
    sessionId: "session",
    commit: {
      localSeq: 20,
      operations: [],
      reads: {
        confirmed: [...reads, { ...reads[0], seq: 3 }, ...reads],
        pending: reads.map(({ seq, branch: _branch, ...rest }, index) => ({
          ...rest,
          basisSeq: seq,
          localSeq: index < 6 ? [1, 3] : [2, 3],
        })),
      },
    },
  };
  it("restores the ordered canonical commit including mode presence, branch, bases and pending layers", () => {
    const wire = encodeGroupedCommitReads(request)!;
    expect(wire.length).toBeLessThan(encodeMemoryBoundary(request).length);
    expect(
      encodeMemoryBoundary(
        parseClientMessage(wire, { groupedCommitReadsV1: true }),
      ),
    ).toBe(encodeMemoryBoundary(request));
    expect(parseClientMessage(wire)).toEqual({
      type: "invalid",
      requestId: "submit",
    });
  });
  it("enforces the slot limit on the expanded request", () => {
    const wire = encodeGroupedCommitReads(request)!;
    const inline = encodeMemoryBoundary(request);
    const limit = membersWritten(
      JsonCodecEngine.unwrapEncodedValueForTesting(wire),
    );
    expect(parseClientMessage(inline, { slotLimit: limit })?.type).toBe(
      "oversized",
    );
    expect(
      parseClientMessage(wire, { slotLimit: limit, groupedCommitReadsV1: true })
        ?.type,
    ).toBe("oversized");
  });
  it("admits the original slot boundary once headers, modes and prefixes have expanded", () => {
    const inline = encodeMemoryBoundary(request);
    const grouped = encodeGroupedCommitReads(request)!;
    const limit = membersWritten(
      JsonCodecEngine.unwrapEncodedValueForTesting(inline),
    );
    for (const payload of [inline, grouped]) {
      expect(
        parseClientMessage(payload, {
          groupedCommitReadsV1: true,
          slotLimit: limit,
        })?.type,
      ).toBe("transact");
      expect(
        parseClientMessage(payload, {
          groupedCommitReadsV1: true,
          slotLimit: limit - 1,
        })?.type,
      ).toBe("oversized");
    }
  });

  const withReads = (confirmed: FabricValue, pending: FabricValue = []) => ({
    ...request,
    commit: { reads: { confirmed, pending } },
  });

  it("preserves opaque inline reads and holes adjacent to a group", () => {
    const inline: FabricValue[] = [
      { ...reads[0], future: true },
      { ...reads[0], nonRecursive: null },
      { ...reads[0], path: null },
      { ...reads[0], seq: -1 },
      ...reads,
    ];
    inline.push({ ...reads[0], id: "other" });
    inline.length++;
    const input = withReads(inline);
    const payload = encodeGroupedCommitReads(input)!;
    const restored = expandCommitReads(
      decodeMemoryBoundary(payload) as FabricPlainObject,
      payload,
      1000,
    );
    expect(encodeMemoryBoundary(restored)).toBe(encodeMemoryBoundary(input));
    expect(encodeGroupedCommitReads(withReads(null))).toBeUndefined();
  });

  it("keeps reads inline when grouping adds slots past the endpoint limit", () => {
    const input = withReads(["first", "second"].map((field) => ({
      id: "doc",
      seq: 0,
      path: [field],
    })));
    const inline = encodeMemoryBoundary(input);
    const limit = membersWritten(
      JsonCodecEngine.unwrapEncodedValueForTesting(inline),
    );
    expect(encodeGroupedCommitReads(input)).toBeDefined();
    expect(encodeGroupedCommitReads(input, limit)).toBeUndefined();
  });

  it("keeps an inline frame at the protocol minimum admissible through a router", () => {
    const values: number[] = [];
    const input = {
      ...request,
      commit: {
        operations: [{ op: "set", id: "target", value: { value: values } }],
        reads: {
          confirmed: ["first", "second"].map((field) => ({
            id: "doc",
            seq: 0,
            path: [field],
          })),
          pending: [],
        },
      },
    };
    const overhead = membersWritten(
      JsonCodecEngine.unwrapEncodedValueForTesting(encodeMemoryBoundary(input)),
    );
    values.length = MAX_UNTRUSTED_MESSAGE_SLOTS - overhead;
    values.fill(0);
    expect(encodeGroupedCommitReads(input)).toBeUndefined();
    expect(encodeGroupedCommitReads(input, MAX_UNTRUSTED_MESSAGE_SLOTS + 10))
      .toBeDefined();
  });

  it("charges a repeated prefix even when the prefix alone would fill the budget", () => {
    const path = Array<string>(40).fill("field");
    const input = withReads(reads.map((read) => ({ ...read, path })));
    const payload = encodeGroupedCommitReads(input)!;
    const limit = membersWritten(
      JsonCodecEngine.unwrapEncodedValueForTesting(payload),
    );
    expect(() => encodeGroupedCommitReads(input, limit)).toThrow();
    expect(
      parseClientMessage(payload, {
        slotLimit: limit,
        groupedCommitReadsV1: true,
      })?.type,
    )
      .toBe("oversized");
  });

  it("leaves a group inline once its repeated prefix would exceed the expansion budget", () => {
    const prefix = "x".repeat(1024 * 1024);
    const large = Array.from({ length: 16 }, (_, i) => ({
      ...reads[0],
      path: [prefix, String(i)],
    }));
    expect(encodeGroupedCommitReads(withReads(large))).toBeUndefined();
    const group = [
      { id: reads[0].id, seq: 11 },
      [prefix],
      ...large.map((_, i) => [0, String(i)]),
    ];
    const marked = { ...withReads([group]), groupedReads: true };
    expect(parseClientMessage(encodeMemoryBoundary(marked), {
      groupedCommitReadsV1: true,
    })).toEqual({ type: "invalid", requestId: "submit" });
  });

  it("rejects ill-formed grouping metadata before commit admission", () => {
    const header = { id: reads[0].id, seq: 11 };
    const groups = [
      [header, [], [0]],
      [header, [], ...Array(17).fill([0])],
      [null, [], [0], [0]],
      [{ ...header, localSeq: [-1] }, [], [0], [0]],
      [header, [3], [0], [0]],
      [header, [], null, [0]],
    ];
    for (
      const input of [
        { ...request, groupedReads: false },
        { ...request, commit: null, groupedReads: true },
        { ...withReads(null), groupedReads: true },
        ...groups.map((g) => ({ ...withReads([g]), groupedReads: true })),
      ]
    ) {
      expect(parseClientMessage(encodeMemoryBoundary(input), {
        groupedCommitReadsV1: true,
      })).toEqual({ type: "invalid", requestId: "submit" });
    }
  });

  it("refuses a group carrying a malformed suffix", () => {
    const packet = {
      ...request,
      groupedReads: true,
      commit: {
        reads: {
          confirmed: [[{ id: "doc", seq: 1 }, [], [0], ["unknown"]]],
          pending: [],
        },
      },
    };
    expect(
      parseClientMessage(encodeMemoryBoundary(packet), {
        groupedCommitReadsV1: true,
      }),
    ).toEqual({ type: "invalid", requestId: "submit" });
  });
});
