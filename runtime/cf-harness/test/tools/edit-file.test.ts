import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type EditFileTextEdit,
  editFileTool,
  type EditFileToolOutput,
  type EditFileToolSuccessOutput,
  isEditFileToolSuccessOutput,
} from "../../src/tools/edit-file.ts";
import type { StructuredFileToolErrorOutput } from "../../src/tools/file-errors.ts";
import type { SandboxCommandResult } from "../../src/sandbox/types.ts";
import { WITHHELD_EXIT_STATUS_DETAIL } from "../../src/tools/sandbox-exit-status.ts";
import { mediatedResult } from "../support/mediated-result.ts";
import {
  createToolsSmallContext,
  ScriptedSandbox,
} from "../support/tools-small-context.ts";

const ok = (stdout: string) => ({ stdout, stderr: "", exitCode: 0 });

const sha256 = async (text: string): Promise<string> => {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(text),
  );
  return `sha256:${
    [...new Uint8Array(digest)].map((byte) =>
      byte.toString(16).padStart(2, "0")
    ).join("")
  }`;
};

const runEdit = async (
  results: SandboxCommandResult[],
  edits: EditFileTextEdit[],
  options: { path?: string; artifactRootHostPath?: string } = {},
): Promise<{ output: EditFileToolOutput; sandbox: ScriptedSandbox }> => {
  const sandbox = new ScriptedSandbox(results);
  const output = await editFileTool.invoke(
    createToolsSmallContext({
      sandbox,
      artifactRootHostPath: options.artifactRootHostPath,
    }),
    { path: options.path ?? "notes.txt", edits },
  );
  return { output, sandbox };
};

/** Runs an edit whose read, write, and verification all succeed. */
const successfulEdit = async (
  oldContent: string,
  newContent: string,
  edits: EditFileTextEdit[],
): Promise<EditFileToolSuccessOutput> => {
  const { output } = await runEdit(
    [ok(oldContent), ok(""), ok(newContent)],
    edits,
  );
  if (!isEditFileToolSuccessOutput(output)) {
    throw new Error(
      `expected a successful edit, got ${JSON.stringify(output)}`,
    );
  }
  return output;
};

const expectFileError = (
  output: EditFileToolOutput,
): StructuredFileToolErrorOutput["error"] => {
  if (isEditFileToolSuccessOutput(output)) {
    throw new Error("expected an edit_file error output");
  }
  return output.error;
};

describe("edit-file", () => {
  describe("edit validation", () => {
    const conflictFor = async (
      content: string,
      edits: EditFileTextEdit[],
    ) => {
      const { output, sandbox } = await runEdit([ok(content)], edits);
      // A rejected edit never reaches the write.
      expect(sandbox.shellRequests).toHaveLength(1);
      const error = expectFileError(output);
      expect(error.code).toBe("edit_conflict");
      return error.detail;
    };

    it("returns an edit conflict when the edit list is empty", async () => {
      expect(await conflictFor("a\n", [])).toBe(
        "edit_file edits must include at least one edit",
      );
    });

    it("returns an edit conflict naming the edit whose oldText is empty", async () => {
      expect(
        await conflictFor("a\n", [
          { oldText: "a", newText: "b" },
          { oldText: "", newText: "c" },
        ]),
      ).toBe("edit 2 oldText must be non-empty");
    });

    it("returns an edit conflict when expectedReplacements is not a positive integer", async () => {
      for (const expectedReplacements of [0, -1, 1.5]) {
        expect(
          await conflictFor("a a\n", [{
            oldText: "a",
            newText: "b",
            replaceAll: true,
            expectedReplacements,
          }]),
        ).toBe("edit 1 expectedReplacements must be a positive integer");
      }
    });

    it("returns an edit conflict when expectedReplacements above one comes without replaceAll", async () => {
      expect(
        await conflictFor("a a\n", [{
          oldText: "a",
          newText: "b",
          expectedReplacements: 2,
        }]),
      ).toBe(
        "edit 1 expectedReplacements greater than 1 requires replaceAll=true",
      );
    });

    it("returns an edit conflict when the match count differs from expectedReplacements", async () => {
      expect(
        await conflictFor("a a a\n", [{
          oldText: "a",
          newText: "b",
          replaceAll: true,
          expectedReplacements: 2,
        }]),
      ).toBe("edit 1 expected 2 replacement(s) but found 3");
    });

    it("returns an edit conflict when oldText is absent", async () => {
      expect(await conflictFor("a\n", [{ oldText: "z", newText: "y" }])).toBe(
        "edit 1 oldText was not found",
      );
    });

    it("returns one replacement when expectedReplacements is one and oldText matches once", async () => {
      const output = await successfulEdit("a b\n", "x b\n", [{
        oldText: "a",
        newText: "x",
        expectedReplacements: 1,
      }]);
      expect(output.replacements).toBe(1);
    });
  });

  describe("diff", () => {
    it("returns an empty diff when the edit leaves the content unchanged", async () => {
      const output = await successfulEdit("same\n", "same\n", [{
        oldText: "same",
        newText: "same",
      }]);
      expect(output.diff).toBe("");
      expect(output.newDigest).toBe(output.oldDigest);
    });

    it("returns a diff that deletes every line when the edit empties the file", async () => {
      const output = await successfulEdit("gone\n", "", [{
        oldText: "gone\n",
        newText: "",
      }]);
      expect(output.diff).toBe(
        "--- /workspace/notes.txt\n+++ /workspace/notes.txt\n@@ -1,1 +0,0 @@\n-gone\n",
      );
      expect(output.newSizeBytes).toBe(0);
    });

    it("returns one hunk for edits whose context overlaps and separate hunks for edits that do not", async () => {
      const lines = Array.from({ length: 20 }, (_, index) => `line ${index}`);
      const before = `${lines.join("\n")}\n`;
      const near = await successfulEdit(
        before,
        before.replace("line 5\n", "five\n").replace("line 9\n", "nine\n"),
        [{ oldText: "line 5\n", newText: "five\n" }, {
          oldText: "line 9\n",
          newText: "nine\n",
        }],
      );
      expect(near.diff.match(/^@@/gm)).toHaveLength(1);
      expect(near.diff).toContain("@@ -3,11 +3,11 @@");
      expect(near.diff).toContain(" line 7\n");

      const far = await successfulEdit(
        before,
        before.replace("line 2\n", "two\n").replace("line 17\n", "seventeen\n"),
        [{ oldText: "line 2\n", newText: "two\n" }, {
          oldText: "line 17\n",
          newText: "seventeen\n",
        }],
      );
      expect(far.diff.match(/^@@/gm)).toHaveLength(2);
    });
  });

  describe("path checks", () => {
    it("returns path_outside_workspace without running a command for a path that escapes the workspace", async () => {
      const { output, sandbox } = await runEdit([], [{
        oldText: "a",
        newText: "b",
      }], { path: "../etc/passwd" });
      expect(sandbox.shellRequests).toHaveLength(0);
      expect(expectFileError(output)).toMatchObject({
        code: "path_outside_workspace",
        path: "../etc/passwd",
      });
    });

    it("returns permission_denied without running a command for a path inside the artifact root", async () => {
      const { output, sandbox } = await runEdit([], [{
        oldText: "a",
        newText: "b",
      }], {
        path: "artifacts/run.json",
        artifactRootHostPath: "/tmp/cf-harness-workspace/artifacts",
      });
      expect(sandbox.shellRequests).toHaveLength(0);
      expect(expectFileError(output)).toMatchObject({
        code: "permission_denied",
        path: "/workspace/artifacts/run.json",
      });
    });
  });

  describe("write and verification failures", () => {
    it("returns the classified read failure with its exit code, without writing", async () => {
      const { output, sandbox } = await runEdit(
        [{
          stdout: "",
          stderr: "not a file: /workspace/notes.txt",
          exitCode: 11,
        }],
        [{ oldText: "a", newText: "b" }],
      );
      expect(sandbox.shellRequests).toHaveLength(1);
      expect(expectFileError(output)).toMatchObject({
        code: "not_a_file",
        detail: "not a file: /workspace/notes.txt",
        exitCode: 11,
      });
    });

    it("returns the classified write failure with its exit code", async () => {
      const { output, sandbox } = await runEdit(
        [ok("a\n"), { stdout: "", stderr: "Permission denied", exitCode: 1 }],
        [{ oldText: "a", newText: "b" }],
      );
      expect(sandbox.shellRequests).toHaveLength(2);
      expect(sandbox.shellRequests[1]?.stdin).toBe("b\n");
      expect(expectFileError(output)).toMatchObject({
        code: "permission_denied",
        detail: "Permission denied",
        exitCode: 1,
      });
    });

    it("returns the classified verification read failure with its exit code", async () => {
      const { output } = await runEdit(
        [
          ok("a\n"),
          ok(""),
          { stdout: "", stderr: "file not found: x", exitCode: 10 },
        ],
        [{ oldText: "a", newText: "b" }],
      );
      expect(expectFileError(output)).toMatchObject({
        code: "file_not_found",
        exitCode: 10,
      });
    });

    it("returns an edit conflict naming both digests when the file reads back different from what was written", async () => {
      const { output } = await runEdit(
        [ok("a\n"), ok(""), ok("someone else\n")],
        [{ oldText: "a", newText: "b" }],
      );
      expect(expectFileError(output)).toMatchObject({
        code: "edit_conflict",
        detail: `post-write verification failed: expected ${await sha256(
          "b\n",
        )} but observed ${await sha256("someone else\n")}`,
      });
    });
  });

  describe("exit status", () => {
    const edit = [{ oldText: "a", newText: "b" }];
    const READ = { confidentiality: ["read-secret"] };
    const WRITE = { confidentiality: ["write-secret"] };
    const VERIFY = { confidentiality: ["verify-secret"] };
    const read = (label = READ) => mediatedResult(0, { label, stdout: "a\n" });
    const written = (label = WRITE) => mediatedResult(0, { label });
    const verified = (label = VERIFY) =>
      mediatedResult(0, { label, stdout: "b\n" });

    it("withholds the outcome at the first step whose exit status the sandbox did not release, running no later step", async () => {
      const unreleased = mediatedResult(0, { stdout: "a\n", released: false });
      for (
        const [results, detail] of [
          [[unreleased], WITHHELD_EXIT_STATUS_DETAIL],
          [
            [read(), unreleased],
            "The sandbox did not release whether the edit was written.",
          ],
          [
            [read(), written(), unreleased],
            "The edit was written; the sandbox did not release whether reading it back succeeded.",
          ],
        ] as const
      ) {
        const { output, sandbox } = await runEdit([...results], edit);
        expect(expectFileError(output)).toMatchObject({
          code: "withheld",
          detail,
        });
        expect(sandbox.shellRequests).toHaveLength(results.length);
      }
    });

    it("reports a failed read whose output the sandbox did not release", async () => {
      const { output } = await runEdit([
        mediatedResult(10, {
          label: READ,
          stderr: "file not found: /workspace/notes.txt",
          stdoutReleased: false,
        }),
      ], edit);

      expect(output).toMatchObject({
        error: { code: "file_not_found", exitCode: 10 },
        outcomeLabel: READ,
      });
    });

    it("withholds the outcome where the sandbox did not release what a read printed, running no later step", async () => {
      const unprinted = (text: string) =>
        mediatedResult(0, { stdout: text, stdoutReleased: false });
      for (
        const [results, steps] of [
          [[unprinted("a\n")], 1],
          [[read(), written(), unprinted("b\n")], 3],
        ] as const
      ) {
        const { output, sandbox } = await runEdit([...results], edit);
        expect(output).toMatchObject({ error: { code: "withheld" } });
        expect(JSON.stringify(output)).not.toContain("sha256:");
        expect(sandbox.shellRequests).toHaveLength(steps);
      }
    });

    it("fails, under the read's label, where the sandbox released only the start of a read, running no later step", async () => {
      for (
        const [results, detail] of [
          [
            [mediatedResult(0, {
              label: READ,
              stdout: "a\n",
              stdoutTruncated: true,
            })],
            "The sandbox released only part of the file.",
          ],
          [
            [
              read(),
              written(),
              mediatedResult(0, {
                label: VERIFY,
                stdout: "b\n",
                stdoutTruncated: true,
              }),
            ],
            "The edit was written; the sandbox released only part of the file to verify it.",
          ],
        ] as const
      ) {
        const { output, sandbox } = await runEdit([...results], edit);
        expect(output).toMatchObject({ error: { code: "unknown", detail } });
        expect(output).toHaveProperty("outcomeLabel.confidentiality");
        expect(sandbox.shellRequests).toHaveLength(results.length);
      }
    });

    it("reports a step the sandbox saw end without an exit status as a failure", async () => {
      const { output } = await runEdit([
        read(),
        mediatedResult(null, { label: WRITE }),
      ], edit);

      expect(output).toMatchObject({
        error: {
          code: "unknown",
          detail: "shell ended without an exit status",
        },
        outcomeLabel: { confidentiality: ["read-secret", "write-secret"] },
      });
    });

    it("labels a success with every step's exit status and what the reads printed", async () => {
      const printed = { confidentiality: ["printed-secret"] };
      const { output } = await runEdit([
        mediatedResult(0, { label: READ, stdout: "a\n", stdoutLabel: printed }),
        written(),
        verified(),
      ], edit);
      if (!isEditFileToolSuccessOutput(output)) {
        throw new Error(`expected a successful edit, got ${output.error.code}`);
      }

      expect(output.outcomeLabel?.confidentiality).toEqual([
        "read-secret",
        "printed-secret",
        "write-secret",
        "verify-secret",
      ]);
    });

    it("labels a failure with the exit statuses of the steps that ran, and no later one", async () => {
      const { output } = await runEdit([
        read(),
        mediatedResult(13, { label: WRITE, stderr: "Permission denied" }),
        verified(),
      ], edit);

      expect(output).toMatchObject({
        error: { code: "permission_denied", exitCode: 13 },
        outcomeLabel: { confidentiality: ["read-secret", "write-secret"] },
      });
    });

    it("labels an edit conflict with the content it depends on", async () => {
      const CONTENT = { confidentiality: ["content-secret"] };
      const contentRead = (text: string) =>
        mediatedResult(0, { stdout: text, stdoutLabel: CONTENT });

      const missing = await runEdit([contentRead("z\n")], edit);
      expect(missing.output).toMatchObject({
        error: { code: "edit_conflict" },
        outcomeLabel: CONTENT,
      });

      const overwritten = await runEdit(
        [read(), written(), contentRead("someone else\n")],
        edit,
      );
      expect(overwritten.output).toMatchObject({
        error: { code: "edit_conflict" },
        outcomeLabel: {
          confidentiality: [
            "read-secret",
            "write-secret",
            "content-secret",
          ],
        },
      });
    });
  });
});
