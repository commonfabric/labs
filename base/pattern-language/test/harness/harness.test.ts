import { expect } from "@std/expect";

import ts from "typescript";

import { describe, it } from "@commonfabric/test-support/test";

import {
  allAuthoringMatrix,
  declaredAuthoringExports,
  excludedAuthoringExports,
  fixtureAuthoringImports,
} from "./authoring-matrix.ts";
import { evaluateFixture, refusedRecord } from "./compare.ts";
import { fixtureCases } from "./coverage.ts";
import { createHarnessProgram } from "./program.ts";
import {
  declaredStdlibMembers,
  stdlibContexts,
  stdlibMatrix,
} from "./stdlib-matrix.ts";
import { authoredSyntaxKinds, syntaxMatrix } from "./syntax-matrix.ts";

/** The document whose standard library table lists what does not compile yet. */
const languageDocument = new URL(
  "../../../../docs/specs/compiled-row-runtime/02-pattern-language.md",
  import.meta.url,
);

/** Names a member as the table does, such as `pop` or `Object.keys`. */
function tableName(owner: string, member: string): string {
  if (owner.endsWith("Constructor") || owner === "Map" || owner === "Set") {
    return `\`${owner.replace(/Constructor$/u, "")}.${member}\``;
  }
  return `\`${member}\``;
}

/** Reads the entries in the table's column of forms that do not compile yet. */
async function notYetCompiled(): Promise<string[]> {
  const lines = (await Deno.readTextFile(languageDocument)).split("\n");
  const start = lines.findIndex((line) =>
    line.startsWith("| On |") && line.endsWith("| Not yet compiled |")
  );
  expect(start).toBeGreaterThan(-1);
  const entries = new Set<string>();
  for (const line of lines.slice(start + 2)) {
    if (!line.startsWith("|")) break;
    const cell = line.split(/(?<!\\)\|/u)[4].trim();
    for (const entry of cell.split(", ")) if (entry) entries.add(entry);
  }
  return [...entries].sort();
}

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

    it("states in the language table what the compiler refuses", async () => {
      const refused = new Set(
        (await Deno.readTextFile(refusedRecord)).trimEnd().split("\n")
          .map((line) => line.split("\t")[0]),
      );
      const names = [
        ...stdlibMatrix.flatMap(({ owner, member }) =>
          refused.has(`${owner}.${member}`) ? [tableName(owner, member)] : []
        ),
        ...Object.keys(stdlibContexts).filter((name) => refused.has(name)),
      ];
      expect(await notYetCompiled()).toEqual([...new Set(names)].sort());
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
