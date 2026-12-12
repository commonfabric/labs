import { expect } from "@std/expect";

import ts from "typescript";

import { describe, it } from "@commonfabric/test-support/test";

import {
  createPlanLock,
  encodeExecutablePlan,
  type ExecutablePlan,
} from "../../src/mod.ts";
import {
  authoringMatrix,
  declaredAuthoringExports,
  fixtureAuthoringImports,
} from "./authoring-matrix.ts";
import { loweringCases } from "./coverage.ts";
import { expression } from "./fixtures.ts";
import { assertPlainRenameReorderInvariance } from "./invariance.ts";
import {
  checkFixture,
  type HarnessOptions,
  type PatternCompiler,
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
      for (const entry of authoringMatrix) {
        const imports = fixtureAuthoringImports(entry.test.fixture.source);
        for (const name of entry.exports.split(" ")) {
          expect(imports.has(name), name).toBe(true);
          covered.add(name);
        }
      }
      expect(covered).toEqual(declaredAuthoringExports());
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

  describe("the four stages", () => {
    it("runs the optional verifier on decoded bytes before evaluating the plan", async () => {
      const calls: string[] = [];
      const result = await runLoweringHarness(fixture, {
        compile: (program, options) => {
          calls.push("compile");
          expect(program.getSourceFile(options.entry)?.text).toBe(
            fixture.source,
          );
          expect(options.updateLock).toBe(false);
          return {
            accepted: true,
            diagnostics: [],
            plan: constantPlan,
            planBytes: bytes,
          };
        },
      }, {
        verify: ({ plan, bytes: actual }) => {
          calls.push("verify");
          expect(plan).not.toBe(constantPlan);
          expect(actual).toEqual(bytes);
        },
        execute: ({ plan }, name) => {
          calls.push("execute");
          expect(name).toBe("probe");
          const constant = plan.constants[0];
          return constant.variant === "Value" &&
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

    it("requires a plan executor and catches null, empty-string, and omitted results", async () => {
      const compiler: PatternCompiler = {
        compile: () => ({ accepted: true, diagnostics: [], planBytes: bytes }),
      };
      await expect(runLoweringHarness(fixture, compiler))
        .rejects.toThrow("requires probes and a plan executor");
      for (const placeholder of [null, "", undefined]) {
        await expect(runLoweringHarness(fixture, compiler, {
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
