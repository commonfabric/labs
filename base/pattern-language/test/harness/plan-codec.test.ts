import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type Constant,
  createPlanLock,
  decodeDebugFrame,
  decodeExecutablePlan,
  decodePlan,
  deriveSiteId,
  encodeDebugFrame,
  encodeExecutablePlan,
  encodePlan,
  type ExecutablePlan,
  type Literal,
  type LockDeclarations,
  parsePlanLock,
  PlanCodecError,
  type PlanLock,
  PlanLockAmbiguityError,
  PlanLockChangeError,
  reconcilePlanLock,
  serializePlanLock,
  type TypeDef,
} from "../plan/mod.ts";
import { text as wireText, utf8, Writer } from "../plan/wire.ts";

// Seed 0 of ir::plan::tests::generated_plan. The Rust
// encode_executable, plan_hash, and encode_plan functions produced these bytes.
const RUST_EXECUTABLE = Uint8Array.fromHex(
  "4352504c0101010000000000000000000000000000000000000000000000000000000000" +
    "00000000000000000000000000000000000000000000000000000000000000000000000c" +
    "000102050e030d02000001040c0100050000100201060000020500001201070011020701" +
    "110600150303010700000201060000000001000000020500000101010000010001000100" +
    "000000000000000102000105050505050505050505050505050505050505050505050505" +
    "0505050505050501013ff000000000000000010206060606060606060606060606060606" +
    "060606060606060606060606060606060100000002070000020106000000000100000002" +
    "050000010101000001000100010000000000000000010200010505050505050505050505" +
    "05050505050505050505050505050505050505050501013ff00000000000000001020606" +
    "060606060606060606060606060606060606060606060606060606060606010000020101" +
    "000101000307000002010600000000010000000205000001010100000100010001000000" +
    "000000000001020001050505050505050505050505050505050505050505050505050505" +
    "050505050501013ff0000000000000000102060606060606060606060606060606060606" +
    "0606060606060606060606060606010000010001010201010a0101010000010001000202" +
    "020003030103070001070e00070000020001070701070201000200000000000202070102" +
    "000107010000010102010101010000070002000107010301000201010300060c01000d01" +
    "0e01050500eda080610002027ff80000000000000102612b000100000102080101020107" +
    "0006010200010046000101012f00004802000000000000000000000000004a0000000000" +
    "00004b010100030001010101010000000101010101010101010100010101000001000101" +
    "01010201010800000107000101062e000103000101010101000000000000000000000000" +
    "020101010000070001010101000101010101010000000101010101010101010100010101" +
    "00000100010101000000000101f403011e01000c72656769737472792d6b657901030000" +
    "0201010100000006627574746f6e000102000105636c69636b0000070101000100010101" +
    "010100010001030001000505050505050505050505050505050505050505050505050505" +
    "050505050505010001010401010001000102000103056669727374010006010100000103" +
    "067365636f6e640100060101000101010306736f75726365010006010100010001030661" +
    "7574686f7201000601010001000103077375626a65637401000601010000010100020201" +
    "01010005656e74727901046974656d07010005656e74727901046974656d010600000201" +
    "01010005656e74727901046974656d000102020007010100010001010005656e74727901" +
    "046974656d00070001010101010000000101010101010101010100010101000001000101" +
    "010001010001000100010000010005656e74727901046974656d0b00000000000000",
);
const RUST_PLAN_HASH = Uint8Array.fromHex(
  "bba6eeb4f90c2c599872303457b470fc6c2d15ebf6d121607c182e340e22e60f",
);
const RUST_DEBUG = Uint8Array.fromHex(
  "0103312e30010a736f757263652e7473780100070601010d506f737369626c6520736361" +
    "6e01000001030006726564756365010001010001000200cbb5a6c0cdfd9d7e7c0c4b3d8b" +
    "4d27150f546432e54fb68b737cede35758caa4",
);
const RUST_DEBUG_HASH = Uint8Array.fromHex(
  "cbb5a6c0cdfd9d7e7c0c4b3d8b4d27150f546432e54fb68b737cede35758caa4",
);

const TYPE_COUNT = 71;
const CONSTANT_COUNT = 76;
const LITERAL_TAG = 80;

function emptyPlan(): ExecutablePlan {
  return {
    header: {
      formatVersion: 1,
      languageVersion: 1,
      executionProfile: new Uint8Array(32),
      lineage: new Uint8Array(32),
    },
    types: [],
    relations: new Map(),
    inputs: new Map(),
    queries: new Map(),
    views: new Map(),
    constants: [],
    functions: [],
    handlers: new Map(),
    rules: new Map(),
    effects: new Map(),
    templates: new Map(),
    subPlans: new Map(),
    policies: new Map(),
    labels: new Map(),
    interface: {
      outputs: new Map(),
      queries: new Map(),
      verbs: new Map(),
      provides: new Map(),
      requires: new Map(),
      relationWork: new Map(),
      collectionReads: new Map(),
    },
  };
}

function literalPlan(type: TypeDef, value: Literal): ExecutablePlan {
  return {
    ...emptyPlan(),
    types: [type],
    constants: [{ variant: "Value", ty: 0, value }],
  };
}

function withLiteral(type: TypeDef, value: Literal): Uint8Array {
  return encodeExecutablePlan(literalPlan(type, value)).bytes;
}

function concat(...parts: Uint8Array[]): Uint8Array {
  const bytes = new Uint8Array(
    parts.reduce((size, part) => size + part.length, 0),
  );
  let offset = 0;
  for (const part of parts) {
    bytes.set(part, offset);
    offset += part.length;
  }
  return bytes;
}

function replace(
  bytes: Uint8Array,
  offset: number,
  count: number,
  replacement: readonly number[],
): Uint8Array {
  return concat(
    bytes.subarray(0, offset),
    Uint8Array.from(replacement),
    bytes.subarray(offset + count),
  );
}

describe("plan-codec", () => {
  describe("Rust wire parity", () => {
    it("round-trips presence fields, collaborative text and room reads", () => {
      const rust = decodeExecutablePlan(RUST_EXECUTABLE);
      const relation = rust.relations.get(1)!;
      const column = relation.fields.get(1)!;
      const query = rust.queries.get(0)!;
      const plan: ExecutablePlan = {
        ...rust,
        relations: new Map([[1, {
          ...relation,
          fields: new Map([
            [1, { ...column, storage: { variant: "Presence" } }],
            [2, { ...column, storage: { variant: "CollaborativeText" } }],
          ]),
        }]]),
        queries: new Map([[0, {
          ...query,
          nodes: [{
            rowType: query.nodes[0].rowType,
            operator: { variant: "Present", field: { relation: 1, field: 1 } },
          }, {
            rowType: query.nodes[0].rowType,
            operator: {
              variant: "FirstRows",
              from: { node: 0, rowType: query.nodes[0].rowType },
              key: 0,
              compare: 1,
              site: new Uint8Array(32),
            },
          }],
          output: { ...query.output, node: 0 },
        }]]),
      };
      expect(decodeExecutablePlan(encodeExecutablePlan(plan).bytes)).toEqual(
        plan,
      );
    });

    it("encodes only nonempty sender handler sets in canonical order", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const encode = (senderHandlers: Set<number>) =>
        encodeExecutablePlan({
          ...plan,
          interface: { ...plan.interface, senderHandlers },
        }).bytes;
      expect(encode(new Set())).toEqual(RUST_EXECUTABLE);
      const bytes = concat(RUST_EXECUTABLE, Uint8Array.of(0xfd, 2, 0, 1));
      expect(encode(new Set([1, 0]))).toEqual(bytes);
      expect(decodeExecutablePlan(bytes).interface.senderHandlers)
        .toEqual(new Set([0, 1]));
      expect(() =>
        decodeExecutablePlan(concat(RUST_EXECUTABLE, Uint8Array.of(0xfd, 0)))
      ).toThrow("InvalidInteger");
    });

    it("reads sender handlers after work sites and before the debug suffix", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const executable: ExecutablePlan = {
        ...plan,
        interface: {
          ...plan.interface,
          collectionReadSites: new Map([[new Uint8Array(32), {
            variant: "Point",
          }]]),
          relationWorkSites: new Map(),
          senderHandlers: new Set([0]),
        },
      };
      const debug = decodeDebugFrame(RUST_DEBUG, RUST_PLAN_HASH);
      const encoded = encodePlan({ executable, debug });
      expect(decodePlan(encoded.bytes)).toEqual({ executable, debug });
    });

    it("encodes only nonempty owner handler sets in canonical order after 0xf9", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const encode = (ownerHandlers: Set<number>) =>
        encodeExecutablePlan({
          ...plan,
          interface: { ...plan.interface, ownerHandlers },
        }).bytes;
      expect(encode(new Set())).toEqual(RUST_EXECUTABLE);
      const bytes = concat(RUST_EXECUTABLE, Uint8Array.of(0xf8, 2, 0, 1));
      expect(encode(new Set([1, 0]))).toEqual(bytes);
      expect(decodeExecutablePlan(bytes).interface.ownerHandlers)
        .toEqual(new Set([0, 1]));
      const ordered = encodeExecutablePlan({
        ...plan,
        interface: {
          ...plan.interface,
          reviewedWriters: new Set([0]),
          refSites: new Map(),
          refOutputs: new Map([[0, 7]]),
          refInputs: new Map(),
          ownerHandlers: new Set([1]),
        },
      }).bytes;
      const decoded = decodeExecutablePlan(ordered);
      expect(decoded.interface.reviewedWriters).toEqual(new Set([0]));
      expect(decoded.interface.refOutputs).toEqual(new Map([[0, 7]]));
      expect(decoded.interface.ownerHandlers).toEqual(new Set([1]));
      expect(() =>
        decodeExecutablePlan(concat(RUST_EXECUTABLE, Uint8Array.of(0xf8, 0)))
      ).toThrow("InvalidInteger");
    });

    it("round-trips the names that a component property carries", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const shape = {
        name: "",
        kind: "record",
        fields: [{ name: "size", kind: "number", fields: [] }],
      };
      const root = {
        variant: "Component",
        component: "cf-card",
        properties: new Map([
          ["font", { variant: "Named" as const, hole: 0, shape }],
        ]),
        events: new Map(),
        children: [],
      } as const;
      const template = plan.templates.get(0)!;
      const executable = {
        ...plan,
        templates: new Map([...plan.templates, [0, { ...template, root }]]),
      };
      const { bytes } = encodeExecutablePlan(executable);
      expect(decodeExecutablePlan(bytes)).toEqual(executable);
      // The Rust definition of `Attribute` assigns tag 2 to a named hole.
      const ascii = (value: string) => new TextEncoder().encode(value);
      const encoded = concat(
        Uint8Array.of(4),
        ascii("font"),
        Uint8Array.of(2, 0, 0, 6),
        ascii("record"),
        Uint8Array.of(1, 4),
        ascii("size"),
        Uint8Array.of(6),
        ascii("number"),
        Uint8Array.of(0),
      );
      expect(bytes.toHex()).toContain(encoded.toHex());
    });

    it("encodes ordered collection defaults only when present", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const row = {
        variant: "Record",
        fields: [{ field: 5, value: { variant: "Bool", value: true } }],
      } as const;
      const executable = {
        ...plan,
        interface: {
          ...plan.interface,
          collectionDefaults: new Map([[3, { input: 4, rows: [row] }]]),
        },
      };
      const bytes = concat(
        RUST_EXECUTABLE,
        Uint8Array.of(0xf5, 1, 3, 4, 1, 12, 1, 5, 1, 1),
      );
      expect(encodeExecutablePlan(executable).bytes).toEqual(bytes);
      expect(decodeExecutablePlan(bytes)).toEqual(executable);
      expect(() =>
        decodeExecutablePlan(concat(RUST_EXECUTABLE, Uint8Array.of(0xf5, 0)))
      ).toThrow("InvalidInteger");
    });

    it("keeps opened handlers separate from owner authority", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      for (const owner of [false, true]) {
        const executable = {
          ...plan,
          interface: {
            ...plan.interface,
            ...(owner && { ownerHandlers: new Set([1]) }),
            openedHandlers: new Set([0]),
          },
        };
        const bytes = concat(
          RUST_EXECUTABLE,
          owner
            ? Uint8Array.of(0xf8, 1, 1, 0xf6, 1, 0)
            : Uint8Array.of(0xf6, 1, 0),
        );
        expect(encodeExecutablePlan(executable).bytes).toEqual(bytes);
        expect(decodeExecutablePlan(bytes)).toEqual(executable);
      }
      expect(() =>
        decodeExecutablePlan(concat(RUST_EXECUTABLE, Uint8Array.of(0xf6, 0)))
      ).toThrow("InvalidInteger");
    });

    it("round-trips BlobSource, Blob, and operations 102 through 108", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const firstFn = plan.functions[0]!;
      const blobTypeId = plan.types.length;
      const addedInstructions = [
        {
          result: 0,
          operation: { variant: "BlobType" as const, value: 0 },
        },
        {
          result: 1,
          operation: { variant: "BlobSize" as const, value: 0 },
        },
        {
          result: 2,
          operation: { variant: "BlobEq" as const, left: 0, right: 0 },
        },
        {
          result: 3,
          operation: {
            variant: "PrincipalOf" as const,
            kind: 0,
            values: [0],
          },
        },
        {
          result: 4,
          operation: {
            variant: "RowProbe" as const,
            relation: 0,
            row: 0,
            field: 0,
            reason: { variant: "Pending" as const },
          },
        },
        {
          result: 5,
          operation: {
            variant: "MyRole" as const,
            viewer: 0,
            reference: 0,
          },
        },
        {
          result: 6,
          operation: {
            variant: "RowSeek" as const,
            relation: 0,
            index: 1,
            values: [0, 1],
            first: true,
          },
        },
      ];
      const nextTemplateId = plan.templates.size;
      const modified: ExecutablePlan = {
        ...plan,
        types: [...plan.types, { variant: "Blob" }],
        functions: [
          {
            ...firstFn,
            body: {
              ...firstFn.body,
              instructions: [
                ...firstFn.body.instructions,
                ...addedInstructions,
              ],
            },
          },
          ...plan.functions.slice(1),
        ],
        templates: new Map([
          ...plan.templates,
          [
            nextTemplateId,
            {
              view: 0,
              root: { variant: "Text" as const, value: "" },
              holes: new Map([
                [
                  0,
                  {
                    field: 0,
                    ty: blobTypeId,
                    sink: { variant: "BlobSource" as const },
                  },
                ],
              ]),
            },
          ],
        ]),
      };
      const encoded = encodeExecutablePlan(modified);
      const decoded = decodeExecutablePlan(encoded.bytes);
      expect(decoded.types[blobTypeId]).toEqual({ variant: "Blob" });
      expect(
        decoded.functions[0]!.body.instructions.slice(
          -addedInstructions.length,
        ),
      ).toEqual(addedInstructions);
      expect(decoded.templates.get(nextTemplateId)!.holes.get(0)!.sink)
        .toEqual({ variant: "BlobSource" });
    });

    it("decodes all sixteen executable sections of the Rust vector", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      expect(plan.header).toMatchObject({
        formatVersion: 1,
        languageVersion: 1,
      });
      expect(plan.types[7]).toMatchObject({ variant: "Row" });
      expect(plan.relations.get(1)?.indexes.get(1)).toMatchObject({
        variant: "Vector",
        key: 1,
        site: new Uint8Array(32).fill(6),
      });
      expect(plan.inputs.get(1)?.kind).toEqual({
        variant: "Reference",
        reads: new Set([1]),
        writes: new Set(),
      });
      expect(plan.queries.get(0)?.nodes[1].operator).toMatchObject({
        variant: "TextSearch",
        from: { node: 0, rowType: 7 },
        text: { variant: "Parameter", id: 2 },
        prefix: true,
      });
      expect(plan.views.get(0)).toMatchObject({ kept: 3, template: 0 });
      expect(plan.constants[0]).toEqual({
        variant: "Value",
        ty: 6,
        value: {
          variant: "Record",
          fields: [{
            field: 0,
            value: {
              variant: "Union",
              tag: 1,
              payload: {
                variant: "Array",
                elements: [{ variant: "String", value: "\x00\ud800a" }],
              },
            },
          }],
        },
      });
      expect(plan.constants[1]).toEqual({
        variant: "Value",
        ty: 2,
        value: { variant: "Number", value: NaN },
      });
      expect(plan.functions[0].body.instructions[5].operation).toEqual({
        variant: "Call",
        function: 1,
        arguments: [0],
      });
      expect(plan.handlers.get(0)).toMatchObject({
        argumentRowType: 7,
        exportedVerb: 0,
        bound: true,
      });
      expect(plan.rules.get(0)?.budget).toEqual({
        fuel: 500n,
        effects: 1,
        intervalSeconds: 30n,
      });
      expect(plan.effects.get(0)).toMatchObject({
        sink: "registry-key",
        request: 1,
      });
      expect(plan.templates.get(0)?.root).toMatchObject({
        variant: "Element",
        tag: "button",
        children: [{ variant: "Hole", hole: 0 }],
      });
      expect(plan.subPlans.get(0)).toMatchObject({
        site: new Uint8Array(32).fill(5),
        mode: { variant: "PerRow", query: 0 },
      });
      expect(plan.policies.get(0)?.integrity).toMatchObject({
        variant: "Atom",
        atom: {
          kind: 1,
          parameters: [{ variant: "Principal", value: "source" }],
        },
      });
      expect([...plan.labels]).toEqual([[
        { variant: "ElementExistence", query: 0, node: 2 },
        { variant: "Field", field: { relation: 1, field: 1 } },
      ]]);
      expect(plan.interface.verbs.get(0)).toMatchObject({
        name: { current: "entry", former: new Set(["item"]) },
        callerRequirements: 0,
        work: { referenceHops: 1, otherSpaces: 0, firstResultRoundTrips: 1 },
      });
      expect(encodeExecutablePlan(plan)).toEqual({
        bytes: RUST_EXECUTABLE,
        planHash: RUST_PLAN_HASH,
      });
    });

    it("matches the Rust debug suffix and binds it to the executable alone", () => {
      const debug = decodeDebugFrame(RUST_DEBUG, RUST_PLAN_HASH);
      expect(debug).toMatchObject({
        compilerVersion: "1.0",
        files: ["source.tsx"],
        spans: [{ file: 0, start: 7, length: 6 }],
        diagnostics: [{
          severity: { variant: "Notice" },
          message: "Possible scan",
          span: 0,
        }],
      });
      expect([...debug.influences]).toEqual([[
        { function: 0, blockPath: [1], instruction: 0 },
        [{ span: 0, kind: { variant: "Branch" }, callChain: [] }],
      ]]);
      expect(encodeDebugFrame(debug, RUST_PLAN_HASH)).toEqual({
        bytes: RUST_DEBUG,
        debugHash: RUST_DEBUG_HASH,
      });
      const full = concat(RUST_EXECUTABLE, RUST_DEBUG);
      const plan = decodePlan(full);
      expect(plan.debug).toEqual(debug);
      expect(encodePlan(plan)).toEqual({
        bytes: full,
        planHash: RUST_PLAN_HASH,
        debugHash: RUST_DEBUG_HASH,
      });
      const renamed = encodePlan({
        ...plan,
        debug: { ...debug, files: ["renamed.tsx"] },
      });
      expect(renamed.planHash).toEqual(RUST_PLAN_HASH);
      expect(renamed.debugHash).not.toEqual(RUST_DEBUG_HASH);
      const bare = encodePlan({ executable: plan.executable });
      expect(bare.bytes).toEqual(concat(RUST_EXECUTABLE, Uint8Array.of(0)));
      expect(decodePlan(bare.bytes).debug).toBeUndefined();
    });

    it("round-trips a GuestRow event argument", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const template = plan.templates.get(0);
      if (!template || template.root.variant !== "Element") {
        throw new Error("Expected template 0 root element");
      }
      const argument = {
        variant: "GuestRow" as const,
        name: "item",
        collection: 1,
      };
      const events = new Map(template.root.events);
      events.set("select", {
        target: { variant: "Handler", handler: 0 },
        argumentRowType: 7,
        arguments: new Map([[0, argument]]),
        lookups: [],
        sessionReads: new Set(),
        prediction: { variant: "ConfirmedOnly" },
      });
      const templates = new Map(plan.templates);
      templates.set(0, {
        ...template,
        root: { ...template.root, events },
      });
      const encoded = encodeExecutablePlan({ ...plan, templates });
      const decoded = decodeExecutablePlan(encoded.bytes);
      const decodedRoot = decoded.templates.get(0)?.root;
      if (!decodedRoot || decodedRoot.variant !== "Element") {
        throw new Error("Expected decoded template 0 root element");
      }
      expect(decodedRoot.events.get("select")?.arguments.get(0)).toEqual(
        argument,
      );
      expect(encodeExecutablePlan(decoded)).toEqual(encoded);
    });
  });

  describe("canonical values and rejection", () => {
    it("requires one supported version and consumes exactly one complete frame", () => {
      const plan = encodePlan({
        executable: decodeExecutablePlan(RUST_EXECUTABLE),
      });
      expect(() => decodeExecutablePlan(replace(RUST_EXECUTABLE, 0, 1, [0])))
        .toThrow("InvalidMagic");
      expect(() => decodeExecutablePlan(replace(RUST_EXECUTABLE, 5, 1, [2])))
        .toThrow("UnsupportedFormat");
      expect(() =>
        decodeExecutablePlan(concat(RUST_EXECUTABLE, Uint8Array.of(0)))
      )
        .toThrow("TrailingBytes");
      expect(() =>
        decodePlan(replace(plan.bytes, plan.bytes.length - 1, 1, [2]))
      )
        .toThrow("UnknownTag");
      expect(() => decodePlan(concat(plan.bytes, Uint8Array.of(0))))
        .toThrow("TrailingBytes");
      for (let end = 0; end < plan.bytes.length; end++) {
        expect(() => decodePlan(plan.bytes.subarray(0, end))).toThrow();
      }
    });

    it("rejects padded and overflowing integers and unassigned tags", () => {
      const bytes = encodeExecutablePlan(emptyPlan()).bytes;
      expect(() => decodeExecutablePlan(replace(bytes, 5, 1, [0x81, 0])))
        .toThrow("InvalidInteger");
      expect(() =>
        decodeExecutablePlan(replace(bytes, 6, 1, [128, 128, 128, 128, 16]))
      )
        .toThrow("InvalidInteger");
      expect(() => decodeExecutablePlan(replace(bytes, TYPE_COUNT, 1, [1, 24])))
        .toThrow("UnknownTag");
      expect(() =>
        decodeExecutablePlan(replace(bytes, TYPE_COUNT, 1, [1, 255]))
      )
        .toThrow("UnknownTag");
      const minimum = withLiteral({ variant: "Int" }, {
        variant: "Int",
        value: -(1n << 63n),
      });
      expect([...minimum.subarray(LITERAL_TAG, LITERAL_TAG + 11)])
        .toEqual([3, ...Array(9).fill(255), 1]);
      expect(decodeExecutablePlan(minimum).constants[0]).toEqual({
        variant: "Value",
        ty: 0,
        value: { variant: "Int", value: -(1n << 63n) },
      });
      expect(() =>
        decodeExecutablePlan(replace(minimum, LITERAL_TAG + 10, 1, [2]))
      )
        .toThrow("InvalidInteger");
      expect(() =>
        decodeExecutablePlan(replace(minimum, LITERAL_TAG + 10, 1, [0]))
      )
        .toThrow("InvalidInteger");
    });

    it("reports `InvalidInteger` when the fifth byte overflows `u32` at EOF", () => {
      const header = RUST_EXECUTABLE.subarray(0, 5);
      const bytes = concat(header, Uint8Array.of(0x80, 0x80, 0x80, 0x80, 0x90));
      expect(() => decodeExecutablePlan(bytes)).toThrow("InvalidInteger");
    });

    it("reports a truncated `u32` at the first missing byte", () => {
      const header = RUST_EXECUTABLE.subarray(0, 5);
      for (const length of [1, 2, 4, 5]) {
        const bytes = concat(header, new Uint8Array(length).fill(0x80));
        expect(() => decodeExecutablePlan(bytes)).toThrow(
          new PlanCodecError("UnexpectedEnd", bytes.length),
        );
      }
    });

    it("orders maps and sets by the complete encoded key", () => {
      const base = emptyPlan();
      const bytes = encodeExecutablePlan({
        ...base,
        inputs: new Map([[0, {
          ty: 0,
          kind: {
            variant: "Reference",
            reads: new Set([255, 256]),
            writes: new Set(),
          },
          default: undefined,
          requiresIntegrity: undefined,
        }]]),
        interface: {
          ...base.interface,
          collectionReads: new Map([[
            0,
            new Map([
              [255, { variant: "Point" }],
              [256, { variant: "Set" }],
            ]),
          ]]),
        },
      }).bytes;
      expect([
        ...decodeExecutablePlan(bytes).interface.collectionReads.get(0)!.keys(),
      ])
        .toEqual([256, 255]);
      const input = decodeExecutablePlan(bytes).inputs.get(0)?.kind;
      expect(input?.variant === "Reference" && [...input.reads]).toEqual([
        256,
        255,
      ]);
      expect([...bytes.subarray(-6)]).toEqual([128, 2, 2, 255, 1, 1]);
      expect(() =>
        decodeExecutablePlan(
          replace(bytes, bytes.length - 6, 6, [255, 1, 1, 128, 2, 2]),
        )
      )
        .toThrow("UnorderedKey");
      expect(() =>
        decodeExecutablePlan(replace(bytes, bytes.length - 3, 2, [128, 2]))
      )
        .toThrow("UnorderedKey");
      const reads = 78;
      expect([...bytes.subarray(reads, reads + 4)]).toEqual([128, 2, 255, 1]);
      expect(() =>
        decodeExecutablePlan(replace(bytes, reads, 4, [255, 1, 128, 2]))
      )
        .toThrow("UnorderedKey");

      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const output = plan.interface.outputs.get(0)!;
      const former = new Set(["aa", "z", "\ufffd", "\ud800"]);
      const reordered = encodeExecutablePlan({
        ...plan,
        interface: {
          ...plan.interface,
          outputs: new Map([[0, {
            ...output,
            name: { current: "entry", former },
          }]]),
        },
      }).bytes;
      expect([
        ...decodeExecutablePlan(reordered).interface.outputs.get(0)!.name
          .former,
      ])
        .toEqual(["z", "aa", "\ud800", "\ufffd"]);
    });

    it("rejects two object keys with the same encoded identity", () => {
      const plan = decodeExecutablePlan(RUST_EXECUTABLE);
      const [target, label] = [...plan.labels][0];
      expect(() =>
        encodeExecutablePlan({
          ...plan,
          labels: new Map([[target, label], [{ ...target }, label]]),
        })
      ).toThrow("UnorderedKey");
    });

    it("round-trips lone surrogates and rejects noncanonical extended UTF-8", () => {
      const make = (value: string) =>
        encodeExecutablePlan(
          literalPlan({ variant: "String" }, { variant: "String", value }),
        );
      const surrogate = make("\ud800");
      const replacement = make("\ufffd");
      expect([...surrogate.bytes.subarray(LITERAL_TAG, LITERAL_TAG + 5)])
        .toEqual([5, 3, 0xed, 0xa0, 0x80]);
      expect([...replacement.bytes.subarray(LITERAL_TAG, LITERAL_TAG + 5)])
        .toEqual([5, 3, 0xef, 0xbf, 0xbd]);
      expect(surrogate.planHash).not.toEqual(replacement.planHash);
      const text = "\ufeff\ud800a\udc00\u{10000}\u0000e\u0301";
      expect(decodeExecutablePlan(make(text).bytes).constants[0]).toEqual({
        variant: "Value",
        ty: 0,
        value: { variant: "String", value: text },
      });

      for (
        const invalid of [
          [0xed, 0xa0, 0x80, 0xed, 0xb0, 0x80],
          [0xc0, 0x80],
          [0xe2, 0x82],
          [0x80],
          [0xf4, 0x90, 0x80, 0x80],
        ]
      ) {
        const malformed = replace(surrogate.bytes, LITERAL_TAG + 1, 4, [
          invalid.length,
          ...invalid,
        ]);
        expect(() => decodeExecutablePlan(malformed)).toThrow("InvalidText");
      }
    });

    it("decodes surrogate-heavy text and validates code points across chunk boundaries", () => {
      const value = "\ud800".repeat(2 ** 19) +
        "\u{10000}a\udc00\ufeff\ud800\ud800".repeat(2 ** 10);
      const bytes = withLiteral({ variant: "String" }, {
        variant: "String",
        value,
      });
      expect(decodeExecutablePlan(bytes).constants[0]).toMatchObject({
        value: { variant: "String", value },
      });

      const boundary = "a".repeat(4093);
      const valid = withLiteral({ variant: "String" }, {
        variant: "String",
        value: boundary + "\ud800xyz",
      });
      const payloadStart = LITERAL_TAG + 3;
      const invalid = replace(valid, payloadStart + 4096, 3, [
        0xed,
        0xb0,
        0x80,
      ]);
      expect(() => decodeExecutablePlan(invalid)).toThrow("InvalidText");
    });

    it("requires strict UTF-8 and the correct debug hash", () => {
      const debug = decodeDebugFrame(RUST_DEBUG, RUST_PLAN_HASH);
      expect(() =>
        encodeDebugFrame({ ...debug, files: ["\udc00"] }, RUST_PLAN_HASH)
      )
        .toThrow("InvalidText");
      expect(() =>
        decodeDebugFrame(
          replace(RUST_DEBUG, 2, 3, [0xed, 0xa0, 0x80]),
          RUST_PLAN_HASH,
        )
      )
        .toThrow("InvalidText");
      expect(() => decodeDebugFrame(RUST_DEBUG, new Uint8Array(32)))
        .toThrow("InvalidDebugHash");
      expect(() =>
        decodeDebugFrame(
          replace(RUST_DEBUG, RUST_DEBUG.length - 1, 1, [0]),
          RUST_PLAN_HASH,
        )
      )
        .toThrow("InvalidDebugHash");
      expect(() =>
        decodeDebugFrame(concat(RUST_DEBUG, Uint8Array.of(0)), RUST_PLAN_HASH)
      )
        .toThrow("TrailingBytes");
      expect(() => decodeDebugFrame(RUST_DEBUG.subarray(0, -1), RUST_PLAN_HASH))
        .toThrow("UnexpectedEnd");

      const bom = { ...debug, compilerVersion: "\ufeff1.0" };
      const encoded = encodeDebugFrame(bom, RUST_PLAN_HASH);
      expect(decodeDebugFrame(encoded.bytes, RUST_PLAN_HASH)).toEqual(bom);
    });

    it("parses and verifies shared frames from the same byte snapshot", () => {
      const full = concat(RUST_EXECUTABLE, RUST_DEBUG);
      const shared = new Uint8Array(
        new SharedArrayBuffer(full.length + 2),
        1,
        full.length,
      );
      shared.set(full);
      const decodeText = TextDecoder.prototype.decode;
      const plan = (() => {
        using _decode = stub(TextDecoder.prototype, "decode", function (
          this: TextDecoder,
          ...args: Parameters<TextDecoder["decode"]>
        ) {
          const decoded = decodeText.apply(this, args);
          shared[0] = 0;
          shared[RUST_EXECUTABLE.length + 2] = 0;
          return decoded;
        });
        return decodePlan(shared);
      })();
      expect(shared[0]).toBe(0);
      expect(encodePlan(plan).bytes).toEqual(full);
    });

    it("verifies a standalone shared debug frame against its parsed bytes", () => {
      const shared = new Uint8Array(new SharedArrayBuffer(RUST_DEBUG.length));
      shared.set(RUST_DEBUG);
      const decodeText = TextDecoder.prototype.decode;
      const debug = (() => {
        using _decode = stub(TextDecoder.prototype, "decode", function (
          this: TextDecoder,
          ...args: Parameters<TextDecoder["decode"]>
        ) {
          const decoded = decodeText.apply(this, args);
          shared[2] = 0;
          return decoded;
        });
        return decodeDebugFrame(shared, RUST_PLAN_HASH);
      })();
      expect(shared[2]).toBe(0);
      expect(debug.compilerVersion).toBe("1.0");
    });

    it("preserves signed zeros and canonicalizes only binary64 NaN", () => {
      const make = (value: number) =>
        encodeExecutablePlan(
          literalPlan({ variant: "Number" }, { variant: "Number", value }),
        );
      const negative = make(-0);
      expect(negative.planHash).not.toEqual(make(0).planHash);
      const literal = decodeExecutablePlan(negative.bytes).constants[0];
      expect(
        literal.variant === "Value" && literal.value.variant === "Number" &&
          Object.is(literal.value.value, -0),
      ).toBe(true);
      expect(decodeExecutablePlan(make(Infinity).bytes).constants[0])
        .toMatchObject({
          value: { variant: "Number", value: Infinity },
        });
      const nan = make(NaN).bytes;
      expect([...nan.subarray(LITERAL_TAG + 1, LITERAL_TAG + 9)])
        .toEqual([0x7f, 0xf8, 0, 0, 0, 0, 0, 0]);
      expect(() => decodeExecutablePlan(replace(nan, LITERAL_TAG + 8, 1, [1])))
        .toThrow("InvalidFloat");

      const type: TypeDef = {
        variant: "Vector",
        source: { variant: "Numbers" },
      };
      const origin = { variant: "Numbers" } as const;
      const vector = withLiteral(type, {
        variant: "Vector",
        origin,
        components: [-0, 1.25],
      });
      expect(decodeExecutablePlan(vector).constants[0]).toMatchObject({
        value: { variant: "Vector", components: [-0, 1.25] },
      });
      const component = LITERAL_TAG + 4;
      expect(() =>
        decodeExecutablePlan(replace(vector, component, 4, [0x7f, 0x80, 0, 0]))
      )
        .toThrow("InvalidFloat");
      expect(() =>
        withLiteral(type, { variant: "Vector", origin, components: [3.5e38] })
      )
        .toThrow("InvalidFloat");
    });

    it("retains literal field enumeration order and rejects a repeated field", () => {
      const fields = [
        { field: 2, value: { variant: "Unit" } },
        { field: 1, value: { variant: "Unit" } },
      ] as const;
      const type: TypeDef = { variant: "Record", fields: new Map() };
      const make = (
        fields: Extract<Literal, { variant: "Record" }>["fields"],
      ) => withLiteral(type, { variant: "Record", fields });
      const bytes = make(fields);
      const tag = LITERAL_TAG + 1;
      expect([...bytes.subarray(tag, tag + 6)]).toEqual([12, 2, 2, 0, 1, 0]);
      expect(decodeExecutablePlan(bytes).constants[0]).toMatchObject({
        value: { fields },
      });
      expect(() => make([fields[0], fields[0]])).toThrow("DuplicateField");
      expect(() => decodeExecutablePlan(replace(bytes, tag + 4, 1, [2])))
        .toThrow("DuplicateField");
    });
  });

  describe("stored types", () => {
    const localNull = {
      variant: "FunctionLocal",
      ty: { variant: "Null" },
    } as const;

    it("allows undefined in an optional stored type and rejects reserved null tags", () => {
      const bytes = withLiteral({ variant: "Optional", value: 0 }, {
        variant: "None",
      });
      expect(bytes[LITERAL_TAG + 1]).toBe(15);
      expect(decodeExecutablePlan(bytes).constants[0]).toMatchObject({
        value: { variant: "None" },
      });
      expect(() =>
        decodeExecutablePlan(replace(bytes, LITERAL_TAG + 1, 1, [18]))
      )
        .toThrow("UnknownTag");
    });

    it("rejects transitive function-local null on stored schemas and internal query edges", () => {
      const rust = decodeExecutablePlan(RUST_EXECUTABLE);
      const leaf = rust.types.length;
      const types: readonly TypeDef[] = [
        ...rust.types,
        { variant: "Bool" },
        { variant: "Optional", value: leaf + 2 },
        { variant: "Union", cases: new Map([[0, leaf], [1, leaf + 1]]) },
      ];
      const relation = rust.relations.get(1)!;
      const field = relation.fields.get(1)!;
      const query = rust.queries.get(0)!;
      const nested = { node: 0, rowType: leaf + 1 };
      const cases: ExecutablePlan[] = [
        {
          ...rust,
          types,
          relations: new Map([[1, {
            ...relation,
            fields: new Map([[1, {
              ...field,
              ty: { ...field.ty, ty: leaf + 1 },
            }]]),
          }]]),
        },
      ];
      const edges = [
        { variant: "Union", sources: [query.output, nested] },
        { variant: "Apply", sources: [nested], function: 0 },
        {
          variant: "Join",
          left: query.output,
          right: nested,
          on: [],
          kind: { variant: "Inner" },
          site: new Uint8Array(32),
        },
        { variant: "Map", from: nested, function: 0, subKey: undefined },
      ] as const;
      for (const operator of edges) {
        cases.push({
          ...rust,
          types,
          queries: new Map([[0, {
            ...query,
            nodes: [...query.nodes, {
              rowType: query.output.rowType,
              operator,
            }],
          }]]),
        });
      }
      // The first 12 types are the fixed Rust fixture. The new Bool leaf
      // follows them at byte 113, before the optional and union entries.
      const leafOffset = 113;
      for (const valid of cases) {
        const bytes = encodeExecutablePlan(valid).bytes;
        expect(bytes[leafOffset]).toBe(1);
        expect(() =>
          decodeExecutablePlan(replace(bytes, leafOffset, 1, [25, 0]))
        )
          .toThrow("FunctionLocalType");
        const invalid = { ...valid, types: types.with(leaf, localNull) };
        expect(() => encodeExecutablePlan(invalid)).toThrow(
          "FunctionLocalType",
        );
      }
    });

    it("keeps function-local null distinct from the instruction for undefined", () => {
      const template = decodeExecutablePlan(RUST_EXECUTABLE);
      const initial = emptyPlan();
      const plan: ExecutablePlan = {
        ...initial,
        types: [
          localNull,
          { variant: "Optional", value: 2 },
          { variant: "Bool" },
          { variant: "Signature", parameters: [0], result: 1 },
        ],
        functions: [{
          ...template.functions[0],
          signature: 3,
          locals: [0],
          body: {
            parameters: [0],
            result: 1,
            instructions: [
              { result: 0, operation: { variant: "Null" } },
              { result: 1, operation: { variant: "OptionalNone" } },
            ],
            exit: { variant: "Return", value: 2 },
          },
        }],
      };
      const { bytes } = encodeExecutablePlan(plan);
      expect(decodeExecutablePlan(bytes)).toEqual(plan);
    });
  });

  describe("frame limits", () => {
    it("rejects over-limit byte and container lengths on either path", () => {
      const maxBytes = 16 * 1024 * 1024;
      expect(() => decodeExecutablePlan(new Uint8Array(maxBytes + 1)))
        .toThrow("LimitExceeded");
      expect(() =>
        decodePlan(new Uint8Array(new SharedArrayBuffer(maxBytes + 1)))
      )
        .toThrow("LimitExceeded");
      expect(() =>
        withLiteral({ variant: "Bytes" }, {
          variant: "Bytes",
          value: new Uint8Array(maxBytes),
        })
      ).toThrow("LimitExceeded");
      const base = emptyPlan();
      const bytes = encodeExecutablePlan(base).bytes;
      expect(() =>
        decodeExecutablePlan(replace(bytes, TYPE_COUNT, 1, [129, 128, 4]))
      )
        .toThrow("LimitExceeded");
      expect(() =>
        encodeExecutablePlan({
          ...base,
          types: Array.from({ length: 65_537 }, () => ({ variant: "Unit" })),
        })
      ).toThrow("LimitExceeded");
    });

    it("checks text bytes and their length prefix before encoding", () => {
      const maxBytes = 16 * 1024 * 1024;
      const writer = new Writer();
      const almostFull = new Writer();
      almostFull.bytes(new Uint8Array(maxBytes - 3));
      const unexpectedEncoding = () => {
        throw new Error("Text encoder reached for over-limit input");
      };
      using _encode = stub(TextEncoder.prototype, "encode", unexpectedEncoding);
      using _encodeInto = stub(
        TextEncoder.prototype,
        "encodeInto",
        unexpectedEncoding,
      );
      expect(() =>
        wireText.write(writer, "\ud800".repeat(Math.ceil(maxBytes / 3)))
      )
        .toThrow("LimitExceeded at byte 0");
      expect(() => utf8.write(almostFull, "éa"))
        .toThrow(`LimitExceeded at byte ${maxBytes - 3}`);
      expect(writer.position).toBe(0);
      expect(almostFull.position).toBe(maxBytes - 3);
    });

    it("counts active records and variants toward the same nesting limit", () => {
      let value: Literal = { variant: "Unit" };
      for (let i = 0; i < 61; i++) value = { variant: "Some", value };
      const bytes = withLiteral({ variant: "Unit" }, value);
      expect(decodeExecutablePlan(bytes).constants[0]).toMatchObject({
        value: { variant: "Some" },
      });
      expect(() => withLiteral({ variant: "Unit" }, { variant: "Some", value }))
        .toThrow("LimitExceeded");
      expect(() => decodeExecutablePlan(replace(bytes, LITERAL_TAG, 0, [16])))
        .toThrow("LimitExceeded");
    });

    it("shares the total entry budget across the executable and its debug suffix", () => {
      const array = (length: number): Constant => ({
        variant: "Value",
        ty: 0,
        value: {
          variant: "Array",
          elements: Array<Literal>(length).fill({ variant: "Unit" }),
        },
      });
      const full = array(65_536);
      const executable = {
        ...emptyPlan(),
        constants: [full, full, full, array(65_532)],
      };
      const encoded = encodeExecutablePlan(executable);
      expect(decodeExecutablePlan(encoded.bytes).constants).toHaveLength(4);
      const debug = decodeDebugFrame(RUST_DEBUG, RUST_PLAN_HASH);
      const suffix = encodeDebugFrame(debug, encoded.planHash);
      expect(() => encodePlan({ executable, debug })).toThrow("LimitExceeded");
      expect(() => decodePlan(concat(encoded.bytes, suffix.bytes))).toThrow(
        "LimitExceeded",
      );
      expect(() =>
        encodeExecutablePlan({
          ...executable,
          constants: [full, full, full, full],
        })
      )
        .toThrow("LimitExceeded");

      const single = concat(
        Uint8Array.of(0, 0, 14, 128, 128, 4),
        new Uint8Array(65_536),
      );
      const empty = encodeExecutablePlan(emptyPlan()).bytes;
      const oversized = concat(
        empty.subarray(0, CONSTANT_COUNT),
        Uint8Array.of(4),
        single,
        single,
        single,
        single,
        empty.subarray(CONSTANT_COUNT + 1),
      );
      expect(() => decodeExecutablePlan(oversized)).toThrow("LimitExceeded");
    });
  });

  describe("permanent ID lock", () => {
    const lineage = "21".repeat(32);
    const declarations: LockDeclarations = {
      relations: [
        { name: "orders", fields: ["quantity", "amount"] },
        { name: "customers", fields: ["amount"] },
      ],
      derivedSites: ["orders/summaries/group", "orders/row/create"],
      handlers: ["save"],
      views: ["visible"],
      templates: ["list"],
      exports: ["show"],
      policies: ["private"],
    };
    const initialLock = () =>
      reconcilePlanLock(createPlanLock(lineage), declarations, {
        updateLock: true,
      }).lock;

    it("keeps IDs and canonical plan bytes stable across declaration reordering", () => {
      const original = initialLock();
      const reordered = {
        ...declarations,
        derivedSites: declarations.derivedSites!.toReversed(),
        relations: declarations.relations.toReversed().map((
          { name, fields },
        ) => ({
          name,
          fields: fields.toReversed(),
        })),
      };
      const checked = reconcilePlanLock(original, reordered, {
        updateLock: false,
      });
      const fresh = reconcilePlanLock(createPlanLock(lineage), reordered, {
        updateLock: true,
      });
      expect(checked.diff).toEqual({ added: [], retired: [], renamed: [] });
      const json = serializePlanLock(original);
      expect(serializePlanLock(checked.lock)).toBe(json);
      expect(serializePlanLock(fresh.lock)).toBe(json);
      expect(serializePlanLock(parsePlanLock(json))).toBe(json);

      const source = decodeExecutablePlan(RUST_EXECUTABLE);
      const relation = source.relations.get(1)!;
      const templateField = relation.fields.get(1)!;
      const emit = (lock: PlanLock, input: LockDeclarations) =>
        encodeExecutablePlan({
          ...emptyPlan(),
          header: {
            ...source.header,
            lineage: Uint8Array.fromHex(lock.lineage),
          },
          relations: new Map(input.relations.map(({ name, fields }) => {
            const id = lock.relations.active[name];
            return [id, {
              ...relation,
              fields: new Map(
                fields.map((
                  field,
                ) => [lock.fields[id].active[field], templateField]),
              ),
            }];
          })),
        });
      expect(emit(checked.lock, reordered)).toEqual(
        emit(original, declarations),
      );
      expect(original.fields[original.relations.active.orders].active.amount)
        .not.toBe(
          original.fields[original.relations.active.customers].active.amount,
        );
    });

    it("derives fresh IDs from the lineage, namespace, and path", () => {
      const fresh = (lineage: string, paths: readonly string[]) =>
        reconcilePlanLock(createPlanLock(lineage), {
          relations: [],
          handlers: paths,
          views: ["orders/save"],
        }, { updateLock: true }).lock;
      const first = fresh(lineage, ["orders/save"]);
      const id = first.handlers.active["orders/save"];
      expect(id).toBeGreaterThan(0);
      expect(id).toBeLessThanOrEqual(0xffff_ffff);
      expect(id).not.toBe(first.views.active["orders/save"]);
      expect(id).not.toBe(
        fresh(lineage, ["orders/submit"]).handlers.active["orders/submit"],
      );
      expect(id).not.toBe(
        fresh("22".repeat(32), ["orders/save"]).handlers.active["orders/save"],
      );
      expect(id).toBe(
        fresh(lineage, ["a/remove", "orders/save"]).handlers
          .active["orders/save"],
      );
    });

    it("derives 32-byte wire site IDs that follow renames in the lock", () => {
      const before = initialLock();
      const from = "orders/row/create";
      const to = "orders/row/insert";
      const other = "orders/summaries/group";
      const site = deriveSiteId(before, from);
      const { lock: renamed } = reconcilePlanLock(before, {
        ...declarations,
        derivedSites: [to, other],
      }, { updateLock: true, renames: [{ kind: "derivedSites", from, to }] });
      expect(site).toHaveLength(32);
      expect(site).not.toEqual(deriveSiteId(before, other));
      expect(deriveSiteId(parsePlanLock(serializePlanLock(renamed)), to))
        .toEqual(site);
      expect(() => deriveSiteId(renamed, from)).toThrow("PLAN-12 missing site");

      const source = decodeExecutablePlan(RUST_EXECUTABLE);
      const bytes = encodeExecutablePlan({
        ...source,
        subPlans: new Map([[0, { ...source.subPlans.get(0)!, site }]]),
      }).bytes;
      expect(decodeExecutablePlan(bytes).subPlans.get(0)?.site).toEqual(site);
    });

    it("requires an explicit update and retains IDs across author-directed renames", () => {
      const before = initialLock();
      const beforeJson = serializePlanLock(before);
      const changed = {
        ...declarations,
        relations: [
          { name: "purchases", fields: ["total", "quantity"] },
          declarations.relations[1],
        ],
      };
      expect(() => reconcilePlanLock(before, changed, { updateLock: false }))
        .toThrow(PlanLockChangeError);
      const id = before.relations.active.orders;
      const field = before.fields[id].active.amount;
      const renames = [
        { kind: "relations", from: "orders", to: "purchases" },
        { kind: "fields", relationId: id, from: "amount", to: "total" },
      ] as const;
      try {
        reconcilePlanLock(before, changed, { updateLock: false, renames });
        throw new Error("Expected a lock diagnostic");
      } catch (error) {
        expect(error).toBeInstanceOf(PlanLockChangeError);
        if (!(error instanceof PlanLockChangeError)) throw error;
        expect(error.diff).toEqual({
          added: [],
          retired: [],
          renamed: [{ ...renames[0], id }, { ...renames[1], id: field }],
        });
      }
      expect(serializePlanLock(before)).toBe(beforeJson);
      const { lock } = reconcilePlanLock(before, changed, {
        updateLock: true,
        renames,
      });
      expect(lock.relations.active.purchases).toBe(id);
      expect(lock.fields[id].active.total).toBe(field);
      expect(lock.fields[id].retired).toEqual([]);
    });

    it("requires an explicit rename or retirement when fields disappear and appear together", () => {
      const { lock: before } = reconcilePlanLock(createPlanLock(lineage), {
        relations: [{ name: "items", fields: ["price"] }],
      }, { updateLock: true });
      const relationId = before.relations.active.items;
      const id = before.fields[relationId].active.price;
      const scope = { kind: "fields", relationId } as const;
      const changed = { relations: [{ name: "items", fields: ["cost"] }] };
      try {
        reconcilePlanLock(before, changed, { updateLock: true });
        throw new Error("Expected a lock ambiguity");
      } catch (error) {
        if (!(error instanceof PlanLockAmbiguityError)) throw error;
        expect(error.removed).toEqual([{ ...scope, name: "price", id }]);
        expect(error.added).toEqual(["cost"]);
        expect(error.message).toContain("`renames` to retain IDs or `retire`");
      }
      const { lock: renamed } = reconcilePlanLock(before, changed, {
        updateLock: true,
        renames: [{ ...scope, from: "price", to: "cost" }],
      });
      expect(renamed.fields[relationId].active.cost).toBe(id);
      expect(renamed.fields[relationId].retired).toEqual([]);

      const { lock: replaced } = reconcilePlanLock(before, changed, {
        updateLock: true,
        retire: [{ ...scope, name: "price" }],
      });
      expect(replaced.fields[relationId].active.cost).not.toBe(id);
      expect(replaced.fields[relationId].retired).toEqual([id]);
      expect(before.fields[relationId].active.price).toBe(id);
    });

    it("reserves retired IDs when declarations return", () => {
      const before = initialLock();
      const retained = before.relations.active.orders;
      const removed = before.relations.active.customers;
      const relation = (
        fields: readonly string[],
      ) => [{ name: "orders", fields }];
      const { lock: after } = reconcilePlanLock(before, {
        ...declarations,
        relations: relation(["amount", "currency"]),
        derivedSites: ["orders/summaries/group", "orders/adjust/create"],
      }, {
        updateLock: true,
        retire: [
          { kind: "fields", relationId: retained, name: "quantity" },
          { kind: "derivedSites", name: "orders/row/create" },
        ],
      });
      const quantity = before.fields[retained].active.quantity;
      expect(after.relations.retired).toEqual([removed]);
      expect(after.fields[removed].retired).toEqual([
        before.fields[removed].active.amount,
      ]);
      expect(after.fields[retained].retired).toEqual([quantity]);
      expect(after.fields[retained].active.currency).not.toBe(quantity);
      expect(after.derivedSites.active["orders/summaries/group"])
        .toBe(before.derivedSites.active["orders/summaries/group"]);
      const { lock: reopened } = reconcilePlanLock(
        parsePlanLock(serializePlanLock(after)),
        {
          ...declarations,
          relations: [
            ...relation(["amount", "quantity", "currency"]),
            declarations.relations[1],
          ],
        },
        {
          updateLock: true,
          retire: [{ kind: "derivedSites", name: "orders/adjust/create" }],
        },
      );
      expect(reopened.relations.active.customers).not.toBe(removed);
      expect(reopened.fields[retained].active.quantity).not.toBe(quantity);
      expect(reopened.fields[removed].retired).toEqual(
        after.fields[removed].retired,
      );
      expect(reopened.derivedSites.active["orders/row/create"])
        .not.toBe(before.derivedSites.active["orders/row/create"]);
    });

    it("probes past active and retired IDs in other namespaces", () => {
      const empty = createPlanLock(lineage);
      const input = { relations: [], handlers: ["save"] };
      const { lock: fresh } = reconcilePlanLock(empty, input, {
        updateLock: true,
      });
      const candidate = fresh.handlers.active.save;
      const next = (id: number) => id === 0xffff_ffff ? 1 : id + 1;
      const occupied = {
        ...empty,
        policies: { active: {}, retired: [candidate] },
        views: { active: { view: next(candidate) }, retired: [] },
      };
      const { lock } = reconcilePlanLock(occupied, {
        ...input,
        views: ["view"],
      }, {
        updateLock: true,
      });
      expect(lock.handlers.active.save).toBe(next(next(candidate)));
      expect(() =>
        parsePlanLock(JSON.stringify({ ...occupied, handlers: fresh.handlers }))
      )
        .toThrow(`Duplicate permanent ID ${candidate}`);
      expect(() =>
        parsePlanLock(JSON.stringify({
          ...occupied,
          handlers: { active: {}, retired: [candidate] },
        }))
      ).toThrow(`Duplicate permanent ID ${candidate}`);
    });

    it("fails closed for missing entries, duplicate sites, and colliding retired IDs", () => {
      const lock = initialLock();
      const missing = { ...lock, handlers: { active: {}, retired: [] } };
      try {
        reconcilePlanLock(missing, declarations, { updateLock: false });
        throw new Error("Expected a lock diagnostic");
      } catch (error) {
        if (!(error instanceof PlanLockChangeError)) throw error;
        expect(error.diff.added).toEqual([{
          kind: "handlers",
          name: "save",
          id: lock.handlers.active.save,
        }]);
      }
      expect(() =>
        reconcilePlanLock(lock, {
          ...declarations,
          derivedSites: ["same/path", "same/path"],
        }, { updateLock: true })
      ).toThrow("PLAN-12 ambiguous");
      expect(() =>
        parsePlanLock(JSON.stringify({
          ...lock,
          handlers: { ...lock.handlers, retired: [lock.handlers.active.save] },
        }))
      ).toThrow("Duplicate permanent ID");
    });

    it("treats every lock name as data and reserves the maximum ID", () => {
      const empty = createPlanLock(lineage);
      expect(empty.handlers.active.constructor).toBeUndefined();
      const { lock } = reconcilePlanLock(empty, {
        relations: [{ name: "__proto__", fields: ["constructor"] }],
      }, { updateLock: true });
      const id = lock.relations.active["__proto__"];
      expect(
        parsePlanLock(serializePlanLock(lock)).relations.active["__proto__"],
      )
        .toBe(id);
      expect(lock.fields[id].active["constructor"]).toBeGreaterThan(0);
      const { lock: extended } = reconcilePlanLock({
        ...lock,
        handlers: { active: {}, retired: [0xffff_ffff] },
      }, {
        relations: [{ name: "__proto__", fields: ["constructor"] }],
        handlers: ["save"],
      }, { updateLock: true });
      expect(extended.handlers.active.save).not.toBe(0xffff_ffff);
    });

    it("rejects duplicate JSON member names, including escaped spellings", () => {
      const json = serializePlanLock(initialLock());
      for (const duplicate of ['"save"', '"s\\u0061ve"']) {
        expect(() =>
          parsePlanLock(json.replace('"save":', `${duplicate}: 9, "save":`))
        )
          .toThrow('Duplicate JSON member "save"');
      }
      expect(() =>
        parsePlanLock(json.replace('"version":', '"version": 2, "version":'))
      )
        .toThrow('Duplicate JSON member "version"');
    });
  });
});
