import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import type { CfcConfClause } from "@commonfabric/runner/cfc";

import {
  type BrowsingAccess,
  BrowsingAnswerSlot,
} from "../../src/browsing/access.ts";
import {
  consentChoicesOf,
  type RunBrowsingAgent,
} from "../../src/browsing/agents.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import {
  releasedToSiteAtom,
  webAccountDataConfidentiality,
} from "../../src/cfc-browsing.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import type { BrowserActToolInput } from "../../src/tools/browser-act.ts";
import { FakeBrowserHost, PLAIN_LINK } from "../browsing/fake-browser-host.ts";

const PERSON = "did:key:zPerson";
const SHOP = "https://shop.example";

/** A label no agent's ceiling admits: data of a space the person is not in. */
const ELSEWHERE: CfcConfClause[] = ["did:key:zAnotherSpace"];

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
 * A runner whose consent checker consents, whose goal checker answers whether
 * the action serves the goal with `serves`, having read `read`, and whose
 * other checkers find nothing wrong, having read nothing.
 */
const checkers = (
  serves = true,
  read: CfcConfClause[] = [webAccountDataConfidentiality(PERSON, SHOP)],
): RunBrowsingAgent =>
(spec) => {
  const goal = spec.role === "checker" && spec.checker === "goal";
  return Promise.resolve({
    id: "run-child",
    status: "answered",
    value: goal
      ? serves
      : spec.role === "consent-checker"
      ? consentChoicesOf(spec.consent)[0].name
      : false,
    confidentiality: goal ? read : [],
  });
};

describe("browser-act", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let sessions: BrowsingSessions;
  let shop: string;
  let counter: number;

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-act-" });
    host = new FakeBrowserHost();
    counter = 0;
    sessions = new BrowsingSessions(host, {
      person: PERSON,
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
        standingGrants: [],
      },
      onReceipt: () => {},
      mintNameSuffix: () => `${++counter}`,
    });
    shop = sessions.newSessionName("locked-down");
    await sessions.perform(shop, {
      action: "session-open",
      kind: "locked-down",
      url: `${SHOP}/`,
    });
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  const main = (): BrowsingAccess => ({ role: "main", sessions });

  /** Calls `browser_act` as the agent `access` names, with `runner`. */
  const act = async (
    input: BrowserActToolInput,
    options: { access?: BrowsingAccess; runner?: RunBrowsingAgent } = {},
  ) => {
    const engine = new CfHarnessEngine({
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `browser-act-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing: options.access ?? main(),
      cfcEnforcementMode: "observe",
    });
    engine.setBrowsingAgentRunner(options.runner ?? checkers());
    return (await engine.invokeBuiltinTool("browser_act", input)).output;
  };

  /** A node reference to an element on the shop's page. */
  const node = (ref = "@e3", element = PLAIN_LINK): string => {
    host.setElement(shop, ref, element);
    return sessions.mintRef({
      kind: "node",
      session: shop,
      ref,
      confidentiality: [],
    });
  };

  /** A node reference to a text field on the shop's page. */
  const textbox = (): string =>
    node("@e4", {
      ...PLAIN_LINK,
      role: "textbox",
      tag: "input",
      inputType: "text",
    });

  const click = (target: string): BrowserActToolInput => ({
    session: shop,
    action: "click",
    node: target,
    goal: "open the next page",
  });

  describe("who may act", () => {
    it("returns `not_allowed` to an agent other than the main agent, and sends the host nothing", async () => {
      const target = node();
      const sent = host.requests.length;

      const loggedIn = await act(click(target), {
        access: {
          role: "logged-in",
          sessions,
          session: shop,
          answer: new BrowsingAnswerSlot({ type: "boolean" }),
        },
      });
      const unsent = host.requests.length;
      const fromMain = await act(click(target));

      expect(loggedIn).toMatchObject({
        status: "error",
        code: "not_allowed",
        message: "browser_act belongs to the main agent",
      });
      expect(unsent).toBe(sent);
      expect(fromMain).toMatchObject({ status: "ok" });
      expect(host.actionsOn(shop).at(-1)).toBe("click");
    });
  });

  describe("reading the call", () => {
    /** Calls `browser_act`, and returns its output and whether it sent the host anything. */
    const actAndCount = async (input: BrowserActToolInput) => {
      const before = host.requests.length;
      const output = await act(input);
      return { output, sent: host.requests.length - before };
    };

    it("returns `invalid_input` for a call naming no session or stating no goal, and sends the host nothing", async () => {
      const target = node();

      const noSession = await actAndCount({ ...click(target), session: "" });
      const noGoal = await actAndCount({ ...click(target), goal: "  " });
      const both = await actAndCount(click(target));

      expect(noSession).toEqual({
        output: expect.objectContaining({
          code: "invalid_input",
          message: "browser_act names the session it acts in",
        }),
        sent: 0,
      });
      expect(noGoal).toEqual({
        output: expect.objectContaining({
          code: "invalid_input",
          message: "browser_act states the action's goal",
        }),
        sent: 0,
      });
      expect(both.output).toMatchObject({ status: "ok" });
    });

    describe("open", () => {
      const open = (fields: BrowserActToolInput) =>
        actAndCount({
          session: shop,
          action: "open",
          goal: "see the sale",
          ...fields,
        });

      it("opens a string `url` on the session's site", async () => {
        const { output } = await open({ url: `${SHOP}/sale` });

        expect(output).toMatchObject({ status: "ok", away: false });
        expect(host.operationsOn(shop).at(-1)).toEqual({
          action: "open",
          url: `${SHOP}/sale`,
        });
      });

      it("opens a string `urlRef` the session's page gave", async () => {
        const got = await sessions.perform(shop, {
          action: "get",
          kind: "url",
        });
        const record = sessions.session(shop);
        if (got.status !== "ok" || got.urlRef === undefined || !record) {
          throw new Error("the fake host minted no URL reference");
        }
        const token = sessions.mintUrlRef(record, got.page, got.urlRef, []);

        const { output } = await open({ urlRef: token });

        expect(output).toMatchObject({ status: "ok" });
        expect(host.operationsOn(shop).at(-1)).toEqual({
          action: "open",
          url: got.urlRef,
        });
      });

      it("returns `invalid_input` naming what is wrong for a call with neither, both, or a non-string `url` or `urlRef`, and sends the host nothing", async () => {
        const outcomes = [
          await open({}),
          await open({ url: `${SHOP}/sale`, urlRef: "url-1" }),
          await open({ url: [`${SHOP}/sale`] }),
          await open({ urlRef: 7 }),
        ];

        expect(outcomes).toEqual([
          "open takes a url or a urlRef",
          "open takes a url or a urlRef, not both",
          "url must be a string",
          "urlRef must be a string",
        ].map((message) => ({
          output: expect.objectContaining({ code: "invalid_input", message }),
          sent: 0,
        })));
        expect(host.actionsOn(shop)).toEqual(["session-open"]);
      });
    });

    describe("press", () => {
      it("presses the key it names on the node, and returns `invalid_input` without a key", async () => {
        const target = node();
        const press = { session: shop, action: "press", node: target };

        const keyless = await actAndCount({ ...press, goal: "submit" });
        const pressed = await actAndCount({
          ...press,
          key: "Enter",
          goal: "submit",
        });

        expect(keyless).toEqual({
          output: expect.objectContaining({
            code: "invalid_input",
            message: "press requires a key",
          }),
          sent: 0,
        });
        expect(pressed.output).toMatchObject({ status: "ok" });
        expect(host.operationsOn(shop).at(-1)).toMatchObject({
          action: "press",
          key: "Enter",
        });
      });
    });

    describe("valueRef", () => {
      it("fills a value released to the session's site, and returns `invalid_input` for a reference beside a value or one that is not a string", async () => {
        const target = textbox();
        const released = sessions.mintRef({
          kind: "value",
          value: "4821",
          content: '{"code":"4821"}',
          description: "the code the shop sent",
          confidentiality: [{
            anyOf: [
              { type: CFC_ATOM_TYPE.User, subject: PERSON },
              releasedToSiteAtom(PERSON, SHOP),
            ],
          }],
          release: { site: SHOP, by: "site-sent", intentId: "intent-1" },
        });
        const fill = {
          session: shop,
          action: "fill",
          node: target,
          goal: "enter the code",
        };

        const beside = await actAndCount({
          ...fill,
          valueRef: released,
          value: "4821",
        });
        const nonString = await actAndCount({ ...fill, valueRef: [released] });
        const filled = await actAndCount({ ...fill, valueRef: released });

        expect([beside, nonString]).toEqual([
          "valueRef stands alone: give it, or a value, not both",
          "valueRef must be a string",
        ].map((message) => ({
          output: expect.objectContaining({ code: "invalid_input", message }),
          sent: 0,
        })));
        expect(filled.output).toMatchObject({ status: "ok" });
        expect(host.operationsOn(shop).at(-1)).toMatchObject({
          action: "fill",
          value: { kind: "handle-value", text: "4821" },
        });
      });
    });
  });

  describe("what the main agent learns", () => {
    it("returns `above_ceiling` for an action that ran on a page the main agent's ceiling does not admit, and `ok` for one it does", async () => {
      const target = node();

      const above = await act(click(target), {
        runner: checkers(true, ELSEWHERE),
      });
      const aboveClicked = host.actionsOn(shop).filter((a) => a === "click");
      const admitted = await act(click(target));

      expect(above).toMatchObject({
        status: "error",
        code: "above_ceiling",
        message:
          "the action ran, but your ceiling does not admit what its page shows",
      });
      expect(
        above.status === "error" && above.cfc?.observedLabel.confidentiality,
      ).toEqual(expect.arrayContaining(ELSEWHERE));
      expect(aboveClicked).toEqual(["click"]);
      expect(admitted).toMatchObject({ status: "ok", away: false });
    });

    it("returns `above_ceiling` without the step for a refusal the main agent's ceiling does not admit, and the step for one it does", async () => {
      const target = node();

      const above = await act(click(target), {
        runner: checkers(false, ELSEWHERE),
      });
      const admitted = await act(click(target), { runner: checkers(false) });

      expect(above).toEqual(expect.objectContaining({
        status: "error",
        code: "above_ceiling",
        message: "it was not completed, and your ceiling does not admit why",
      }));
      expect(above).not.toHaveProperty("refusedAt");
      expect(admitted).toMatchObject({
        status: "error",
        code: "refused",
        refusedAt: "checkers",
      });
      expect(host.actionsOn(shop)).not.toContain("click");
    });

    it("returns `failed` naming the host's answer, not its message, when the host does not perform the action", async () => {
      const target = node();
      host.refuseNext("click", {
        status: "failed",
        message: "the page threw something private",
      });

      const failed = await act(click(target));
      const performed = await act(click(target));

      expect(failed).toMatchObject({
        status: "error",
        code: "failed",
        message: "the browser host answered failed",
      });
      expect(JSON.stringify(failed)).not.toContain("private");
      expect(performed).toMatchObject({ status: "ok" });
    });
  });
});
