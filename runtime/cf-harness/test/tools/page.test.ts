import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";

import { BrowsingAnswerSlot } from "../../src/browsing/access.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import type { BrowsingToolOutput } from "../../src/tools/browsing-backend.ts";
import type { PageToolInput } from "../../src/tools/page.ts";
import { FakeBrowserHost, PLAIN_LINK } from "../browsing/fake-browser-host.ts";

const SHOP = "https://shop.example";
const IDP = "https://idp.example";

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

describe("page", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let sessions: BrowsingSessions;
  let shop: string;

  /** A logged-in agent's `page` on the locked-down session on the shop. */
  let page: (input: PageToolInput) => Promise<BrowsingToolOutput>;

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-page-" });
    host = new FakeBrowserHost();
    sessions = new BrowsingSessions(host, {
      person: "did:key:zPerson",
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
        standingGrants: [],
      },
      mintNameSuffix: () => "1",
    });
    shop = sessions.newSessionName("locked-down");
    await sessions.perform(shop, {
      action: "session-open",
      kind: "locked-down",
      url: `${SHOP}/`,
    });
    const engine = new CfHarnessEngine({
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `page-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing: {
        role: "logged-in",
        sessions,
        session: shop,
        answer: new BrowsingAnswerSlot({ type: "boolean" }),
      },
      cfcEnforcementMode: "observe",
    });
    page = async (input) =>
      (await engine.invokeBuiltinTool("page", input)).output;
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  describe("input", () => {
    it("returns `invalid_input` for a describe with any field beside its ref, or a ref not from a snapshot, and describes the element by an @ref alone", async () => {
      host.setElement(shop, "@e3", PLAIN_LINK);

      const withKind = await page({
        action: "describe",
        ref: "@e3",
        kind: "title",
      });
      const bareRef = await page({ action: "describe", ref: "e3" });
      const noRef = await page({ action: "describe" });
      const described = await page({ action: "describe", ref: "@e3" });

      expect(withKind).toMatchObject({
        status: "error",
        code: "invalid_input",
        message: "describe takes a ref and nothing else",
      });
      for (const output of [bareRef, noRef]) {
        expect(output).toMatchObject({
          status: "error",
          code: "invalid_input",
          message: "describe requires a ref starting with @, from a snapshot",
        });
      }
      expect(described).toMatchObject({
        status: "ok",
        output: JSON.stringify(PLAIN_LINK),
      });
      expect(host.actionsOn(shop)).toEqual(["session-open", "describe"]);
    });

    it("returns `invalid_input` for a call the browser tools cannot parse, and for a wait for a time, and performs a well-formed read", async () => {
      // A model may send any field, whatever the tool's schema names.
      const waitForTime = { action: "wait", ms: 500 } as const;

      const unparsed = await page({ action: "get" });
      const timed = await page(waitForTime);
      const read = await page({ action: "get", kind: "title" });

      expect(unparsed).toMatchObject({
        status: "error",
        code: "invalid_input",
      });
      expect(timed).toMatchObject({
        status: "error",
        code: "invalid_input",
        message: expect.stringContaining(
          "the browser waits for something to happen rather than for a time",
        ),
      });
      expect(read).toMatchObject({ status: "ok" });
      expect(host.actionsOn(shop)).toEqual(["session-open", "get"]);
    });
  });

  describe("session", () => {
    it("returns `session_ended` once the agent's session is closed, and reads it while it is open", async () => {
      const open = await page({ action: "snapshot" });
      await sessions.perform(shop, { action: "session-close" });
      const closed = await page({ action: "snapshot" });

      expect(open).toMatchObject({ status: "ok" });
      expect(closed).toEqual({
        outputId: expect.any(String),
        status: "error",
        code: "session_ended",
        message: "your session is no longer open",
      });
    });
  });

  describe("ceiling", () => {
    it("says a scroll reached the session when its ceiling does not admit what the page then shows, and refuses the next call before it reaches the session", async () => {
      host.touch(shop, [IDP]);
      const before = await page({ action: "snapshot" });
      host.setFrames(shop, [IDP]);

      const scrolled = await page({ action: "scroll", direction: "down" });
      const next = await page({ action: "snapshot" });

      expect(before).toMatchObject({ status: "ok" });
      expect(scrolled).toMatchObject({
        status: "error",
        code: "above_ceiling",
        message:
          "the operation reached the session, but your ceiling does not admit what the session now shows, so whether it succeeded is withheld",
      });
      expect(next).toMatchObject({
        status: "error",
        code: "above_ceiling",
        message: "your ceiling does not admit what the session shows",
      });
      expect(host.actionsOn(shop)).toEqual([
        "session-open",
        "snapshot",
        "scroll",
      ]);
    });

    it("says the same of a host's refusal that its ceiling does not admit, so that a refusal reads as the operation reaching the session", async () => {
      host.touch(shop, [IDP]);
      await page({ action: "snapshot" });
      host.refuseNext("scroll", {
        status: "stale-ref",
        message: "the page moved on",
        page: {
          url: `${SHOP}/`,
          title: "Shop",
          site: SHOP,
          sites: [IDP, SHOP],
          tls: true,
        },
      });

      const refused = await page({ action: "scroll", direction: "down" });

      expect(refused).toMatchObject({
        status: "error",
        code: "above_ceiling",
        message:
          "the operation reached the session, but your ceiling does not admit what the session now shows, so whether it succeeded is withheld",
      });
      expect(JSON.stringify(refused)).not.toContain("moved on");
    });
  });
});
