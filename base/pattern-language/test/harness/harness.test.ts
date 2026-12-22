import { expect } from "@std/expect";

import ts from "typescript";

import { describe, it } from "@commonfabric/test-support/test";

import {
  declaredAuthoringExports,
  excludedAuthoringExports,
  fixtureAuthoringImports,
  plainAuthoringMatrix,
} from "./authoring-matrix.ts";
import { fixtureCases } from "./coverage.ts";
import { assertPlainRenameReorderInvariance } from "./invariance.ts";
import type { HarnessFixture } from "./mod.ts";
import { createHarnessProgram } from "./program.ts";
import { fixtureView, runPlainProbe } from "./plain-module.ts";
import { surveyWorkloads } from "./survey.ts";
import { declaredStdlibMembers, stdlibMatrix } from "./stdlib-matrix.ts";
import { authoredSyntaxKinds, syntaxMatrix } from "./syntax-matrix.ts";

/** Loads a source and its dependencies into one fixture program. */
function loadFixture(
  { source, file: entry = "/fixture.tsx", modules }: HarnessFixture,
) {
  return { program: createHarnessProgram(source, entry, modules), entry };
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

    it("exercises the package's exported authoring types and helpers", () => {
      const covered = new Set<string>();
      for (const { exports, test: { fixture } } of plainAuthoringMatrix) {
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
      if (test.admitted) {
        it(`evaluates ${name}`, () => {
          const { program, entry } = loadFixture(test.fixture);
          expect(test.fixture.probes).toHaveLength(1);
          expect(runPlainProbe(program, entry, test.fixture.probes![0]))
            .toEqual(test.expected);
        });
      }
    }

    it("keeps the same derived values, view, and event outcomes after renaming and reordering", () => {
      assertPlainRenameReorderInvariance();
    });
  });

  describe("the plain JavaScript oracle", () => {
    it("writes through a shelf setting and omits the toggle when absent", () => {
      const { program, entry } = loadFixture(surveyWorkloads.home.fixture);
      for (const present of [true, false]) {
        let value = false;
        const view = runPlainProbe(program, entry, {
          name: "HomeItemShelf",
          inputs: () => ({
            args: [{
              title: "Inbox",
              items: [],
              showSummaries: present
                ? { get: () => value, set: (v: boolean) => value = v }
                : undefined,
            }],
          }),
          observe: ({ HomeItemShelf }, ...args) => {
            if (typeof HomeItemShelf !== "function") throw new Error();
            const view = fixtureView(HomeItemShelf(...args)) as {
              props: { children: { props: { onClick: () => void } }[] };
            };
            const button = view.props.children[1];
            if (button) button.props.onClick();
            return !!button;
          },
        });
        expect(view).toBe(present);
        expect(value).toBe(present);
      }
    });

    it("reads named imports from a cyclic module after initialization", () => {
      const { program, entry } = loadFixture({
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
      const { program, entry } = loadFixture({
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

    it("keeps declared fields and writes them in the order of their names", () => {
      const { program, entry } = loadFixture({
        source: `
          type Page = {
            items: { id: string; 10?: boolean; 9?: boolean }[];
            next: { kind: "end" } | { kind: "more"; at: [number, string] };
          };
          export function probe(raw: string) {
            const page: Page = JSON.parse(raw);
            return JSON.stringify({ next: page.next, items: page.items });
          }
        `,
      });
      expect(runPlainProbe(program, entry, {
        name: "probe",
        inputs: () => ({
          args: [
            '{"next":{"kind":"more","x":0,"at":[1,"é"]},"y":[null],' +
            '"items":[{"id":"a","9":true,"10":false,"z":{}},{"id":"b"}]}',
          ],
        }),
      })).toBe(
        '{"items":[{"9":true,"10":false,"id":"a"},{"id":"b"}],' +
          '"next":{"at":[1,"é"],"kind":"more"}}',
      );
    });

    it("checks nested values and literals at an asserted JSON boundary", () => {
      const { program, entry } = loadFixture({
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
});
