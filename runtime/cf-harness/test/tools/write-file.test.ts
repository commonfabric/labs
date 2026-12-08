import { expect } from "@std/expect";

import type { CfcEnforcementMode } from "@commonfabric/runner/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import type { SandboxCommandResult } from "../../src/sandbox/types.ts";
import { WITHHELD_EXIT_STATUS_DETAIL } from "../../src/tools/sandbox-exit-status.ts";
import { writeFileTool } from "../../src/tools/write-file.ts";
import { mediatedResult } from "../support/mediated-result.ts";
import {
  createToolsSmallContext,
  ScriptedSandbox,
} from "../support/tools-small-context.ts";

const SECRET = { confidentiality: ["secret"] };

const write = (
  result: SandboxCommandResult,
  run: {
    cfcEnforcementMode?: CfcEnforcementMode;
    cfcReadMaxConfidentiality?: string[];
  } = {},
) =>
  writeFileTool.invoke(
    {
      ...createToolsSmallContext({ sandbox: new ScriptedSandbox([result]) }),
      ...run,
    },
    { path: "notes.txt", content: "hello\n" },
  );

const WITHHELD = {
  outputId: "run-1:write_file:1",
  path: "/workspace/notes.txt",
  ok: false,
  error: {
    type: "cf-harness.structured-file-tool-error",
    code: "withheld",
    message: "outcome withheld for /workspace/notes.txt",
    path: "/workspace/notes.txt",
    detail: WITHHELD_EXIT_STATUS_DETAIL,
  },
};

describe("write-file", () => {
  describe("exit status", () => {
    it("returns success carrying the label under which the sandbox released it", async () => {
      expect(await write(mediatedResult(0, { label: SECRET }))).toEqual({
        outputId: "run-1:write_file:1",
        path: "/workspace/notes.txt",
        mode: "replace",
        outcomeLabel: SECRET,
      });
      expect(await write(mediatedResult(0))).toEqual({
        outputId: "run-1:write_file:1",
        path: "/workspace/notes.txt",
        mode: "replace",
      });
    });

    it("returns a typed failure carrying the label of its exit status and error output", async () => {
      const output = await write(
        mediatedResult(11, {
          label: SECRET,
          stderr: "not a file: /workspace/notes.txt",
        }),
      );

      expect(output).toMatchObject({
        ok: false,
        error: {
          code: "not_a_file",
          detail: "not a file: /workspace/notes.txt",
          exitCode: 11,
        },
        outcomeLabel: SECRET,
      });
    });

    it("releases a failure without its error output where the error output's label does not fit the read ceiling", async () => {
      const OWNER = { confidentiality: ["owner"] };
      const output = await write(
        mediatedResult(13, {
          label: OWNER,
          stderr: "Permission denied",
          stderrLabel: SECRET,
        }),
        { cfcReadMaxConfidentiality: ["owner"] },
      );

      expect(output).toMatchObject({
        error: { code: "permission_denied", exitCode: 13 },
        outcomeLabel: OWNER,
      });
      expect(JSON.stringify(output)).not.toContain("Permission denied");
    });

    it("withholds a success and a failure the sandbox did not release alike, keeping each raw outcome for the run's record", async () => {
      for (const exitCode of [0, 11]) {
        const result = mediatedResult(exitCode, {
          label: SECRET,
          stderr: exitCode === 0 ? "" : "not a file: /workspace/notes.txt",
          released: false,
        });
        const output = await write(result);

        expect(output).toMatchObject(WITHHELD);
        expect(output).toMatchObject({
          error: { exitCode },
          cfcResult: result.cfcResult,
        });
        expect(output).not.toHaveProperty("outcomeLabel");
      }
    });

    it("withholds an exit status whose label the run's read ceiling does not admit, and releases one it admits", async () => {
      const result = mediatedResult(0, { label: SECRET });

      expect(await write(result, { cfcReadMaxConfidentiality: ["other"] }))
        .toMatchObject(WITHHELD);
      expect(await write(result, { cfcReadMaxConfidentiality: ["secret"] }))
        .toMatchObject({ mode: "replace", outcomeLabel: SECRET });
    });

    it("withholds a raw exit status from an enforcing run, and returns it to a run that does not enforce", async () => {
      const failed = {
        stdout: "",
        stderr: "cat: /workspace/notes.txt: Permission denied",
        exitCode: 1,
      };

      for (
        const cfcEnforcementMode of [
          "enforce-explicit",
          "enforce-strict",
        ] as const
      ) {
        expect(await write(failed, { cfcEnforcementMode })).toMatchObject(
          WITHHELD,
        );
      }
      expect(await write(failed, { cfcReadMaxConfidentiality: ["secret"] }))
        .toMatchObject(WITHHELD);
      for (const cfcEnforcementMode of ["disabled", "observe"] as const) {
        expect(await write(failed, { cfcEnforcementMode })).toMatchObject({
          error: {
            code: "permission_denied",
            detail: "cat: /workspace/notes.txt: Permission denied",
            exitCode: 1,
          },
        });
      }
    });
  });
});
