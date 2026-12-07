/**
 * Drives a job's private pattern preview. Requests leave the author workspace
 * through an enforcing shell read. Only certified, requested artifacts return.
 */
import type { ToolOutputId } from "../contracts/tool-result.ts";
import type { IFCLabel } from "@commonfabric/runner/cfc";
import type { HarnessToolContext, HarnessToolDefinition } from "./types.ts";

export interface PatternPreviewInput {
  steps: string[];
}
export interface PatternPreviewOutput {
  outputId: string;
  text: string;
}

const publicLabel = (label: IFCLabel) =>
  !label.confidentiality?.length && !label.integrity?.length;

/** Only the enforcing author sandbox may supply a request or receive certified artifacts. */
async function transfer(
  context: HarnessToolContext,
  outputId: ToolOutputId,
  phase: "request" | "publish",
  data: unknown,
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
    }),
  });
  const cfc = result.cfcResult;
  if (
    !cfc || cfc.exitCode.policy !== "observed" || cfc.exitCode.value !== 0 ||
    !publicLabel(cfc.exitCode.label)
  ) throw new Error("withheld");
  for (const stream of [cfc.stdout, cfc.stderr]) {
    if (
      stream.policy !== "observed" || stream.truncated ||
      !publicLabel(stream.label) ||
      stream.segments.some((s) => !publicLabel(s.label))
    ) throw new Error("withheld");
  }
  if (cfc.stdout.policy !== "observed") throw new Error("withheld");
  return cfc.stdout.segments.map((s) => s.text).join("").trimEnd();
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
          const { text, artifacts } = JSON.parse(await exchange(request));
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
          if (Object.keys(artifacts).length) {
            await transfer(context, outputId, "publish", artifacts);
          }
          const paths = Object.keys(artifacts);
          return {
            outputId,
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
