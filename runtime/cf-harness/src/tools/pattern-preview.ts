/**
 * Drives a job's private pattern preview. Requests leave the author workspace
 * through an enforcing shell read. Only certified, requested artifacts return.
 */
import type { IFCLabel } from "@commonfabric/runner/cfc";

import { PAGE_CAVEAT_KINDS } from "../cfc-browsing.ts";
import {
  cfcObservationFitsBound,
  disposeCfcSandboxResult,
} from "../cfc-observation-policy.ts";
import { mergeConfidentialityOnlyLabels } from "../contracts/cfc-model-context.ts";
import type { ToolOutputId } from "../contracts/tool-result.ts";
import type { HarnessToolContext, HarnessToolDefinition } from "./types.ts";

export interface PatternPreviewInput {
  steps: string[];
}
export interface PatternPreviewOutput {
  outputId: string;
  text: string;

  /** What shaped the reply, retained on the artifact and model observation. */
  cfc?: { observedLabel: IFCLabel };
}

/** Only the enforcing author sandbox may supply a request or receive certified artifacts. */
async function transfer(
  context: HarnessToolContext,
  outputId: ToolOutputId,
  phase: "request" | "publish",
  data: unknown,
  artifactLabel?: IFCLabel,
) {
  const cwd = context.sandbox.defaultWorkingDirectory();
  const command = "exec python3 -I /tools/preview-transfer.py " + phase;
  const stdinText = JSON.stringify(data);
  const result = await context.sandbox.runShell({
    cwd,
    command,
    stdin: stdinText,
    cfcInvocationContext: await context.createCfcInvocationContext({
      toolId: "pattern_preview",
      toolOutputId: outputId,
      operation: "shell",
      cwd,
      command,
      stdin: stdinText,
      cfcModelContextInputLabelPaths: [["stdin"]],
      ...(artifactLabel === undefined ? {} : {
        cfcInputLabels: {
          version: 1,
          entries: [{ path: ["stdin"], label: artifactLabel }],
        },
      }),
    }),
  });
  if (!result.cfcResult) throw new Error("withheld");
  const { stdout, stderr, exitCode } = disposeCfcSandboxResult(
    result.cfcResult,
    [],
    { cfcReadCaveatKinds: PAGE_CAVEAT_KINDS },
  );
  if (
    exitCode.policy !== "observed" || exitCode.value !== 0 ||
    stderr.policy !== "observed" || stderr.truncated ||
    stdout.policy !== "observed" || stdout.truncated
  ) throw new Error("withheld");
  // Both the transfer and the run have to admit the observation. Even the
  // status and the decision to return a frame depend on what the command
  // read (CFC §18.2.4, §18.3).
  const label = mergeConfidentialityOnlyLabels([
    context.toolInputCfcLabel,
    artifactLabel,
    exitCode.label,
    stdout.label,
    ...stdout.segments.map((segment) => segment.label),
    stderr.label,
    ...stderr.segments.map((segment) => segment.label),
  ]);
  const clauses = label?.confidentiality ?? [];
  if (
    !cfcObservationFitsBound(
      clauses,
      context.cfcReadMaxConfidentiality,
      context,
    )
  ) throw new Error("withheld");
  return { text: stdout.segments.map((s) => s.text).join("").trimEnd(), label };
}

export const patternPreviewTool: HarnessToolDefinition<
  PatternPreviewInput,
  PatternPreviewOutput
> = {
  descriptor: {
    toolId: "pattern_preview",
    title: "Pattern preview",
    description:
      "Drive this job's warm owner and guest browsers. Send one or more preview steps. Use deploy [fixture.json] for a fresh piece, update after a compatible edit to retain data, owner/guest page, tap, fill or sees, owner screenshot preview/name.png or guest screenshot preview/name.png, and verify to write pattern/.previewed. Steps and both browsers persist until this job ends.",
    effectClass: "write",
    inputSchema: {
      type: "object",
      properties: {
        steps: {
          type: "array",
          minItems: 1,
          maxItems: 64,
          items: { type: "string", maxLength: 8192 },
        },
      },
      required: ["steps"],
      additionalProperties: false,
    },
    tags: ["pattern"],
  },
  async invoke(context, input) {
    const outputId = context.nextOutputId("pattern_preview");
    context.signal?.throwIfAborted();
    if (
      !Array.isArray(input.steps) ||
      !input.steps.length || input.steps.length > 64 ||
      !input.steps.every((s) =>
        typeof s === "string" && s.trim() === s && !!s && s.length <= 8192 &&
        !/[\r\n]/.test(s)
      )
    ) {
      return {
        outputId,
        text:
          "Send 1–64 single-line preview steps with no surrounding whitespace, each at most 8192 characters.",
      };
    }
    const service = await context.previewService?.catch(() => undefined);
    context.signal?.throwIfAborted();
    if (!service) {
      return {
        outputId,
        text: "Preview unavailable. Use /tools/preview.sh for this scenario.",
      };
    }
    try {
      const abort = () => {
        void service.close().catch(() => {});
      };
      context.signal?.throwIfAborted();
      context.signal?.addEventListener("abort", abort, { once: true });
      try {
        return await service.run(async (exchange) => {
          const request = await transfer(
            context,
            outputId,
            "request",
            input.steps,
          );
          const reply = await exchange(request);
          const { text, artifacts } = JSON.parse(reply.text);
          if (
            typeof text !== "string" || !artifacts ||
            typeof artifacts !== "object" || Array.isArray(artifacts)
          ) throw new Error("invalid frame");
          for (const [name, data] of Object.entries(artifacts)) {
            const requested = name === "pattern/.previewed"
              ? input.steps.includes("verify")
              : /^preview\/[\w-]+\.png$/.test(name) &&
                input.steps.some((s) =>
                  s === "owner screenshot " + name ||
                  s === "guest screenshot " + name
                );
            if (!requested || typeof data !== "string") {
              throw new Error("invalid artifact");
            }
          }
          context.signal?.throwIfAborted();
          const paths = Object.keys(artifacts);
          const observedLabel = paths.length
            ? (await transfer(
              context,
              outputId,
              "publish",
              artifacts,
              reply.label,
            )).label
            : reply.label;
          return {
            outputId,
            ...(observedLabel === undefined ? {} : { cfc: { observedLabel } }),
            text: paths.length
              ? text.trimEnd() + "\nSaved " + paths.join(", ")
              : text,
          };
        });
      } finally {
        context.signal?.removeEventListener("abort", abort);
      }
    } catch {
      context.signal?.throwIfAborted();
      // Errors from the service and the enforcing transfer can contain withheld output.
      throw new Error(
        "Preview unavailable. Use /tools/preview.sh for this scenario.",
      );
    }
  },
};
