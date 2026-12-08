import type { IFCLabel } from "@commonfabric/runner/cfc";
import type { SandboxCommandResult } from "../../src/sandbox/types.ts";

/**
 * A sandboxed command's result with a CFC result. Where `released`, the
 * sandbox observes the output and the exit status under `label`, or a stream
 * under its own label where one is given; otherwise it withholds all three,
 * as opaque under the same labels. `stdoutReleased` withholds the output
 * alone, and `stdoutTruncated` releases only part of it. A `null` exit code
 * is a command that ended without one, as a killed command does.
 */
export const mediatedResult = (
  exitCode: number | null,
  options: {
    label?: IFCLabel;
    stdout?: string;
    stdoutLabel?: IFCLabel;
    stderr?: string;
    stderrLabel?: IFCLabel;
    released?: boolean;
    stdoutReleased?: boolean;
    stdoutTruncated?: boolean;
  } = {},
): SandboxCommandResult => {
  const {
    label = {},
    stdout = "",
    stdoutLabel = label,
    stderr = "",
    stderrLabel = label,
    released = true,
    stdoutReleased = released,
    stdoutTruncated = false,
  } = options;
  const stream = (
    channel: "stdout" | "stderr",
    text: string,
    streamLabel: IFCLabel,
  ) =>
    (channel === "stdout" ? stdoutReleased : released)
      ? {
        channel,
        policy: "observed" as const,
        label: streamLabel,
        segments: text === "" ? [] : [{ text, label: streamLabel }],
      }
      : { channel, policy: "opaque" as const, label: streamLabel };
  return {
    stdout,
    stderr,
    exitCode: exitCode ?? 137,
    cfcResult: {
      version: 1,
      stdout: {
        ...stream("stdout", stdout, stdoutLabel),
        ...(stdoutTruncated ? { truncated: true } : {}),
      },
      stderr: stream("stderr", stderr, stderrLabel),
      exitCode: released
        ? { policy: "observed", label, value: exitCode }
        : { policy: "opaque", label },
    },
  };
};
