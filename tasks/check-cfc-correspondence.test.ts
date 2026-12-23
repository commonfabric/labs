import { expect } from "@std/expect";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import { fromFileUrl, join } from "@std/path";

import { SNAPSHOT_PATH, type SpecSnapshot } from "./cfc-spec-snapshot.ts";
import {
  type CheckInput,
  CITATION_SOURCE,
  collectFindings,
  type Exemption,
  gatherInput,
  GOVERNED_SOURCE,
  readInput,
  report,
  show,
  type SourceFile,
} from "./check-cfc-correspondence.ts";

const STORE = "08-12-store-label-monotonicity.md";
const HASH_A = "a".repeat(64);
const HASH_B = "b".repeat(64);

const snapshot: SpecSnapshot = {
  specsCommit: "9e751d583760fe44780aad2f4b138edb2667fa1a",
  sections: ["8", "8.12", "8.12.1", "8.12.4"],
  functions: [
    { file: STORE, section: "8.12.1", name: "atomLe", sha256: HASH_A },
    {
      file: STORE,
      section: "8.12.1",
      name: "isMoreRestrictiveCNF",
      sha256: HASH_A,
    },
    { file: STORE, section: "8.12.4", name: "canWrite", sha256: HASH_B },
  ],
};

const input = (overrides: Partial<CheckInput>): CheckInput => ({
  snapshot,
  rustDecisionFiles: [],
  citationFiles: [],
  exemptions: [],
  markerFiles: [],
  budget: 3,
  ...overrides,
});

const messages = (findings: ReturnType<typeof collectFindings>): string[] =>
  findings.map((finding) => finding.message);

describe("check-cfc-correspondence", () => {
  describe("collectFindings()", () => {
    it("returns no findings for decisions and citations that agree with the snapshot", () => {
      const citing: SourceFile = {
        path: "runtime/core/kernel/src/decisions/prepare.rs",
        text: "// §8.12.1 decides this, and §8 frames it.\n",
      };
      expect(collectFindings(input({ citationFiles: [citing] }))).toEqual([]);
    });

    describe("pinned Rust decisions", () => {
      const path = "runtime/core/kernel/src/decisions/mod.rs";
      const declaration = "pub fn atom_le() {}";
      const header = `/// @spec ${STORE} §8.12.1 atomLe sha256:${HASH_A}`;
      const rustFindings = (text: string) =>
        collectFindings(input({ rustDecisionFiles: [{ path, text }] }));

      it("accepts the real decision module against the checked-in snapshot", async () => {
        const actual = await readInput(
          fromFileUrl(new URL("..", import.meta.url)),
        );
        const module = actual.rustDecisionFiles?.find((file) =>
          file.path === path
        );
        expect(module).toBeDefined();
        expect(collectFindings(input({
          snapshot: actual.snapshot,
          rustDecisionFiles: [module!],
        }))).toEqual([]);
      });

      it("reports absent, stale and differently named headers at the public function", () => {
        const cases = [
          [declaration, 1],
          [header.replace(HASH_A, HASH_B) + "\n" + declaration, 2],
          [
            header.replace("atomLe", "isMoreRestrictiveCNF") + "\n" +
            declaration,
            2,
          ],
        ] as const;
        for (const [text, line] of cases) {
          expect(rustFindings(text)).toEqual([{
            file: path,
            line,
            message:
              "Rust kernel decision \`atom_le()\` needs one matching pinned \`@spec\` header",
          }]);
        }
      });

      it("refuses std, host and external module paths while allowing label types", () => {
        const code = [
          "use super::{Atom, Label};",
          "use serde::Deserialize;",
          "use std::{cmp, net};",
          "use crate::filesystem::read;",
          header,
          "pub fn atom_le() {",
          "    std::time::SystemTime::now();",
          "    super::host::read();",
          "}",
        ];
        expect(rustFindings(code.join("\n"))).toEqual(
          [2, 3, 4, 7, 8].map((line) => ({
            file: path,
            line,
            message:
              "A Rust kernel decision reaches outside its allowed data types",
          })),
        );
      });
    });
    describe("citations against the section list", () => {
      const cited = (text: string): SourceFile => ({
        path: "runtime/core/kernel/src/decisions/prepare.rs",
        text,
      });

      it("accepts a citation of a section the snapshot has, with or without a space", () => {
        const file = cited("// §8.12.1 and § 8.12.4, and chapter §8.\n");
        expect(collectFindings(input({ citationFiles: [file] }))).toEqual([]);
      });

      it("reports a citation of a section the snapshot lacks, with its line", () => {
        const file = cited("// fine: §8.12.1\n// stale: §8.15.12 here\n");
        const findings = collectFindings(input({ citationFiles: [file] }));
        expect(findings.map((finding) => [finding.line, finding.message]))
          .toEqual([[
            2,
            "cites §8.15.12, which the specification at 9e751d58 has no " +
            "section for",
          ]]);
      });

      it("accepts a citation an exemption names, and reports one it stops writing", () => {
        const exemptions: Exemption[] = [
          {
            file: "runtime/core/kernel/src/decisions/prepare.rs",
            citation: "§3.2.1",
            reason: "a labs document's section",
          },
          {
            file: "runtime/core/kernel/src/decisions/prepare.rs",
            citation: "§9.9.9",
            reason: "gone",
          },
        ];
        const file = cited("// template-population §3.2.1\n");
        expect(
          messages(
            collectFindings(input({ citationFiles: [file], exemptions })),
          ),
        ).toEqual([
          "EXEMPTIONS excuses §9.9.9, and the file no longer writes it",
        ]);
      });

      it("reports an exemption with no reason", () => {
        const exemptions: Exemption[] = [{
          file: "runtime/core/kernel/src/decisions/prepare.rs",
          citation: "§3.2.1",
          reason: " ",
        }];
        const file = cited("// §3.2.1\n");
        expect(
          messages(
            collectFindings(input({ citationFiles: [file], exemptions })),
          ),
        ).toEqual(["the EXEMPTIONS entry for §3.2.1 gives no reason"]);
      });

      it("holds an exemption to its own file", () => {
        const exemptions: Exemption[] = [{
          file: "runtime/core/kernel/src/decisions/other.rs",
          citation: "§3.2.1",
          reason: "a labs document's section",
        }];
        const file = cited("// §3.2.1\n");
        expect(
          messages(
            collectFindings(input({ citationFiles: [file], exemptions })),
          ),
        ).toEqual([
          "EXEMPTIONS excuses §3.2.1, and the file no longer writes it",
          "cites §3.2.1, which the specification at 9e751d58 has no " +
          "section for",
        ]);
      });
    });

    describe("`SPEC-PENDING` markers", () => {
      const marked = (path: string, text: string): SourceFile => ({
        path,
        text,
      });
      const ruled =
        "// SPEC-PENDING https://github.com/commonfabric/specs/pull/61\n";

      it("accepts markers within budget that name a specs pull request", () => {
        const files = [
          marked("runtime/core/kernel/src/decisions/prepare.rs", ruled + ruled),
          marked("runtime/client/src/render/mod.ts", ruled),
        ];
        expect(collectFindings(input({ markerFiles: files }))).toEqual([]);
      });

      it("reports a marker naming no specs pull request, with its line", () => {
        const file = marked(
          "runtime/core/kernel/src/decisions/prepare.rs",
          "const x = 1;\n// SPEC-PENDING: waiting on the ruling\n",
        );
        const findings = collectFindings(input({ markerFiles: [file] }));
        expect(findings.map((finding) => [finding.line, finding.message]))
          .toEqual([[
            2,
            "a `SPEC-PENDING` marker names no " +
            "`https://github.com/commonfabric/specs/pull/<n>`",
          ]]);
      });

      it("reports markers over budget", () => {
        const file = marked(
          "runtime/core/kernel/src/decisions/prepare.rs",
          ruled + ruled + ruled + ruled,
        );
        expect(messages(collectFindings(input({ markerFiles: [file] }))))
          .toEqual([
            "4 `SPEC-PENDING` markers across the governed files exceed the " +
            "budget of 3; land a ruling before adding another",
          ]);
      });
    });
  });

  describe("GOVERNED_SOURCE", () => {
    it("governs Rust harness sources and checks their citations", () => {
      for (
        const path of [
          "loop/src/labels.rs",
          "sandbox/src/cfc.rs",
          "fabric/src/events.rs",
          "audit/src/replay.rs",
          "cf-harness/tests/fabric/peer.rs",
        ]
      ) {
        for (const patterns of [GOVERNED_SOURCE, CITATION_SOURCE]) {
          expect(patterns.some((p) => p.test(`runtime/core/harness/${path}`)))
            .toBe(true);
        }
      }
    });

    it("names only patterns that each govern a file the repository tracks", async () => {
      // A pattern that matches no file governs no file, so the check passes
      // without examining the files it was written for. This happens when a
      // directory the pattern names is moved.

      const { stdout } = await new Deno.Command("git", {
        args: ["ls-files", "-z"],
        cwd: new URL("..", import.meta.url),
        stdout: "piped",
      }).output();
      const tracked = new TextDecoder().decode(stdout).split("\0");
      const idle = GOVERNED_SOURCE.filter((pattern) =>
        !tracked.some((path) => pattern.test(path))
      ).map(String);
      expect(idle).toEqual([]);
    });
  });

  it("checks Rust decision headers, citations and pending markers over the governed sources", async () => {
    const decision = "runtime/core/kernel/src/decisions/mod.rs";
    const harness = "runtime/core/harness/loop/src/labels.rs";
    const browsing = "runtime/agent-browsing/src/browsing/actions.ts";
    const caller = "runtime/core/exec/src/lib.rs";
    const gathered = await gatherInput(
      [decision, harness, caller, browsing, "README.md"],
      (path) =>
        Promise.resolve(path === SNAPSHOT_PATH ? JSON.stringify(snapshot) : ""),
    );
    const paths = (files: readonly SourceFile[]) =>
      files.map((file) => file.path);
    expect(paths(gathered.rustDecisionFiles)).toEqual([decision]);
    expect(paths(gathered.citationFiles)).toEqual([decision, harness]);
    expect(paths(gathered.markerFiles)).toEqual([
      decision,
      harness,
      caller,
      browsing,
    ]);
    expect(report(gathered).code).toBe(0);
    expect(
      report({
        ...gathered,
        rustDecisionFiles: [{ path: decision, text: "pub fn atom_le() {}" }],
      }).code,
    ).toBe(1);
  });
  describe("show()", () => {
    const recorder = () => {
      const lines: [string, unknown][] = [];
      return {
        lines,
        sink: {
          log: (text: unknown) => lines.push(["log", text]),
          error: (text: unknown) => lines.push(["error", text]),
        },
      };
    };

    it("writes a passing report to standard output and returns 0", () => {
      const { lines, sink } = recorder();
      expect(show({ text: "fine", code: 0 }, sink)).toBe(0);
      expect(lines).toEqual([["log", "fine"]]);
    });

    it("writes a failing report to standard error and returns its code", () => {
      const { lines, sink } = recorder();
      expect(show({ text: "broken", code: 1 }, sink)).toBe(1);
      expect(lines).toEqual([["error", "broken"]]);
    });
  });

  describe("the script", () => {
    it("prints the report on the checkout it sits in, with the task's permissions, and exits with its code", async () => {
      const root = fromFileUrl(new URL("..", import.meta.url));
      const expected = report(await readInput(root));
      const output = await runDenoCommandWithTemporaryLock({
        root,
        args: (lockPath) => [
          "run",
          "--config",
          join(root, "deno.jsonc"),
          "--lock",
          lockPath,
          "--allow-read",
          "--allow-env",
          "--allow-run=git",
          join(root, "tasks/check-cfc-correspondence.ts"),
        ],
      });
      const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
      const shown = `${expected.text}\n`;
      expect(output.code).toBe(expected.code);
      expect([decode(output.stdout), decode(output.stderr)]).toEqual(
        expected.code === 0 ? [shown, ""] : ["", shown],
      );
    });
  });
});
