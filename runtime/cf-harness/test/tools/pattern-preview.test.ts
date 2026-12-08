import { expect } from "@std/expect";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import { PreviewService } from "../../src/sandbox/preview-service.ts";
import { cfcResultFromRunscSidecar } from "../../src/sandbox/runsc-cfc-result.ts";
import { patternPreviewTool } from "../../src/tools/pattern-preview.ts";
import {
  createToolsSmallContext,
  ScriptedSandbox,
} from "../support/tools-small-context.ts";

const fixture = { type: CFC_ATOM_TYPE.Resource, class: "Fixture" };

/** A preview service that answers every request with `text` and no files. */
const previewService = (text: string): PreviewService => {
  const utf8 = new TextEncoder();
  let output!: ReadableStreamDefaultController<Uint8Array>;
  const stdout = new ReadableStream<Uint8Array>({
    start(controller) {
      output = controller;
    },
  });
  const stdin = new WritableStream<Uint8Array>({
    write() {
      output.enqueue(
        utf8.encode(JSON.stringify({ text, artifacts: {} }) + "\n"),
      );
    },
  });
  const service = new PreviewService(
    stdin,
    stdout,
    () => Promise.resolve(true),
    () => {
      output.close();
      return Promise.resolve();
    },
  );
  output.enqueue(utf8.encode('{"ready":true}\n'));
  return service;
};

/**
 * What `pattern_preview` returns when the sandbox hands over the request under
 * a taint whose label is `xattrJSON`.
 */
const previewUnder = async (xattrJSON: Record<string, unknown>) => {
  const command = { stdout: '["owner page"]\n', stderr: "", exitCode: 0 };
  const service = previewService("rendered");
  const context = {
    ...createToolsSmallContext({
      sandbox: new ScriptedSandbox([{
        ...command,
        cfcResult: cfcResultFromRunscSidecar(
          { version: 1, containerId: "c1", cfcTaint: { xattrJSON } },
          "c1",
          command,
        ),
      }]),
    }),
    previewService: Promise.resolve(service),
  };
  try {
    return await patternPreviewTool.invoke(context, { steps: ["owner page"] });
  } finally {
    await service.close();
  }
};

describe("pattern-preview", () => {
  describe("patternPreviewTool", () => {
    it("returns the preview's text when the request's label holds nothing confidential", async () => {
      expect((await previewUnder({})).text).toBe("rendered");
      expect((await previewUnder({ integrity: [fixture] })).text).toBe(
        "rendered",
      );
    });

    it("refuses the preview when the request's label is confidential", async () => {
      await expect(previewUnder({ confidentiality: [fixture] })).rejects
        .toThrow("Preview unavailable");
    });
  });
});
