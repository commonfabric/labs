import type { CfcStreamObservation, IFCLabel } from "@commonfabric/runner/cfc";
import { cfcObservationFitsBound } from "../cfc-observation-policy.ts";
import { mergeConfidentialityOnlyLabels } from "../contracts/cfc-model-context.ts";
import type { SandboxCommandResult } from "../sandbox/types.ts";
import type { HarnessToolContext } from "./types.ts";
import {
  classifyFileToolShellFailure,
  createStructuredFileToolErrorOutput,
  detailFromShellFailure,
  type SandboxedOutcome,
  type StructuredFileToolErrorOutput,
} from "./file-errors.ts";

/** How a sandboxed command ended, as far as the model may learn it. */
export interface ReleasedExitStatus {
  /** `null` where the command ended without one, as when it was killed. */
  exitCode: number | null;

  /** What the command printed, where the caller asked for it; else empty. */
  stdout: string;

  /** Whether the sandbox released only the start of `stdout`. */
  stdoutTruncated: boolean;

  /** The command's error output, empty where it is not released. */
  stderr: string;

  /**
   * The confidentiality of what is released. Absent where none of it is
   * confidential.
   */
  label?: IFCLabel;

  /** Whether the sandbox gave no CFC result, so all of this is raw. */
  raw: boolean;
}

/** The detail of a tool result that withholds a step's outcome. */
export const WITHHELD_EXIT_STATUS_DETAIL =
  "The sandbox did not release whether this step succeeded.";

/**
 * Whether `context`'s run shows the model only what a sandbox mediated: any
 * mode but `disabled` and `observe`, or a read ceiling.
 */
const sandboxMediationRequired = (
  context: HarnessToolContext,
): boolean =>
  context.cfcReadMaxConfidentiality !== undefined ||
  (context.cfcEnforcementMode !== "disabled" &&
    context.cfcEnforcementMode !== "observe");

type ObservedStream = Extract<CfcStreamObservation, { policy: "observed" }>;

/** `stream` where the sandbox released it, else `undefined`. */
const observedStream = (stream: CfcStreamObservation) =>
  stream.policy === "observed" ? stream : undefined;

/** The labels of `stream` and of each segment it is made of. */
const streamLabels = (
  stream: ObservedStream | undefined,
): Array<IFCLabel | undefined> => [
  stream?.label,
  ...(stream?.segments ?? []).map((segment) => segment.label),
];

const streamText = (stream: ObservedStream): string =>
  stream.segments.map((segment) => segment.text).join("");

/**
 * What the model may learn of how `result`'s command ended, or `undefined`
 * where it may learn nothing.
 *
 * Under a CFC result, the exit status is released only where the sandbox
 * observed it under a label the run's read ceiling and observation policy
 * admit. With `stdout`, for a step whose success the tool goes on to derive
 * something from what the command printed, a successful step's output must be
 * released on the same terms; the text is the output the sandbox released,
 * whole or truncated as `stdoutTruncated` says, and its labels join the exit
 * status's. Unless `stderr` is false, a failure's error output comes with it
 * where the sandbox observed that too and the joined label still fits. With no
 * CFC result, the raw status and output are released only to a run that does
 * not require mediation.
 */
export const releasedExitStatus = (
  context: HarnessToolContext,
  result: SandboxCommandResult,
  options: { stdout?: boolean; stderr?: boolean } = {},
): ReleasedExitStatus | undefined => {
  const { cfcResult } = result;
  if (cfcResult === undefined) {
    return sandboxMediationRequired(context) ? undefined : {
      exitCode: result.exitCode,
      stdout: options.stdout === true ? result.stdout : "",
      stdoutTruncated: false,
      stderr: result.stderr,
      raw: true,
    };
  }
  const { exitCode, stderr } = cfcResult;
  if (exitCode.policy !== "observed") return undefined;
  const printed = options.stdout === true && exitCode.value === 0;
  const stdout = printed ? observedStream(cfcResult.stdout) : undefined;
  if (printed && stdout === undefined) return undefined;
  const fits = (label: IFCLabel | undefined) =>
    cfcObservationFitsBound(
      label?.confidentiality ?? [],
      context.cfcReadMaxConfidentiality,
      context,
    );
  const label = mergeConfidentialityOnlyLabels([
    exitCode.label,
    ...streamLabels(stdout),
  ]);
  if (!fits(label)) {
    return undefined;
  }
  const failure = exitCode.value !== 0 && options.stderr !== false &&
      stderr.policy === "observed"
    ? stderr
    : undefined;
  const failureLabel = mergeConfidentialityOnlyLabels([
    label,
    ...streamLabels(failure),
  ]);
  const released = failure !== undefined && fits(failureLabel)
    ? { stderr: streamText(failure), label: failureLabel }
    : { stderr: "", label };
  return {
    exitCode: exitCode.value,
    stdout: stdout === undefined ? "" : streamText(stdout),
    stdoutTruncated: stdout?.truncated === true,
    stderr: released.stderr,
    ...(released.label !== undefined ? { label: released.label } : {}),
    raw: false,
  };
};

/**
 * The error output for the sandboxed step that produced `result` and failed
 * as `status` says, or that withholds the step's outcome where `status` is
 * `undefined`. `outcome` covers every outcome the error reveals, earlier
 * steps' included. A withheld error keeps the raw exit status and the
 * sandbox's CFC result for a reader of the run; the model never sees them.
 */
export const createSandboxStepErrorOutput = (
  context: HarnessToolContext,
  toolId: "write_file" | "edit_file",
  options: {
    outputId: string;
    path: string;
    result: SandboxCommandResult;
    status: ReleasedExitStatus | undefined;
    outcome: SandboxedOutcome;

    /** What the model is told where the step's outcome is withheld. */
    withheldDetail?: string;
  },
): StructuredFileToolErrorOutput => {
  const {
    result,
    status,
    withheldDetail = WITHHELD_EXIT_STATUS_DETAIL,
    ...rest
  } = options;
  if (status === undefined) {
    return createStructuredFileToolErrorOutput(context, toolId, {
      ...rest,
      code: "withheld",
      detail: withheldDetail,
      exitCode: result.exitCode,
      cfcResult: result.cfcResult,
    });
  }
  const { exitCode, stderr } = status;
  const failure = { exitCode, stderr, stdout: "" };
  return createStructuredFileToolErrorOutput(context, toolId, {
    ...rest,
    code: classifyFileToolShellFailure(failure),
    detail: detailFromShellFailure(failure),
    ...(exitCode !== null ? { exitCode } : {}),
  });
};
