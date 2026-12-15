import { expect } from "@std/expect";

import {
  type Described,
  type EventOutcome,
  FrameReader,
  type InterfaceField,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { fullScope, SigningKey } from "../../../row-client/src/identity/mod.ts";
import {
  buildToolsFromDescribed,
  deriveToolCallEventId,
  encodeToolArguments,
  formatToolOutcomeForModel,
  TurnHandleTable,
} from "./mod.ts";

describe("tools", () => {
  const id = "24".repeat(32);
  const ref: InterfaceField = {
    id: 4,
    name: "to",
    optional: false,
    label: "dynamic",
    type: { kind: "reference", rowType: 12 },
  };
  const text: InterfaceField = {
    id: 2,
    name: "body",
    optional: false,
    label: "policy(5)",
    type: { kind: "scalar", name: "string" },
  };
  const event = { kind: "record", fields: [ref, text] } as const;
  const verb = {
    id: 1,
    name: "send",
    description: "Send a note",
    parameters: [],
    effects: ["send"],
    requirements: ["writer"],
    work: {
      rowsReturned: false,
      changesSinceRead: false,
      relationsScanned: [],
      referenceHops: 0,
      otherSpaces: 0,
      firstResultRoundTrips: 1,
    },
    kind: "verb",
    event,
    result: ref.type,
    needsPerson: false,
    callable: "atCommit",
  } as const;
  const described: Described = {
    kind: "described",
    seq: 1n,
    requestId: 1,
    lineage: id,
    planHash: "13".repeat(32),
    exports: [
      verb,
      { ...verb, id: 2, name: "blocked", callable: "doesNotMeet" },
      { ...verb, id: 3, name: "edit", effects: ["write"] },
      { ...verb, id: 4, name: "invite", requirements: ["owner-gesture"] },
      { ...verb, id: 5, name: "external", effects: ["effect(7)"] },
      {
        ...verb,
        id: 6,
        name: "install",
        requirements: ["owner"],
        effects: ["create"],
      },
      {
        id: 7,
        name: "row",
        kind: "query",
        rows: event,
        parameters: [ref],
        effects: ["read"],
        requirements: [],
        work: verb.work,
      },
      {
        id: 8,
        name: "items",
        kind: "view",
        rows: event,
        parameters: [],
        effects: ["read"],
        requirements: [],
        work: verb.work,
      },
    ],
  };

  it("requires proposals for reviewed verbs regardless of name", () => {
    const tools = buildToolsFromDescribed({
      ...described,
      exports: [{ ...verb, name: "choose", needsPerson: true }],
    });
    expect(tools[0].toolClass).toBe("proposal-required");
  });

  it("preserves structural types, labels, descriptions and commit-time requirements", () => {
    const tools = buildToolsFromDescribed(described);
    expect(tools.map((t) => [t.name, t.toolClass])).toEqual([
      ["send", "effect"],
      ["edit", "write"],
      ["invite", "proposal-required"],
      ["external", "effect"],
      ["install", "write"],
      ["row", "read"],
      ["items", "read"],
    ]);
    expect(tools[0]).toEqual({ ...verb, input: event, toolClass: "effect" });
    expect(tools[5].input).toEqual({ kind: "record", fields: [ref] });
  });

  it("narrows the catalog by space, role, lineage and name", () => {
    const space = new SigningKey().did;
    const scope = { ...fullScope, spaces: [space], role: "writer" as const };
    expect(buildToolsFromDescribed(described, { scope, space: "other" }))
      .toEqual([]);
    const selected = buildToolsFromDescribed(described, {
      space,
      scope: {
        ...scope,
        verbs: [[Uint8Array.fromHex(id), "edit"], [
          Uint8Array.fromHex(id),
          "install",
        ], [new Uint8Array(32), "send"]],
      },
    });
    expect(selected.map((t) => t.name)).toEqual(["edit", "row", "items"]);
    expect(
      buildToolsFromDescribed(described, {
        space,
        scope: { ...scope, role: "reader" },
      })
        .map((t) => t.name),
    ).toEqual(["row", "items"]);
    expect(
      buildToolsFromDescribed(described, {
        space,
        scope: { ...scope, role: "sender" },
      }),
    ).toEqual([]);
  });

  it("encodes only known handles and canonical addresses as references", () => {
    const space = new SigningKey().did;
    const address = "cf://example.org/" + space + "/cfrow1:" + id;
    const table = new TurnHandleTable(space, "example.org");
    const handle = table.mint(id);
    const schema = buildToolsFromDescribed(described)[0];
    const encode = (to: unknown, body: string) =>
      encodeToolArguments(schema, { to, body }, table);
    for (const [to, body] of [[handle, address], [address, handle]]) {
      const r = new FrameReader(encode(to, body), "payload");
      expect([r.u32(), r.u32(), r.u8(), r.text()]).toEqual([2, 2, 4, body]);
      expect([r.u32(), r.u8(), r.bytes(32).toHex()]).toEqual([4, 22, id]);
      r.end();
    }
    const row = buildToolsFromDescribed(described)[5];
    const reader = new FrameReader(
      encodeToolArguments(row, { to: handle }, table),
      "payload",
    );
    expect([reader.u32(), reader.u8(), reader.blob().toHex()]).toEqual([
      1,
      5,
      id,
    ]);
    reader.end();
    for (
      const bad of [
        id,
        "h1",
        "free text",
        { kind: "ref", value: id },
        address + "/x",
        address.replace("example", "EXAMPLE"),
        address.replace("example", "other"),
        address.replace(space, new SigningKey().did),
        address.replace(id, "55".repeat(32)),
        new TurnHandleTable().mint(id),
      ]
    ) {
      expect(() => encode(bad, handle)).toThrow();
    }
    table.clear();
    expect(table.mint("23".repeat(32))).not.toBe(handle);
    expect(() => encode(handle, address)).toThrow();
    expect(() => encode(address, handle)).not.toThrow();
  });

  it("encodes typed instance bindings in input order", () => {
    const table = new TurnHandleTable();
    const input = {
      kind: "record",
      fields: [{
        ...text,
        name: "bindings",
        type: { kind: "scalar", name: "record" },
      }],
    } as const;
    const encode = (bindings: unknown) =>
      encodeToolArguments({ kind: "verb", input }, { bindings }, table);
    const r = new FrameReader(
      encode({
        9: { kind: "text", value: "test" },
        3: { kind: "bool", value: true },
      }),
      "payload",
    );
    expect([r.u32(), r.u32(), r.u8(), r.u32()]).toEqual([1, 2, 9, 2]);
    expect([r.u32(), r.u8(), r.bool()]).toEqual([3, 1, true]);
    expect([r.u32(), r.u8(), r.text()]).toEqual([9, 4, "test"]);
    r.end();
    expect(() => encode({ unknown: { kind: "unit" } })).toThrow(
      "Invalid binding",
    );
    expect(() => encode({ 1: { kind: "ref", value: id } })).toThrow(
      "Invalid binding type",
    );
  });

  it("checks nested references, missing fields and unexpected evidence", () => {
    const table = new TurnHandleTable();
    const to = table.mint(id);
    const input = {
      kind: "record",
      fields: [{ ...ref, type: { kind: "array", element: event } }],
    } as const;
    const encode = (data: unknown) =>
      encodeToolArguments({ kind: "verb", input }, data, table);
    expect(() => encode({ to: [{ to, body: "test" }] })).not.toThrow();
    for (
      const bad of [{ to: [{ to: id, body: "x" }] }, { to: [{ to }] }, {
        to: [{ to, body: 42 }],
      }, { to: [], evidence: "copied" }]
    ) {
      expect(() => encode(bad)).toThrow();
    }
  });

  it("separates model responses and ordinals without narrowing the ordinal", () => {
    const derive = deriveToolCallEventId;
    expect(derive("a1", 2)).toHaveLength(32);
    expect(derive("a1", 2)).toEqual(derive("a1", 2));
    expect(derive("a", 12)).not.toEqual(derive("a1", 2));
    expect(derive("a", 1)).not.toEqual(derive("a", 2 ** 32 + 1));
    for (const bad of [-1, 0.5, Number.MAX_SAFE_INTEGER + 1, NaN]) {
      expect(() => derive("response", bad)).toThrow();
    }
  });

  const meta = { generation: 1n, clientEventId: id };
  const committed = {
    ...meta,
    kind: "committed",
    positions: { space: 4n },
    minted: [],
  } as const;
  const format = formatToolOutcomeForModel;

  it("replaces nested and minted row references with unique reusable handles", () => {
    const table = new TurnHandleTable();
    const outcome: EventOutcome = {
      ...committed,
      minted: [{ id, site: id, ordinal: 0n }],
      result: {
        kind: "value",
        value: {
          kind: "array",
          items: [{ kind: "ref", value: id }, {
            kind: "ref",
            value: "88".repeat(32),
          }, { kind: "text", value: id }],
        },
      },
    };
    const result = format(outcome, table);
    if (result.status !== "committed") throw new Error("Missing commit");
    expect(result.handles.map((h) => table.resolve(h))).toEqual([
      id,
      "88".repeat(32),
    ]);
    expect(result.value).toEqual([...result.handles, id]);
  });

  it("distinguishes withheld from undisclosed without leaking receipt metadata", () => {
    expect(format({ ...committed, result: { kind: "withheld" } })).toEqual({
      status: "withheld",
      message:
        "The action was taken, and its result is not available to this session.",
      retryable: false,
    });
    expect(format({ ...meta, kind: "undisclosed" })).toEqual({
      status: "undisclosed",
      message:
        "The action was received, and its result is not available to this session.",
      retryable: false,
    });
    expect(format({ ...meta, kind: "undisclosed", generation: 42n })).toEqual(
      format({ ...meta, kind: "undisclosed" }),
    );
  });

  it("retains typed refusals and distinguishes faults, stale plans and admission responses", () => {
    for (const kind of ["refused", "rejected"] as const) {
      expect(
        format({
          ...meta,
          kind,
          reason: { class: "handler", detail: "missing" },
        }),
      ).toEqual({
        status: kind,
        reasonClass: "handler",
        detail: "missing",
        retryable: false,
      });
    }
    expect(format({ ...meta, kind: "fault" })).toEqual({
      status: "fault",
      retryable: false,
    });
    expect(format({ ...meta, kind: "plan-changed" })).toEqual({
      status: "plan-changed",
      retryable: false,
      requiresRedescribe: true,
    });
    expect(format({ ...meta, kind: "busy", retryAfterMs: 28 })).toEqual({
      status: "busy",
      retryAfterMs: 28,
      retryable: false,
    });
  });
});
