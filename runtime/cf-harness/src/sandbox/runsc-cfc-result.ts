import {
  type CfcSandboxJsonValue,
  type CfcSandboxResult,
  type CfcStreamChannel,
  type IFCLabel,
  InvalidIfcLabelError,
  parseIfcLabel,
} from "@commonfabric/runner/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import type { SandboxCommandResult } from "./types.ts";

// The trusted CFC result runsc reports for a container, and how it becomes a
// `CfcSandboxResult`. The direct runsc driver reads it from a descriptor.
//
// WHAT IT REPORTS. runsc writes the final taint twice: `string`, the label's
// `cfc.Label.String`, and `xattrJSON`, its `cfc.MarshalXattr`, which holds
// `confidentiality` and `integrity` arrays and omits each when it is empty.
// For the empty label that is
//
//     {"string":"{conf: ⊤, integ: ∅}","xattrJSON":{}}
//
// Where the taint carries a label this harness can read, every channel is
// `observed` under that label, with the command's text and exit status. That
// is the sandbox's evidence, not a decision that the model may see it: the
// sandbox runtime can serve runs under different ceilings, so the run that
// observes the result decides, by fit against its own ceiling and observation
// policy (`disposeCfcSandboxResult`, CFC §18.3). The label is readable when
// ALL of these hold:
//
//   - `xattrJSON` is an object. The string alone is never readable.
//   - `xattrJSON` parses as a label (`parseIfcLabel`): `confidentiality` and
//     `integrity` and no other key, each an array of well-formed atoms or
//     clauses. `denied` when either is present and not an array, which is
//     what runsc's own `UnmarshalXattr` rejects; `opaque` for anything else
//     that does not parse, such as a key runsc does not write or one of
//     runsc's own atoms, which have no meaning to the runner.
//   - `string`, when present, agrees: it is not blank, and it is runsc's
//     spelling of the empty label exactly when the label is empty.
//
// A taint that fails these is withheld, since a withheld output is safe:
//
//   | `cfcTaint`                                        | verdict  |
//   | ------------------------------------------------- | -------- |
//   | `{}`                                              | denied   |
//   | `{string: ""}`, `{string: "{}"}`                  | opaque   |
//   | `{string: 5, xattrJSON: {}}`                      | denied   |
//   | `{string: "", xattrJSON: {}}` (or blank)          | opaque   |
//   | `{xattrJSON: {confidentiality: {}}}`              | denied   |
//   | `{xattrJSON: {confidentiality: null}}`            | denied   |
//   | `{xattrJSON: {conf: [], labels: {}}}`             | opaque   |
//   | `{xattrJSON: {extra: {inner: []}}}`               | opaque   |
//   | `{string: ..., xattrJSON: null}`                  | denied   |
//   | `{string: "x", xattrJSON: []}`                    | denied   |
//   | `{xattrJSON: {confidentiality: "secret"}}`        | denied   |
//   | `{string: "{conf: ⊤, integ: ∅}"}`                 | opaque   |
//   | `{string: "{conf: ⊤, integ: ∅}", xattrJSON: {}}`  | observed |
//   | `{string: S, xattrJSON: {confidentiality: [A]}}`  | observed |
//   | `{string: "{conf: ⊤, integ: ∅}",`                 | opaque   |
//   | ` xattrJSON: {confidentiality: [A]}}`             |          |
//
// where `A` is a well-formed atom and `S` any other spelling.
// `test/runsc-cfc-result.test.ts` holds the whole table.

const textEncoder = new TextEncoder();

export const byteLength = (text: string): number =>
  textEncoder.encode(text).length;

export interface RunscCfcLabelSidecar {
  string?: unknown;
  xattrJSON?: unknown;
}

export interface RunscCfcResultSidecar {
  version?: unknown;
  containerId?: unknown;
  sandboxId?: unknown;
  waitStatus?: unknown;
  cfcTaint?: unknown;
}

const observedStream = (
  channel: CfcStreamChannel,
  text: string,
  label: IFCLabel,
) => ({
  channel,
  policy: "observed" as const,
  label,
  segments: text.length === 0
    ? []
    : [{ text, label, offset: 0, byteLength: byteLength(text) }],
});

const opaqueStream = (channel: CfcStreamChannel, label: IFCLabel) => ({
  channel,
  policy: "opaque" as const,
  label,
});

export const deniedCfcResult = (
  code: string,
  message: string,
  details: Record<string, CfcSandboxJsonValue> = {},
): CfcSandboxResult => ({
  version: 1,
  stdout: {
    channel: "stdout",
    policy: "denied",
    label: {},
    reason: message,
  },
  stderr: {
    channel: "stderr",
    policy: "denied",
    label: {},
    reason: message,
  },
  exitCode: {
    policy: "denied",
    label: {},
    reason: message,
  },
  diagnostics: [{
    level: "error",
    code,
    message,
    details,
  }],
});

const runscTaintLabel = (taint: RunscCfcLabelSidecar): IFCLabel => {
  const xattr = isObjectNotArray(taint.xattrJSON) ? taint.xattrJSON : {};
  return {
    ...(Array.isArray(xattr.confidentiality)
      ? { confidentiality: xattr.confidentiality }
      : {}),
    ...(Array.isArray(xattr.integrity) ? { integrity: xattr.integrity } : {}),
  };
};

/** How runsc's `cfc.Label.String` spells the empty label. */
const RUNSC_EMPTY_LABEL_STRING = "{conf: ⊤, integ: ∅}";

/** The keys `cfc.MarshalXattr` writes. Each holds an array. */
const RUNSC_XATTR_LABEL_KEYS = ["confidentiality", "integrity"] as const;

/**
 * The label a well-formed `taint` carries, where this harness can read it:
 * `xattrJSON` parses as a label, and `string`, when present, is not blank and
 * spells the empty label exactly when that label is empty.
 */
const readableRunscLabel = (
  taint: RunscCfcLabelSidecar,
): IFCLabel | undefined => {
  let label: IFCLabel;
  try {
    label = parseIfcLabel(taint.xattrJSON);
  } catch (error) {
    if (error instanceof InvalidIfcLabelError) return undefined;
    throw error;
  }
  if (typeof taint.string !== "string") return label;
  const empty = !label.confidentiality?.length && !label.integrity?.length;
  return taint.string.trim() !== "" &&
      (taint.string === RUNSC_EMPTY_LABEL_STRING) === empty
    ? label
    : undefined;
};

/**
 * Whether the taint carries a representation this parser can read at all:
 * runsc always writes `string`, and `xattrJSON`, when present, is an object
 * whose `confidentiality` and `integrity`, when present, are arrays.
 * Anything else is a sidecar this code does not understand, and an
 * unreadable taint is denied rather than read as "nothing to withhold".
 */
const isWellFormedRunscTaint = (taint: RunscCfcLabelSidecar): boolean => {
  if (taint.string !== undefined && typeof taint.string !== "string") {
    return false;
  }
  if (taint.xattrJSON !== undefined) {
    const xattr = taint.xattrJSON;
    if (!isObjectNotArray(xattr)) {
      return false;
    }
    if (
      RUNSC_XATTR_LABEL_KEYS.some((key) =>
        Object.hasOwn(xattr, key) && !Array.isArray(xattr[key])
      )
    ) {
      return false;
    }
  }
  return taint.string !== undefined || taint.xattrJSON !== undefined;
};

export const cfcResultFromRunscSidecar = (
  parsed: RunscCfcResultSidecar,
  expectedContainerID: string,
  commandResult: SandboxCommandResult,
): CfcSandboxResult => {
  if (parsed.version !== 1) {
    return deniedCfcResult(
      "runsc_cfc_sidecar_version",
      "runsc CFC result sidecar has an unsupported version",
      { containerId: expectedContainerID },
    );
  }
  if (parsed.containerId !== expectedContainerID) {
    return deniedCfcResult(
      "runsc_cfc_sidecar_container_mismatch",
      "runsc CFC result sidecar did not match the container ID",
      {
        expectedContainerId: expectedContainerID,
        actualContainerId: typeof parsed.containerId === "string"
          ? parsed.containerId
          : "",
      },
    );
  }
  if (!isObjectNotArray(parsed.cfcTaint)) {
    return deniedCfcResult(
      "runsc_cfc_sidecar_missing_taint",
      "runsc CFC result sidecar did not include final CFC taint",
      { containerId: expectedContainerID },
    );
  }

  const cfcTaint = parsed.cfcTaint;
  if (!isWellFormedRunscTaint(cfcTaint)) {
    return deniedCfcResult(
      "runsc_cfc_sidecar_malformed_taint",
      "runsc CFC result sidecar carried a final taint this harness cannot read",
      { containerId: expectedContainerID },
    );
  }
  const details: Record<string, CfcSandboxJsonValue> = {
    containerId: expectedContainerID,
  };
  if (typeof parsed.sandboxId === "string") {
    details.sandboxId = parsed.sandboxId;
  }
  if (typeof parsed.waitStatus === "number") {
    details.waitStatus = parsed.waitStatus;
  }
  if (typeof cfcTaint.string === "string") {
    details.runscTaint = cfcTaint.string;
  }
  if (cfcTaint.xattrJSON !== undefined) {
    details.runscTaintXattrJSON = cfcTaint.xattrJSON as CfcSandboxJsonValue;
  }

  const label = readableRunscLabel(cfcTaint);
  if (label !== undefined) {
    return {
      version: 1,
      stdout: observedStream("stdout", commandResult.stdout, label),
      stderr: observedStream("stderr", commandResult.stderr, label),
      exitCode: {
        policy: "observed",
        label,
        value: commandResult.exitCode,
      },
      diagnostics: [{
        level: "info",
        code: "runsc_cfc_result",
        message: "runsc reported final CFC taint for sandbox output",
        label,
        details,
      }],
    };
  }

  const rawLabel = runscTaintLabel(cfcTaint);
  return {
    version: 1,
    stdout: opaqueStream("stdout", rawLabel),
    stderr: opaqueStream("stderr", rawLabel),
    exitCode: {
      policy: "opaque",
      label: rawLabel,
    },
    diagnostics: [{
      level: "info",
      code: "runsc_cfc_result",
      message:
        "runsc reported a final CFC taint this harness cannot read as a label; raw streams are withheld from model context",
      label: rawLabel,
      details,
    }],
  };
};
