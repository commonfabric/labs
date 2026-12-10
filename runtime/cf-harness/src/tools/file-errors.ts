import type { JSONSchema } from "@commonfabric/api";
import type { CfcSandboxResult, IFCLabel } from "@commonfabric/runner/cfc";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectOrArray } from "@commonfabric/js-values/types";
import type { HarnessToolContext } from "./types.ts";

export const STRUCTURED_FILE_TOOL_ERROR_CODES = [
  "file_not_found",
  "edit_conflict",
  "not_a_file",
  "permission_denied",
  "path_outside_workspace",
  "withheld",
  "unknown",
] as const;

export type StructuredFileToolErrorCode =
  typeof STRUCTURED_FILE_TOOL_ERROR_CODES[number];

export interface StructuredFileToolError {
  type: "cf-harness.structured-file-tool-error";
  code: StructuredFileToolErrorCode;
  message: string;
  path: string;
  detail?: string;
  exitCode?: number;
}

/**
 * What a tool result says about a sandboxed outcome it reveals, for the
 * prompt loop and never for the model.
 */
export interface SandboxedOutcome {
  /**
   * The confidentiality of the outcome, which the run's model context takes
   * on with it.
   */
  outcomeLabel?: IFCLabel;

  /**
   * Present where the outcome was released with no CFC result behind it,
   * which only a run that does not require mediation allows.
   */
  rawOutcome?: true;
}

/** `label` and `raw` as the fields of a {@link SandboxedOutcome}. */
export const sandboxedOutcome = (
  label: IFCLabel | undefined,
  raw: boolean,
): SandboxedOutcome => ({
  ...(label !== undefined ? { outcomeLabel: label } : {}),
  ...(raw ? { rawOutcome: true } : {}),
});

export interface StructuredFileToolErrorOutput extends SandboxedOutcome {
  outputId: string;
  path: string;
  ok: false;
  error: StructuredFileToolError;

  /** The sandbox's own result behind a withheld outcome, for a reader of the run. */
  cfcResult?: CfcSandboxResult;
}

export const structuredFileToolErrorSchema = {
  type: "object",
  properties: {
    type: {
      type: "string",
      const: "cf-harness.structured-file-tool-error",
    },
    code: {
      type: "string",
      enum: [...STRUCTURED_FILE_TOOL_ERROR_CODES],
    },
    message: { type: "string" },
    path: { type: "string" },
    detail: { type: "string" },
    exitCode: { type: "integer" },
  },
  required: ["type", "code", "message", "path"],
  additionalProperties: false,
} satisfies JSONSchema;

export const structuredFileToolErrorOutputSchema = {
  type: "object",
  properties: {
    outputId: { type: "string" },
    path: { type: "string" },
    ok: { type: "boolean", const: false },
    error: structuredFileToolErrorSchema,
    outcomeLabel: { type: "object" },
    rawOutcome: { type: "boolean", const: true },
    cfcResult: { type: "object" },
  },
  required: ["outputId", "path", "ok", "error"],
  additionalProperties: false,
} satisfies JSONSchema;

export const isStructuredFileToolErrorOutput = (
  output: unknown,
): output is StructuredFileToolErrorOutput =>
  isObjectOrArray(output) &&
  "ok" in output &&
  output.ok === false &&
  "error" in output &&
  isObjectOrArray(output.error) &&
  "type" in output.error &&
  output.error.type === "cf-harness.structured-file-tool-error";

const messageForFileToolError = (
  code: StructuredFileToolErrorCode,
  path: string,
  detail?: string,
): string => {
  switch (code) {
    case "file_not_found":
      return `file not found: ${path}`;
    case "edit_conflict":
      return detail !== undefined && detail !== ""
        ? `edit conflict for ${path}: ${detail}`
        : `edit conflict for ${path}`;
    case "not_a_file":
      return `not a file: ${path}`;
    case "permission_denied":
      return `permission denied: ${path}`;
    case "path_outside_workspace":
      return `path outside workspace: ${path}`;
    case "withheld":
      return `outcome withheld for ${path}`;
    case "unknown":
      return detail !== undefined && detail !== ""
        ? `file tool failed for ${path}: ${detail}`
        : `file tool failed for ${path}`;
  }
};

export const createStructuredFileToolErrorOutput = (
  context: HarnessToolContext,
  toolId: "read_file" | "view_image" | "write_file" | "edit_file",
  options: {
    outputId?: string;
    path: string;
    code: StructuredFileToolErrorCode;
    detail?: string;
    exitCode?: number;
    outcome?: SandboxedOutcome;
    cfcResult?: CfcSandboxResult;
  },
): StructuredFileToolErrorOutput => ({
  outputId: options.outputId ?? context.nextOutputId(toolId),
  path: options.path,
  ok: false,
  error: {
    type: "cf-harness.structured-file-tool-error",
    code: options.code,
    message: messageForFileToolError(
      options.code,
      options.path,
      options.detail,
    ),
    path: options.path,
    ...(options.detail !== undefined && options.detail !== ""
      ? { detail: options.detail }
      : {}),
    ...(options.exitCode !== undefined ? { exitCode: options.exitCode } : {}),
  },
  ...options.outcome,
  ...(options.cfcResult !== undefined ? { cfcResult: options.cfcResult } : {}),
});

export const detailFromShellFailure = (
  result: { stdout: string; stderr: string; exitCode: number | null },
): string =>
  result.stderr.trim() || result.stdout.trim() ||
  (result.exitCode === null
    ? "shell ended without an exit status"
    : `shell exited with code ${result.exitCode}`);

export const classifyFileToolShellFailure = (
  result: { stdout: string; stderr: string; exitCode: number | null },
): StructuredFileToolErrorCode => {
  const combined = `${result.stderr}\n${result.stdout}`.toLowerCase();
  if (
    result.exitCode === 10 ||
    combined.includes("file not found") ||
    combined.includes("no such file or directory")
  ) {
    return "file_not_found";
  }
  if (
    result.exitCode === 11 ||
    combined.includes("not a file") ||
    combined.includes("is a directory") ||
    combined.includes("not a directory")
  ) {
    return "not_a_file";
  }
  if (result.exitCode === 13 || combined.includes("permission denied")) {
    return "permission_denied";
  }
  return "unknown";
};

export const classifyPathResolutionError = (
  error: unknown,
): StructuredFileToolErrorCode => {
  const message = describeFailure(error);
  return message.toLowerCase().includes("path escapes workspace root")
    ? "path_outside_workspace"
    : "unknown";
};

/**
 * The error code for a failure to find or read a file on the host: `notFound`
 * for a path that does not exist, `permission_denied` for one this process may
 * not read, and `unknown` for anything else.
 */
export const fileSystemErrorCode = <NotFound extends string>(
  error: unknown,
  notFound: NotFound,
): NotFound | "permission_denied" | "unknown" =>
  error instanceof Deno.errors.NotFound
    ? notFound
    : error instanceof Deno.errors.PermissionDenied
    ? "permission_denied"
    : "unknown";
