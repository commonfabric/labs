import { expect } from "@std/expect";

import ts from "typescript";

import { describe, it } from "@commonfabric/test-support/test";

import {
  createPlanLock,
  type EffectSummary,
  encodeExecutablePlan,
  type ExecutablePlan,
} from "../../src/mod.ts";
import {
  authoringMatrix,
  declaredAuthoringExports,
  excludedAuthoringExports,
  fixtureAuthoringImports,
} from "./authoring-matrix.ts";
import { loweringCases } from "./coverage.ts";
import { expression } from "./fixtures.ts";
import { assertPlainRenameReorderInvariance } from "./invariance.ts";
import {
  checkFixture,
  createHarnessProgram,
  type HarnessOptions,
  type PatternCompiler,
  type ProbeTarget,
  runLoweringHarness,
} from "./mod.ts";
import { runPlainProbe } from "./plain-module.ts";
import { declaredStdlibMembers, stdlibMatrix } from "./stdlib-matrix.ts";
import { authoredSyntaxKinds, syntaxMatrix } from "./syntax-matrix.ts";

const emptyCompiler: PatternCompiler = {
  compile: () => ({ accepted: true, diagnostics: [] }),
};

const emptyPlan: ExecutablePlan = {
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

const fixture = expression("3 * 4", 12).fixture;
const constantPlan: ExecutablePlan = {
  ...emptyPlan,
  types: [{ variant: "Number" }],
  constants: [{
    variant: "Value",
    ty: 0,
    value: { variant: "Number", value: 12 },
  }],
};
const bytes = encodeExecutablePlan(constantPlan).bytes;

const emptyEffects: EffectSummary = {
  reads: {
    relations: new Set(),
    fields: new Set(),
    throughParameters: new Map(),
    queries: new Set(),
    inputs: new Set(),
  },
  writes: new Set(),
  writesThroughParameters: new Map(),
  creates: new Set(),
  createsInstances: new Set(),
  removes: new Set(),
  sends: new Set(),
  effects: new Set(),
  context: new Set(),
};

// A constant fold still emits a callable function that returns its result.
const executablePlan: ExecutablePlan = {
  ...constantPlan,
  types: [...constantPlan.types, {
    variant: "Signature",
    parameters: [],
    result: 0,
  }],
  functions: [{
    signature: 1,
    kind: { variant: "Pure" },
    locals: [],
    body: {
      parameters: [],
      result: 0,
      instructions: [{
        result: 0,
        operation: { variant: "Constant", constant: 0 },
      }],
      exit: { variant: "Return", value: 0 },
    },
    effects: emptyEffects,
    calls: new Set(),
    resultLabel: { variant: "Dynamic" },
  }],
};
const probeTargets = new Map<string, ProbeTarget>([
  ["probe", { kind: "function", id: 0 }],
]);

describe("The lowering harness", () => {
  describe("matrix completeness", () => {
    it("covers the authored syntax enum and parses every listed kind in its fixture", () => {
      const names = new Set(syntaxMatrix.flatMap(({ kinds }) => kinds));
      expect(names).toEqual(authoredSyntaxKinds());
      for (const { kinds, test } of syntaxMatrix) {
        const file = ts.createSourceFile(
          test.fixture.file ?? "/fixture.tsx",
          test.fixture.source,
          ts.ScriptTarget.ESNext,
          true,
        );
        const present = new Set<ts.SyntaxKind>();
        const visit = (node: ts.Node): void => {
          present.add(node.kind);
          for (const child of node.getChildren(file)) visit(child);
        };
        visit(file);
        for (const name of kinds) {
          expect(
            present.has(ts.SyntaxKind[name as keyof typeof ts.SyntaxKind]),
            name,
          )
            .toBe(true);
        }
      }
    });

    it("covers every member in the pinned declarations exactly once", () => {
      const keys = stdlibMatrix.map(({ owner, member }) =>
        `${owner}.${member}`
      );
      expect(new Set(keys).size).toBe(keys.length);
      expect(new Set(keys)).toEqual(declaredStdlibMembers());
    });

    it("exercises the package's exported authoring types and helpers", () => {
      const covered = new Set<string>();
      for (const { exports, test: { fixture } } of authoringMatrix) {
        const entry = fixture.file ?? "/fixture.tsx";
        const program = createHarnessProgram(
          fixture.source,
          entry,
          fixture.modules,
          {
            noUnusedLocals: true,
          },
        );
        const file = program.getSourceFile(entry)!;
        expect(
          program.getSemanticDiagnostics(file).map(({ messageText }) =>
            ts.flattenDiagnosticMessageText(messageText, "\n")
          ),
          exports,
        ).toEqual([]);
        const imports = fixtureAuthoringImports(fixture.source);
        for (const name of exports.split(" ")) {
          expect(imports.has(name), name).toBe(true);
          covered.add(name);
        }
      }
      for (const [name, reason] of excludedAuthoringExports) {
        expect(covered.has(name), name).toBe(false);
        expect(reason.trim(), name).not.toBe("");
      }
      expect(new Set([...covered, ...excludedAuthoringExports.keys()]))
        .toEqual(declaredAuthoringExports());
    });
  });

  describe("the fixture corpus", () => {
    for (const [name, test] of loweringCases()) {
      if (test.admitted) {
        it(`accepts and evaluates ${name}`, async () => {
          const { program, entry, check } = checkFixture(test.fixture);
          expect(check.diagnostics).toEqual([]);
          expect(test.fixture.probes).toHaveLength(1);
          expect(runPlainProbe(program, entry, test.fixture.probes![0]))
            .toEqual(test.expected);
          await expect(runLoweringHarness(test.fixture, emptyCompiler))
            .rejects.toThrow(
              "Rule 5: accepted lowering emitted no executable plan",
            );
        });
      } else if (test.fixture.rejection?.stage === "lower") {
        it(`requires lowering to reject ${name} with a diagnostic`, async () => {
          expect(checkFixture(test.fixture).check.diagnostics).toEqual([]);
          await expect(runLoweringHarness(test.fixture, emptyCompiler))
            .rejects.toThrow("Rule 5: lowering silently accepted");
        });
      } else {
        it(`rejects ${name} with the stated rule and span`, () => {
          expect(checkFixture(test.fixture).check.accepted).toBe(false);
        });
      }
    }

    it("keeps the same derived values, view, and event outcomes after renaming and reordering", () => {
      assertPlainRenameReorderInvariance();
    });
  });

  describe("the plain JavaScript oracle", () => {
    it("reads named imports from a cyclic module after initialization", () => {
      const { program, entry } = checkFixture({
        source: `
          import { readTotal } from "./helper.ts";
          export const total = 7;
          export function probe() { return readTotal(); }
        `,
        modules: {
          "/helper.ts": `
            import { total as importedTotal } from "./fixture.tsx";
            export function readTotal(): number { return importedTotal; }
          `,
        },
      });
      expect(runPlainProbe(program, entry, { name: "probe" })).toBe(7);
    });

    it("faults at the declared JSON boundary before consuming a malformed field", () => {
      const { program, entry } = checkFixture({
        source: `
          interface Counts { count: number }
          export function probe(raw: string) {
            const decoded: Counts = JSON.parse(raw);
            return decoded.count + 1;
          }
        `,
      });
      const run = (raw: string) =>
        runPlainProbe(program, entry, {
          name: "probe",
          inputs: () => ({ args: [raw] }),
        });
      expect(run('{"count":6}')).toBe(7);
      expect(() => run('{"count":"wrong"}')).toThrow(TypeError);
      expect(() => run('{"count":"wrong"}')).toThrow("does not match Counts");
      expect(() => run("{}")).toThrow("does not match Counts");
    });

    it("checks nested values and literals at an asserted JSON boundary", () => {
      const { program, entry } = checkFixture({
        source: `
          type Reply = { kind: "ok"; counts: readonly [number, ...number[]] } |
            { kind: "missing"; note?: string };
          export function probe(raw: string) {
            const reply = JSON.parse(raw) as Reply;
            return reply.kind === "ok" ? reply.counts[0] : reply.note;
          }
        `,
      });
      const run = (raw: string) =>
        runPlainProbe(program, entry, {
          name: "probe",
          inputs: () => ({ args: [raw] }),
        });
      expect(run('{"kind":"ok","counts":[7,8]}')).toBe(7);
      expect(run('{"kind":"missing"}')).toBeUndefined();
      expect(() => run('{"kind":"ok","counts":[7,"wrong"]}'))
        .toThrow("does not match Reply");
      expect(() => run('{"kind":"other"}')).toThrow("does not match Reply");
    });
  });

  describe("the four stages", () => {
    it("runs the semantic verifier on decoded bytes before evaluating the plan", async () => {
      const calls: string[] = [];
      const executableBytes = encodeExecutablePlan(executablePlan).bytes;
      const result = await runLoweringHarness(fixture, {
        compile: (program, options) => {
          calls.push("compile");
          expect(program.getSourceFile(options.entry)?.text).toBe(
            fixture.source,
          );
          expect(options.updateLock).toBe(false);
          expect(options.probes).toEqual(["probe"]);
          return {
            accepted: true,
            diagnostics: [],
            plan: executablePlan,
            planBytes: executableBytes,
            probes: probeTargets,
          };
        },
      }, {
        verify: ({ plan, bytes: actual }) => {
          calls.push("verify");
          expect(plan).not.toBe(executablePlan);
          expect(plan).toEqual(executablePlan);
          expect(actual).toEqual(executableBytes);
        },
        execute: ({ plan }, target) => {
          calls.push("execute");
          expect(target).toEqual({ kind: "function", id: 0 });
          const { instructions, exit } = plan.functions[target.id].body;
          const returned = exit.variant === "Return" &&
            instructions.find(({ result }) => result === exit.value);
          const op = returned && returned.operation;
          const constant = op && op.variant === "Constant" &&
            plan.constants[op.constant];
          return constant && constant.variant === "Value" &&
              constant.value.variant === "Number"
            ? constant.value.value
            : undefined;
        },
      });
      expect(calls).toEqual(["compile", "verify", "execute"]);
      expect(result.observations).toEqual(new Map([["probe", 12]]));
    });

    it("halts at the checker for an excluded construct", async () => {
      const result = await runLoweringHarness({
        source: "function probe() { debugger; }",
        rejection: {
          stage: "check",
          diagnostic: { rule: "LANG-35", text: "debugger;" },
        },
      }, {
        compile: () => {
          throw new Error("Checker passed control to lowering");
        },
      });
      expect(result.check.accepted).toBe(false);
      expect(result.observations.size).toBe(0);
    });

    it("rejects a canonical plan with empty executable sections", async () => {
      await expect(runLoweringHarness(fixture, {
        compile: () => ({ accepted: true, diagnostics: [], plan: emptyPlan }),
      })).rejects.toThrow(
        "Rule 5: accepted lowering emitted an empty executable plan",
      );
    });

    it("rejects malformed bytes or a plan object that disagrees with its bytes", async () => {
      await expect(runLoweringHarness(fixture, {
        compile: () => ({
          accepted: true,
          diagnostics: [],
          planBytes: bytes.slice(0, -1),
        }),
      })).rejects.toThrow();
      await expect(runLoweringHarness(fixture, {
        compile: () => ({
          accepted: true,
          diagnostics: [],
          plan: emptyPlan,
          planBytes: bytes,
        }),
      })).rejects.toThrow("Plan object disagrees with emitted bytes");
    });

    it("requires lowering to populate each section named by the fixture", async () => {
      await expect(
        runLoweringHarness({ ...fixture, requiredSections: ["handlers"] }, {
          compile: () => ({
            accepted: true,
            diagnostics: [],
            planBytes: bytes,
          }),
        }),
      ).rejects.toThrow(
        "Rule 5: accepted lowering omitted the handlers section",
      );
    });

    it("rejects a constant-only stub even when its executor would return 12", async () => {
      await expect(runLoweringHarness(fixture, {
        compile: () => ({
          accepted: true,
          diagnostics: [],
          planBytes: bytes,
          probes: probeTargets,
        }),
      }, {
        verify: () => {
          throw new Error("The stub reached semantic verification");
        },
        execute: () => 12,
      })).rejects.toThrow(
        "probe probe does not resolve to an emitted function",
      );
    });

    it("requires every probe to resolve in its own executable section", async () => {
      for (
        const target of [
          undefined,
          { kind: "function", id: 1 },
          { kind: "view", id: 0 },
          { kind: "handler", id: 0 },
        ] as const
      ) {
        await expect(runLoweringHarness(fixture, {
          compile: () => ({
            accepted: true,
            diagnostics: [],
            plan: executablePlan,
            probes: target && new Map([["probe", target]]),
          }),
        })).rejects.toThrow(
          "probe probe does not resolve to an emitted function",
        );
      }
    });

    it("requires semantic verification and execution and catches placeholder results", async () => {
      const compiler: PatternCompiler = {
        compile: () => ({
          accepted: true,
          diagnostics: [],
          plan: executablePlan,
          probes: probeTargets,
        }),
      };
      const verify = ({ plan }: { plan: ExecutablePlan }) => {
        expect(plan.functions).toEqual(executablePlan.functions);
      };
      for (const options of [{ verify }, { execute: () => 12 }]) {
        await expect(runLoweringHarness(fixture, compiler, options))
          .rejects.toThrow("requires a semantic plan verifier and executor");
      }
      for (const placeholder of [null, "", undefined]) {
        await expect(runLoweringHarness(fixture, compiler, {
          verify,
          execute: () => placeholder,
        })).rejects.toThrow("Plain-JS mismatch");
      }
    });

    it("rejects a changed frozen lock before plan execution", async () => {
      const lock = createPlanLock("01".repeat(32));
      const returned = createPlanLock("02".repeat(32));
      await expect(runLoweringHarness(fixture, {
        compile: () => ({
          accepted: true,
          diagnostics: [],
          planBytes: bytes,
          lock: returned,
        }),
      }, { lock })).rejects.toThrow("PLAN-11: lowering changed a frozen lock");
    });

    it("requires a lowering error to name the construct and its exact source span", async () => {
      const source =
        "function probe() { return tag`x`; } function tag(s: TemplateStringsArray) { return s[0]; }";
      const start = source.indexOf("tag`x`");
      const end = start + "tag`x`".length;
      const rejected = {
        source,
        rejection: {
          stage: "lower" as const,
          diagnostic: {
            rule: "PLAN-61",
            construct: "TaggedTemplateExpression",
            text: "tag`x`",
          },
        },
      };
      const diagnostic = {
        rule: "PLAN-61",
        construct: "TaggedTemplateExpression",
        severity: "error" as const,
        message: "Tagged template calls are outside the language.",
        rewrite: "Call a helper with an ordinary string.",
        file: "/fixture.tsx",
        start: { offset: start, line: 1, column: start + 1 },
        end: { offset: end, line: 1, column: end + 1 },
      };
      await expect(runLoweringHarness(rejected, {
        compile: () => ({ accepted: false, diagnostics: [] }),
      })).rejects.toThrow(
        "Rule 5: lowering rejected without a structured error",
      );
      const badErrors = [
        { ...diagnostic, construct: "CallExpression" },
        { ...diagnostic, end: { offset: end - 1, line: 1, column: end } },
      ];
      for (const error of badErrors) {
        await expect(runLoweringHarness(rejected, {
          compile: () => ({ accepted: false, diagnostics: [error] }),
        })).rejects.toThrow("Expected PLAN-61");
      }
      await expect(runLoweringHarness(rejected, {
        compile: () => ({
          accepted: false,
          diagnostics: [{
            ...diagnostic,
            start: { ...diagnostic.start, column: 1 },
          }],
        }),
      })).rejects.toThrow("Rule 5: malformed lowering diagnostic");
      const options: HarnessOptions = {
        verify: () => {
          throw new Error("A rejected plan reached verification");
        },
      };
      const result = await runLoweringHarness(rejected, {
        compile: () => ({ accepted: false, diagnostics: [diagnostic] }),
      }, options);
      expect(result.observations.size).toBe(0);
    });
  });
});
