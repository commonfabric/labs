import { expect } from "@std/expect";
import { observedImageRead } from "../support/observed-image.ts";
import { encodeBase64 } from "@std/encoding/base64";
import { deniedCfcResult } from "../../src/sandbox/runsc-cfc-result.ts";
import { join } from "@std/path";

import {
  isViewImageToolSuccessOutput,
  viewImageTool,
  type ViewImageToolOutput,
} from "../../src/tools/view-image.ts";
import { RESERVED_ARTIFACT_PATH_DETAIL } from "../../src/tools/reserved-artifacts.ts";
import {
  createToolsSmallContext,
  ScriptedSandbox,
  type ToolsSmallContextOptions,
} from "../support/tools-small-context.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const ONE_PIXEL_PNG = new Uint8Array([
  0x89,
  0x50,
  0x4e,
  0x47,
  0x0d,
  0x0a,
  0x1a,
  0x0a,
  0x00,
  0x00,
  0x00,
  0x0d,
  0x49,
  0x48,
  0x44,
  0x52,
  0x00,
  0x00,
  0x00,
  0x01,
  0x00,
  0x00,
  0x00,
  0x01,
  0x08,
  0x04,
  0x00,
  0x00,
  0x00,
  0xb5,
  0x1c,
  0x0c,
  0x02,
  0x00,
  0x00,
  0x00,
  0x0b,
  0x49,
  0x44,
  0x41,
  0x54,
  0x78,
  0xda,
  0x63,
  0xfc,
  0xff,
  0x1f,
  0x00,
  0x03,
  0x03,
  0x02,
  0x00,
  0xef,
  0xbf,
  0xa7,
  0xde,
  0x00,
  0x00,
  0x00,
  0x00,
  0x49,
  0x45,
  0x4e,
  0x44,
  0xae,
  0x42,
  0x60,
  0x82,
]);

describe("view-image", () => {
  let tempDir: string;
  let workspace: string;

  beforeEach(async () => {
    tempDir = await Deno.realPath(
      await Deno.makeTempDir({ prefix: "cf-harness-view-image-" }),
    );
    workspace = join(tempDir, "workspace");
    await Deno.mkdir(workspace);
  });

  afterEach(async () => {
    await Deno.remove(tempDir, { recursive: true });
  });

  /** Views `path` through a sandbox that prints what the workspace holds there. */
  const view = async (
    path: string,
    options: Omit<ToolsSmallContextOptions, "workspaceHostPath"> = {},
  ): Promise<ViewImageToolOutput> => {
    const bytes = await Deno.readFile(join(workspace, path)).catch(() =>
      new Uint8Array()
    );
    return viewImageTool.invoke(
      createToolsSmallContext({
        sandbox: new ScriptedSandbox([{
          stdout: encodeBase64(bytes),
          stderr: "",
          exitCode: 0,
        }]),
        ...options,
        workspaceHostPath: workspace,
      }),
      { path },
    );
  };

  const errorOf = (output: ViewImageToolOutput) => {
    if (isViewImageToolSuccessOutput(output)) {
      throw new Error("expected a view_image error output");
    }
    return output.error;
  };

  it("returns an image attachment for a PNG file in the workspace", async () => {
    await Deno.writeFile(join(workspace, "pixel.png"), ONE_PIXEL_PNG);
    const output = await view("pixel.png");
    if (!isViewImageToolSuccessOutput(output)) {
      throw new Error(`expected an image, got ${JSON.stringify(output)}`);
    }
    expect(output).toMatchObject({
      path: "/workspace/pixel.png",
      mediaType: "image/png",
      bytes: ONE_PIXEL_PNG.byteLength,
    });
    expect(output.imageAttachment.hostPath).toBe(join(workspace, "pixel.png"));
  });

  it("attaches exactly the observed pixels and retains their source label", async () => {
    // The file was replaced after the sandbox read. Its current bytes cannot
    // stand for the observation retained in the receipt.
    await Deno.writeTextFile(join(workspace, "pixel.png"), "replacement");
    const label = {
      confidentiality: ["review-fixture"],
      integrity: ["test-renderer"],
    };
    const sandbox = new ScriptedSandbox([{
      stdout: "unmediated",
      stderr: "",
      exitCode: 0,
      cfcResult: {
        ...deniedCfcResult("test", "test"),
        stdout: {
          channel: "stdout",
          policy: "observed",
          label,
          segments: [{ text: encodeBase64(ONE_PIXEL_PNG), label }],
        },
        exitCode: { policy: "observed", label, value: 0 },
      },
    }]);
    const output = await view("pixel.png", {
      sandbox,
      imageAttachmentSnapshotDir: join(tempDir, "snapshots"),
    });
    expect(output).toMatchObject({
      bytes: ONE_PIXEL_PNG.length,
      sourceLabel: label,
    });
    if (!isViewImageToolSuccessOutput(output)) {
      throw new Error("expected pixels");
    }
    expect(await Deno.readFile(output.imageAttachment.snapshotPath!)).toEqual(
      ONE_PIXEL_PNG,
    );
  });

  it("withholds pixels and metadata for a withheld sandbox read", async () => {
    await Deno.writeFile(join(workspace, "pixel.png"), ONE_PIXEL_PNG);
    for (const policy of ["opaque", "denied"] as const) {
      const sandbox = new ScriptedSandbox([{
        stdout: encodeBase64(ONE_PIXEL_PNG),
        stderr: "",
        exitCode: 0,
        cfcResult: {
          ...deniedCfcResult("test", "test"),
          stdout: { channel: "stdout", policy, label: {} },
        },
      }]);
      expect(errorOf(await view("pixel.png", { sandbox })).code).toBe(
        "withheld",
      );
    }
  });

  it("reports image validation errors for a released public stream", async () => {
    await Deno.writeFile(join(workspace, "empty.png"), new Uint8Array());
    const sandbox = new ScriptedSandbox([observedImageRead(new Uint8Array())]);
    expect(errorOf(await view("empty.png", { sandbox }))).toMatchObject({
      code: "unknown",
      detail: "path is empty",
    });
  });

  it("reports why a read fails validation, labeled where the read is", async () => {
    await Deno.writeFile(join(workspace, "empty.png"), new Uint8Array());
    const FIXTURE = { confidentiality: ["fixture"] };

    const labeled = await view("empty.png", {
      sandbox: new ScriptedSandbox([
        observedImageRead(new Uint8Array(), FIXTURE),
      ]),
    });
    expect(labeled).toMatchObject({
      error: { code: "unknown", detail: "path is empty" },
      outcomeLabel: FIXTURE,
    });

    const unlabeled = await view("empty.png", {
      sandbox: new ScriptedSandbox([observedImageRead(new Uint8Array())]),
    });
    expect(unlabeled).toMatchObject({
      error: { code: "unknown", detail: "path is empty" },
    });
    expect(unlabeled).not.toHaveProperty("outcomeLabel");
  });

  it("reports a failure, without its detail, for a public read whose released text is not canonical base64, and attaches the canonical spelling", async () => {
    await Deno.writeFile(join(workspace, "pixel.png"), ONE_PIXEL_PNG);
    const signature = ONE_PIXEL_PNG.subarray(0, 8);
    const read = (text: string) => {
      const observed = observedImageRead(signature);
      if (!observed.cfcResult) throw new Error("expected receipt");
      return new ScriptedSandbox([{
        ...observed,
        stdout: text,
        cfcResult: {
          ...observed.cfcResult,
          stdout: {
            channel: "stdout",
            policy: "observed",
            label: {},
            segments: [{ text, label: {} }],
          },
        },
      }]);
    };
    expect(
      errorOf(await view("pixel.png", { sandbox: read("iVBORw0KGgp=") })),
    ).toMatchObject({
      code: "unknown",
      detail: "The image could not be prepared.",
    });
    expect(await view("pixel.png", { sandbox: read("iVBORw0KGgo=") }))
      .toMatchObject({ bytes: signature.byteLength, mediaType: "image/png" });
  });

  it("reports a failure, under the read's label, where the sandbox released only the start of the image", async () => {
    await Deno.writeFile(join(workspace, "pixel.png"), ONE_PIXEL_PNG);
    const FIXTURE = { confidentiality: ["fixture"] };
    const observed = observedImageRead(ONE_PIXEL_PNG, FIXTURE);
    if (observed.cfcResult?.stdout.policy !== "observed") {
      throw new Error("expected an observed read");
    }
    const sandbox = new ScriptedSandbox([{
      ...observed,
      cfcResult: {
        ...observed.cfcResult,
        stdout: { ...observed.cfcResult.stdout, truncated: true },
      },
    }]);

    const output = await view("pixel.png", { sandbox });

    expect(output).toMatchObject({
      error: {
        code: "unknown",
        detail: "The sandbox released only part of the image.",
      },
      outcomeLabel: FIXTURE,
    });
    expect(output).not.toHaveProperty("imageAttachment");
  });

  it("reports file status, labeled where the status is", async () => {
    for (
      const { label, outcome } of [
        { label: {}, outcome: {} },
        {
          label: { confidentiality: ["fixture"] },
          outcome: { outcomeLabel: { confidentiality: ["fixture"] } },
        },
      ]
    ) {
      const observed = observedImageRead(ONE_PIXEL_PNG, label);
      if (!observed.cfcResult) throw new Error("expected receipt");
      const sandbox = new ScriptedSandbox([{
        ...observed,
        cfcResult: {
          ...observed.cfcResult,
          exitCode: { policy: "observed", label, value: 10 },
        },
      }]);
      const output = await view("missing.png", { sandbox });
      expect(output).toMatchObject({
        error: { code: "file_not_found" },
        ...outcome,
      });
      if (!("outcomeLabel" in outcome)) {
        expect(output).not.toHaveProperty("outcomeLabel");
      }
    }
  });

  it("withholds missing evidence in enforcing modes and reads outside the run's ceiling", async () => {
    await Deno.writeFile(join(workspace, "pixel.png"), ONE_PIXEL_PNG);
    for (
      const evidence of [
        { stdout: "", stderr: "", exitCode: 0 },
        observedImageRead(ONE_PIXEL_PNG, { confidentiality: ["fixture"] }),
      ]
    ) {
      const context = createToolsSmallContext({
        workspaceHostPath: workspace,
        sandbox: new ScriptedSandbox([evidence]),
      });
      const result = await viewImageTool.invoke({
        ...context,
        cfcEnforcementMode: "enforce-strict",
        cfcReadMaxConfidentiality: [],
      }, { path: "pixel.png" });
      expect(errorOf(result).code).toBe("withheld");
    }
  });

  it("returns path_outside_workspace for a path that escapes the workspace", async () => {
    expect(errorOf(await view("../secret.png"))).toMatchObject({
      code: "path_outside_workspace",
      path: "../secret.png",
    });
  });

  it("returns permission_denied for a path inside the artifact root", async () => {
    expect(
      errorOf(
        await view("artifacts/shot.png", {
          artifactRootHostPath: join(workspace, "artifacts"),
        }),
      ),
    ).toMatchObject({
      code: "permission_denied",
      detail: RESERVED_ARTIFACT_PATH_DETAIL,
    });
  });

  it("returns the classified error when the host path cannot be resolved", async () => {
    const failingHostPath = (message: string) => () => {
      throw new Error(message);
    };
    expect(
      errorOf(
        await view("pixel.png", {
          resolveHostPath: failingHostPath("path escapes workspace root"),
        }),
      ),
    ).toMatchObject({
      code: "path_outside_workspace",
      path: "/workspace/pixel.png",
    });
    expect(
      errorOf(
        await view("pixel.png", {
          resolveHostPath: failingHostPath("mount table unavailable"),
        }),
      ),
    ).toMatchObject({ code: "unknown", detail: "mount table unavailable" });
  });

  it("returns file_not_found for a missing file", async () => {
    expect(errorOf(await view("missing.png")).code).toBe("file_not_found");
  });

  it("returns not_a_file for a directory", async () => {
    await Deno.mkdir(join(workspace, "pictures.png"));
    expect(errorOf(await view("pictures.png")).code).toBe("not_a_file");
  });

  it("returns path_outside_workspace for a symlink that leads out of the workspace", async () => {
    await Deno.writeFile(join(tempDir, "outside.png"), ONE_PIXEL_PNG);
    await Deno.symlink(
      join(tempDir, "outside.png"),
      join(workspace, "link.png"),
    );
    expect(errorOf(await view("link.png")).code).toBe(
      "path_outside_workspace",
    );
  });

  it("returns unknown for an empty file or a file that is not a supported image", async () => {
    await Deno.writeFile(join(workspace, "empty.png"), new Uint8Array());
    await Deno.writeTextFile(join(workspace, "notes.txt"), "not an image");
    expect(errorOf(await view("empty.png"))).toMatchObject({
      code: "unknown",
      detail: expect.stringContaining("path is empty"),
    });
    expect(errorOf(await view("notes.txt"))).toMatchObject({
      code: "unknown",
      detail: expect.stringContaining("supported image type"),
    });
  });
});
