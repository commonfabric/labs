import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { encodeBase64 } from "@std/encoding/base64";

import type {
  BrowserHostOperation,
  BrowserHostPageResult,
  BrowserHostRequest,
  BrowserHostResult,
  HarnessBrowserHost,
} from "../../src/contracts/browser-host.ts";
import {
  type BrowsingAccess,
  BrowsingAnswerSlot,
} from "../../src/browsing/access.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import type { BrowseToolInput } from "../../src/tools/browse.ts";
import {
  type BrowsingToolOutput,
  planSessionOperation,
} from "../../src/tools/browsing-backend.ts";

const PAGE = {
  url: "https://shop.example/cart",
  title: "Cart",
  site: "https://shop.example",
  sites: ["https://shop.example"],
};

/** The eight-byte signature every PNG opens with, and one byte of body. */
const PNG_BYTES = new Uint8Array([
  0x89,
  0x50,
  0x4e,
  0x47,
  0x0d,
  0x0a,
  0x1a,
  0x0a,
  0x00,
]);

/** Sandbox fixture which never starts a process. */
const sandbox: SandboxRuntime = {
  describe: () => ({
    kind: "runsc-cfc",
    defaultWorkingDirectory: "/workspace",
    cfc: { runtimeRequested: true, workspaceMountPath: "/workspace" },
  }),
  defaultWorkingDirectory: () => "/workspace",
  resolvePath: (path) => path,
  isPathWithinWorkspace: () => true,
  isPathWithinAllowedRoots: () => true,
  run: () => Promise.resolve({ stdout: "", stderr: "", exitCode: 0 }),
  runShell: () => Promise.resolve({ stdout: "", stderr: "", exitCode: 0 }),
};

/**
 * A host that opens any session, then answers each operation from a script,
 * `ok` on the page above once the script runs out. An `Error` in the script
 * stands for a host that could not be reached.
 */
class ScriptedBrowserHost implements HarnessBrowserHost {
  readonly operations: BrowserHostOperation[] = [];
  #answers: (BrowserHostResult | Error)[];

  constructor(answers: (BrowserHostResult | Error)[] = []) {
    this.#answers = answers;
  }

  perform<O extends BrowserHostOperation>(
    request: BrowserHostRequest<O>,
  ): Promise<BrowserHostResult<O>> {
    const { operation } = request;
    if (operation.action === "session-open") {
      return Promise.resolve({
        status: "ok",
        page: PAGE,
        session: { kind: operation.kind, site: PAGE.site },
      } as BrowserHostResult<O>);
    }
    this.operations.push(operation);
    const next = this.#answers.shift() ??
      ({ status: "ok", page: PAGE } satisfies BrowserHostPageResult);
    return next instanceof Error
      ? Promise.reject(next)
      : Promise.resolve(next as BrowserHostResult<O>);
  }
}

describe("browsing-backend", () => {
  let artifactRoot: string;

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-backend-" });
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  /** A research agent's engine, handed one read-only session on `host`. */
  const researchOn = async (
    host: HarnessBrowserHost,
    options: { keepsArtifacts?: boolean } = {},
  ) => {
    const sessions = new BrowsingSessions(host, {
      person: "did:key:zPerson",
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: "read the news" }],
        standingGrants: [],
      },
      mintNameSuffix: () => "1",
    });
    const name = sessions.newSessionName("read-only");
    await sessions.perform(name, {
      action: "session-open",
      kind: "read-only",
      url: PAGE.url,
    });
    const access: BrowsingAccess = {
      role: "research",
      sessions,
      handed: name,
      answer: new BrowsingAnswerSlot({ type: "boolean" }),
    };
    const engine = new CfHarnessEngine({
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `backend-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      ...(options.keepsArtifacts === false ? {} : { artifactRoot }),
      browsing: access,
      cfcEnforcementMode: "observe",
    });
    return async (input: BrowseToolInput): Promise<BrowsingToolOutput> =>
      (await engine.invokeBuiltinTool("browse", input)).output;
  };

  describe("operations", () => {
    it("sends each read, wait, key, and action to the host as one operation", async () => {
      const host = new ScriptedBrowserHost();
      const browse = await researchOn(host);

      await browse({ action: "get", kind: "title" });
      await browse({ action: "wait", ref: "@e5" });
      await browse({ action: "wait", loadState: "load" });
      await browse({ action: "scroll", direction: "up", ref: "@e6" });
      await browse({ action: "click", x: 120, y: 48.5 });
      await browse({ action: "press", key: "Enter" });
      await browse({ action: "fill", ref: "@e2", value: "blue" });

      expect(host.operations).toEqual([
        { action: "get", kind: "title" },
        { action: "wait", ref: "@e5" },
        { action: "wait", loadState: "load" },
        { action: "scroll", direction: "up", ref: "@e6" },
        { action: "click", x: 120, y: 48.5 },
        { action: "press", key: "Enter" },
        { action: "fill", ref: "@e2", value: { kind: "text", text: "blue" } },
      ]);
    });

    it("sends a wait for a pattern on the open web, and refuses one that may stand for this device or its network", async () => {
      const host = new ScriptedBrowserHost();
      const browse = await researchOn(host);
      const open = ["https://shop.example/**", "https://*.shop.example/**"];
      const local = [
        "http://127.0.0.*/**",
        "http://localhost:8000/**",
        "https://*.*/**",
        "http://printer.local/**",
      ];

      for (const urlPattern of [...open, ...local]) {
        await browse({ action: "wait", urlPattern });
      }

      expect(host.operations).toEqual(
        open.map((urlPattern) => ({ action: "wait", urlPattern })),
      );
    });

    it("refuses a time-based wait, a handle, and an address on this device, without contacting the host", async () => {
      const host = new ScriptedBrowserHost();
      const browse = await researchOn(host);

      const outputs = [
        await browse({ action: "wait", ms: 500 }),
        await browse({ action: "fill", ref: "@e1", valueHandle: "cfh:v:x" }),
        await browse({ action: "open", url: "http://0x7f.1/" }),
        await browse({ action: "open", url: "https://router.home.arpa/" }),
        await browse({ action: "open", url: "file:///etc/passwd" }),
      ];

      for (const output of outputs) {
        expect(output).toMatchObject({
          status: "error",
          code: "invalid_input",
        });
      }
      expect(host.operations).toEqual([]);
    });

    it("sends an evaluate of a script alone, and refuses one with another field or no script, and a script beside another action", async () => {
      const host = new ScriptedBrowserHost();
      const browse = await researchOn(host);

      const refused = [
        await browse({ action: "evaluate", script: "1", ref: "@e1" }),
        await browse({ action: "evaluate", script: "" }),
        await browse({ action: "evaluate" }),
        await browse({ action: "snapshot", script: "1" }),
      ];
      const evaluated = await browse({
        action: "evaluate",
        script: "document.title",
      });

      expect(
        refused.map((output) => output.status === "error" && output.message),
      )
        .toEqual([
          "evaluate takes a script and nothing else",
          "evaluate requires a script",
          "evaluate requires a script",
          "script does not apply to the snapshot action",
        ]);
      expect(evaluated).toMatchObject({ status: "ok" });
      expect(host.operations).toEqual([
        { action: "evaluate", script: "document.title" },
      ]);
    });

    it("sends a press of a key the browser host knows, and refuses any other key", async () => {
      const host = new ScriptedBrowserHost();
      const browse = await researchOn(host);

      const unknown = await browse({ action: "press", key: "F13" });
      const known = await browse({ action: "press", key: "Tab" });

      expect(unknown).toMatchObject({
        status: "error",
        code: "invalid_input",
        message: expect.stringContaining("press requires one of the keys"),
      });
      expect(known).toMatchObject({ status: "ok" });
      expect(host.operations).toEqual([{ action: "press", key: "Tab" }]);
    });
  });

  describe("planSessionOperation()", () => {
    it("returns an open of an address written as text, and an error for an open of a handle", () => {
      expect(
        planSessionOperation({
          action: "open",
          url: { text: "https://shop.example/" },
        }),
      ).toEqual({
        operation: { action: "open", url: "https://shop.example/" },
      });
      expect(
        planSessionOperation({ action: "open", url: { handle: "cfh:u:x" } }),
      ).toEqual({ error: "open takes a url; this tool takes no handle" });
    });

    it("returns an error for a hand-off, and the call itself for a read", () => {
      expect(planSessionOperation({ action: "handoff", reason: "sign-in" }))
        .toMatchObject({ error: expect.stringContaining("never handed") });
      expect(planSessionOperation({ action: "back" })).toEqual({
        operation: { action: "back" },
      });
    });
  });

  describe("results", () => {
    it("returns a long page title cut to 200 characters, never inside one", async () => {
      // A family emoji is one character written as seven code points.
      const character = "\u{1F468}‍\u{1F469}‍\u{1F467}‍\u{1F466}";
      const host = new ScriptedBrowserHost([
        { status: "ok", page: { ...PAGE, title: character.repeat(250) } },
        { status: "ok", page: PAGE },
      ]);
      const browse = await researchOn(host);

      const cut = await browse({ action: "reload" });
      const kept = await browse({ action: "reload" });

      expect(cut).toMatchObject({
        status: "ok",
        page: { title: `${character.repeat(200)}…` },
      });
      expect(kept).toMatchObject({ status: "ok", page: { title: "Cart" } });
    });

    it("reports each host refusal under its own code", async () => {
      // A session that ended is gone, so its refusal comes last.
      const refusals = [
        "stale-ref",
        "owner-only-field",
        "off-site",
        "wrong-kind",
        "invalid",
        "failed",
        "session-ended",
      ] as const;
      const host = new ScriptedBrowserHost(
        refusals.map((status) => ({ status, message: "no" })),
      );
      const browse = await researchOn(host);

      const codes = [];
      for (const _ of refusals) {
        const output = await browse({ action: "click", ref: "@e1" });
        codes.push(output.status === "error" ? output.code : output.status);
      }

      expect(codes).toEqual([
        "stale_ref",
        "owner_only_field",
        "off_site",
        "wrong_kind",
        "invalid_input",
        "command_failed",
        "session_ended",
      ]);
    });

    it("returns host_unavailable, with the reason, for a host that cannot be reached", async () => {
      const host = new ScriptedBrowserHost([new Error("the stream closed")]);
      const browse = await researchOn(host);

      const output = await browse({ action: "reload" });

      expect(output).toMatchObject({
        status: "error",
        code: "host_unavailable",
        message: "the browser host could not be reached: the stream closed",
      });
    });

    it("returns a page's text cut to 20,000 characters, saying how much was left out", async () => {
      const host = new ScriptedBrowserHost([
        { status: "ok", page: PAGE, text: "a".repeat(20_005) },
      ]);
      const browse = await researchOn(host);

      const output = await browse({ action: "snapshot" });

      expect(output).toMatchObject({
        status: "ok",
        output: `${
          "a".repeat(20_000)
        }\n[cf-harness truncated output: 5 chars omitted]`,
      });
    });

    it("keeps a screenshot as an attachment of the run", async () => {
      const host = new ScriptedBrowserHost([{
        status: "ok",
        page: PAGE,
        image: { mediaType: "image/png", base64: encodeBase64(PNG_BYTES) },
      }]);
      const browse = await researchOn(host);

      const output = await browse({ action: "screenshot" });

      if (output.status !== "ok" || output.imageAttachment === undefined) {
        throw new Error("expected a screenshot attachment");
      }
      expect(await Deno.readFile(output.imageAttachment.hostPath)).toEqual(
        PNG_BYTES,
      );
    });

    it("refuses a screenshot in a run that keeps no artifacts, and one whose bytes are not an image", async () => {
      const noArtifacts = await researchOn(
        new ScriptedBrowserHost([{
          status: "ok",
          page: PAGE,
          image: { mediaType: "image/png", base64: encodeBase64(PNG_BYTES) },
        }]),
        { keepsArtifacts: false },
      );
      const notAnImage = await researchOn(
        new ScriptedBrowserHost([{
          status: "ok",
          page: PAGE,
          image: {
            mediaType: "image/png",
            base64: encodeBase64(new Uint8Array([1])),
          },
        }]),
      );

      expect(await noArtifacts({ action: "screenshot" })).toMatchObject({
        status: "error",
        code: "command_failed",
        message:
          "this run keeps no artifacts, so a screenshot has nowhere to be held",
      });
      expect(await notAnImage({ action: "screenshot" })).toMatchObject({
        status: "error",
        code: "command_failed",
      });
    });

    it("refuses a page its read-only session could not report, such as one that is away, and passes on one it could", async () => {
      const host = new ScriptedBrowserHost([{
        status: "ok",
        page: {
          url: "",
          title: "",
          site: "https://idp.example",
          sites: ["https://idp.example"],
          away: true,
        },
      }, { status: "ok", page: PAGE }]);
      const browse = await researchOn(host);

      const away = await browse({ action: "reload" });
      const home = await browse({ action: "reload" });

      expect(away).toMatchObject({ status: "error", code: "command_failed" });
      expect(away).not.toHaveProperty("page");
      expect(home).toMatchObject({ status: "ok", page: { site: PAGE.site } });
    });
  });
});
