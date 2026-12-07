import type { JSONSchema } from "@commonfabric/api";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import type { CfcLabelView, IFCLabel } from "@commonfabric/runner/cfc";
import { isObjectOrArray } from "@commonfabric/js-values/types";
import type { HarnessToolDescriptor } from "../contracts/tool-descriptor.ts";
import type { HarnessToolDefinition } from "./types.ts";
import {
  classifyPathResolutionError,
  createStructuredFileToolErrorOutput,
  type StructuredFileToolErrorOutput,
  structuredFileToolErrorOutputSchema,
} from "./file-errors.ts";
import {
  isResolvedPathInsideArtifactRoot,
  RESERVED_ARTIFACT_PATH_DETAIL,
} from "./reserved-artifacts.ts";
import {
  createSandboxStepErrorOutput,
  releasedExitStatus,
} from "./sandbox-exit-status.ts";

export type WriteFileMode = "replace" | "append";

export interface WriteFileToolInput {
  path: string;
  content: string;
  mode?: WriteFileMode;
  createParents?: boolean;
  // Trusted harness/test plumbing for invocation input labels. This is omitted
  // from the public tool schema so model-authored tool calls do not mint labels.
  cfcInputLabels?: CfcLabelView;
}

export interface WriteFileToolSuccessOutput {
  outputId: string;
  path: string;
  mode: WriteFileMode;

  /**
   * The confidentiality of the write's success, which the run's model
   * context takes on with it.
   */
  outcomeLabel?: IFCLabel;
}

export type WriteFileToolOutput =
  | WriteFileToolSuccessOutput
  | StructuredFileToolErrorOutput;

export const WRITE_FILE_MODES: readonly WriteFileMode[] = [
  "replace",
  "append",
];

export const isWriteFileToolSuccessOutput = (
  output: unknown,
): output is WriteFileToolSuccessOutput =>
  isObjectOrArray(output) &&
  "outputId" in output &&
  typeof output.outputId === "string" &&
  "mode" in output &&
  WRITE_FILE_MODES.some((mode) => mode === output.mode);

export const writeFileToolDescriptor: HarnessToolDescriptor = {
  toolId: "write_file",
  title: "Write File",
  description:
    "Write or append file content inside the target VM through a structured file-write path.",
  effectClass: "write",
  inputSchema: {
    type: "object",
    properties: {
      path: { type: "string" },
      content: { type: "string" },
      mode: { type: "string", enum: [...WRITE_FILE_MODES] },
      createParents: {
        type: "boolean",
        description:
          "Create missing parent directories before writing. Set true when saving a new file whose parent directory may not exist.",
      },
    },
    required: ["path", "content"],
    additionalProperties: false,
  } satisfies JSONSchema,
  outputSchema: {
    oneOf: [{
      type: "object",
      properties: {
        outputId: { type: "string" },
        path: { type: "string" },
        mode: { type: "string", enum: [...WRITE_FILE_MODES] },
        outcomeLabel: { type: "object" },
      },
      required: ["outputId", "path", "mode"],
      additionalProperties: false,
    }, structuredFileToolErrorOutputSchema],
  } satisfies JSONSchema,
  tags: ["file", "write", "vm"],
};

export const writeFileTool: HarnessToolDefinition<
  WriteFileToolInput,
  WriteFileToolOutput
> = {
  descriptor: writeFileToolDescriptor,
  async invoke(context, input) {
    let resolvedPath: string;
    try {
      resolvedPath = context.resolvePath(input.path);
    } catch (error) {
      return createStructuredFileToolErrorOutput(context, "write_file", {
        path: input.path,
        code: classifyPathResolutionError(error),
        detail: describeFailure(error),
      });
    }
    if (await isResolvedPathInsideArtifactRoot(context, resolvedPath)) {
      return createStructuredFileToolErrorOutput(context, "write_file", {
        path: resolvedPath,
        code: "permission_denied",
        detail: RESERVED_ARTIFACT_PATH_DETAIL,
      });
    }
    const mode = input.mode ?? "replace";
    const outputId = context.nextOutputId("write_file");
    const command = [
      "set -eu",
      'path="$1"',
      'mode="$2"',
      'create_parents="$3"',
      'parent="$(dirname "$path")"',
      'if [ "$create_parents" = "true" ]; then',
      '  mkdir -p "$parent"',
      'elif [ ! -d "$parent" ]; then',
      '  echo "file not found: parent directory $parent" >&2',
      "  exit 10",
      "fi",
      'if [ -e "$path" ] && [ ! -f "$path" ]; then',
      '  echo "not a file: $path" >&2',
      "  exit 11",
      "fi",
      'case "$mode" in',
      "  replace)",
      '    cat > "$path"',
      "    ;;",
      "  append)",
      '    cat >> "$path"',
      "    ;;",
      "  *)",
      '    echo "unsupported write mode: $mode" >&2',
      "    exit 12",
      "    ;;",
      "esac",
    ].join("\n");
    const args = [resolvedPath, mode, String(input.createParents ?? false)];
    const result = await context.sandbox.runShell({
      command,
      args,
      cwd: context.currentDir,
      stdin: input.content,
      cfcInvocationContext: await context.createCfcInvocationContext({
        toolId: "write_file",
        toolOutputId: outputId,
        operation: "shell",
        cwd: context.currentDir,
        command,
        args,
        stdin: input.content,
        ...(input.cfcInputLabels !== undefined
          ? { cfcInputLabels: input.cfcInputLabels }
          : {}),
        // write_file is a CFC sink: both the selected destination/mode args and
        // the bytes written on stdin are model-authored invocation inputs.
        cfcInputLabelPaths: [["args"], ["stdin"]],
      }),
    });
    const status = releasedExitStatus(context, result);
    if (status === undefined || status.exitCode !== 0) {
      return createSandboxStepErrorOutput(context, "write_file", {
        outputId,
        path: resolvedPath,
        result,
        status,
        outcomeLabel: status?.label,
      });
    }
    return {
      outputId,
      path: resolvedPath,
      mode,
      ...(status.label !== undefined ? { outcomeLabel: status.label } : {}),
    };
  },
};
