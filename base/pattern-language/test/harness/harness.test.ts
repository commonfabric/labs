import { expect } from "@std/expect";

import ts from "typescript";

import { describe, it } from "@commonfabric/test-support/test";

import {
  allAuthoringMatrix,
  declaredAuthoringExports,
  excludedAuthoringExports,
  fixtureAuthoringImports,
} from "./authoring-matrix.ts";
import { evaluateFixture } from "./compare.ts";
import { fixtureCases } from "./coverage.ts";
import { createHarnessProgram } from "./program.ts";
import { declaredStdlibMembers, stdlibMatrix } from "./stdlib-matrix.ts";
import { authoredSyntaxKinds, syntaxMatrix } from "./syntax-matrix.ts";

describe("harness", () => {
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
      for (const { exports, test: { fixture } } of allAuthoringMatrix) {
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
    for (const [name, test] of fixtureCases()) {
      // JavaScript orders strings by UTF-16 unit.
      if (
        !test.admitted || test.observation === "types" ||
        "steps" in test.observation || name === "code point order"
      ) continue;
      const { value } = test.observation;
      it(`states what JavaScript gives for ${name}`, () => {
        expect(evaluateFixture(test.fixture)).toEqual(value);
      });
    }
  });
});
