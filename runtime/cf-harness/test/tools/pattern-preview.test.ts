import { expect } from "@std/expect";

import { CFC_ATOM_TYPE, cfcAtom } from "@commonfabric/api/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import { PAGE_CAVEAT_KINDS } from "../../src/cfc-browsing.ts";
import { webFetchCaveatLabel } from "../../src/cfc-web-fetch.ts";
import { PreviewService } from "../../src/sandbox/preview-service.ts";
import { cfcResultFromRunscSidecar } from "../../src/sandbox/runsc-cfc-result.ts";
import { patternPreviewTool } from "../../src/tools/pattern-preview.ts";
import type { HarnessToolContext } from "../../src/tools/types.ts";
import {
  createToolsSmallContext,
  ScriptedSandbox,
} from "../support/tools-small-context.ts";

const fixture = { type: CFC_ATOM_TYPE.Resource, class: "Fixture" };

/** A preview service that answers every request with `text` and no files. */
const previewService = (
  text: string,
  requests: string[] = [],
): PreviewService => {
  const utf8 = new TextEncoder();
  let output!: ReadableStreamDefaultController<Uint8Array>;
  const stdout = new ReadableStream<Uint8Array>({
    start(controller) {
      output = controller;
    },
  });
  const stdin = new WritableStream<Uint8Array>({
    write(bytes) {
      requests.push(new TextDecoder().decode(bytes));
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
const previewUnder = async (
  xattrJSON: unknown,
  policy: Pick<
    HarnessToolContext,
    "cfcReadMaxConfidentiality" | "cfcReadCaveatKinds" | "toolInputCfcLabel"
  > = {},
  requests?: string[],
) => {
  const command = { stdout: '["owner page"]\n', stderr: "", exitCode: 0 };
  const service = previewService("rendered", requests);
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
    ...policy,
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

    it("returns the caveats the run admits and sends nothing when one is outside its policy", async () => {
      const label = webFetchCaveatLabel(["https://example.org/"]);
      const policy = {
        cfcReadMaxConfidentiality: [],
        cfcReadCaveatKinds: PAGE_CAVEAT_KINDS,
      };
      const result = await previewUnder(label, policy);
      expect(result).toMatchObject({
        text: "rendered",
        cfc: { observedLabel: label },
      });
      const requests: string[] = [];
      await expect(previewUnder(label, {
        ...policy,
        cfcReadCaveatKinds: [PAGE_CAVEAT_KINDS[0]],
      }, requests)).rejects.toThrow("Preview unavailable");
      expect(requests).toEqual([]);
    });

    it("sends no private data even where the run may read the principal and both caveats", async () => {
      const user = cfcAtom.user("did:key:zOwner");
      const web = webFetchCaveatLabel(["https://example.org/"])
        .confidentiality!;
      const policy = {
        cfcReadMaxConfidentiality: [user],
        cfcReadCaveatKinds: PAGE_CAVEAT_KINDS,
      };
      const requests: string[] = [];
      for (
        const confidentiality of [[user], [...web, user], [{
          anyOf: [user, ...web],
        }]]
      ) {
        await expect(previewUnder({ confidentiality }, policy, requests))
          .rejects.toThrow("Preview unavailable");
      }
      await expect(previewUnder({}, {
        ...policy,
        toolInputCfcLabel: { confidentiality: [user] },
      }, requests)).rejects.toThrow("Preview unavailable");
      expect(requests).toEqual([]);
    });

    it("refuses the preview when the request's label is confidential", async () => {
      await expect(previewUnder({ confidentiality: [fixture] })).rejects
        .toThrow("Preview unavailable");
    });
  });
});
