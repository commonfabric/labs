import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { createToolOutputId } from "../../src/contracts/tool-result.ts";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { type CfcConfClause, normalizeClause } from "@commonfabric/runner/cfc";

import type { HarnessLoomCommandsConfig } from "../../src/loom-commands.ts";
import {
  type BrowsingAccess,
  BrowsingAnswerSlot,
  mainBrowsingAccess,
} from "../../src/browsing/access.ts";
import {
  type BrowsingAgentSpec,
  consentChoicesOf,
  type RunBrowsingAgent,
} from "../../src/browsing/agents.ts";
import { parseNeed } from "../../src/browsing/needs.ts";
import { ReadingSlot } from "../../src/browsing/reading.ts";
import { MemoryScopeRecord } from "../../src/browsing/scope-record.ts";
import {
  BrowsingSessions,
  type BrowsingSessionsOptions,
} from "../../src/browsing/sessions.ts";
import {
  MAX_PASSAGE_LENGTH,
  type TypedAnswerSchema,
} from "../../src/browsing/typed-answer.ts";
import {
  BROWSER_OBSERVED_ATOM_TYPE,
  browserTaskAtom,
  browsingPageCaveat,
  browsingTextDigest,
  releasedToSiteAtom,
  urlAddressAtom,
  webAccountDataAtom,
  webAccountDataConfidentiality,
} from "../../src/cfc-browsing.ts";
import type { BrowsingReceipt } from "../../src/contracts/browsing-receipt.ts";
import {
  ANSWER_RELEASED,
  AUTHENTICATED_SENDERS,
  IDENTIFIER_SOURCE,
  RELEASE_DECIDED,
} from "../../src/browsing/declassifiers.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import { browserSessionsTool } from "../../src/tools/browser-sessions.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import { startCommandHost } from "../support/command-host.ts";
import { FakeBrowserHost, PLAIN_LINK } from "../browsing/fake-browser-host.ts";
import { passageFixture } from "../browsing/passage-fixture.ts";

const PERSON = "did:key:zPerson";

/** The digest a harness record names `text` by. */
const sha256 = async (text: string): Promise<string> =>
  `sha256:${
    Array.from(
      new Uint8Array(
        await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)),
      ),
      (byte) => byte.toString(16).padStart(2, "0"),
    ).join("")
  }`;

/** The consent of a run the person started with a direct command. */
const CONSENT = {
  intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
  standingGrants: [],
};

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };
const SHOP = "https://shop.example";

/** Both caveats on what a page on `site` shows. */
const caveats = (site: string) => [
  browsingPageCaveat(site, CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened),
  browsingPageCaveat(site, CFC_CONCEPT_KIND.PromptInfluence),
];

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

describe("browsing tools", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let sessions: BrowsingSessions;
  let receipts: BrowsingReceipt[];
  let counter: number;

  const scope = (options: Partial<BrowsingSessionsOptions> = {}) =>
    new BrowsingSessions(host, {
      person: PERSON,
      consent: CONSENT,
      onReceipt: (receipt) => {
        receipts.push(receipt);
      },
      mintNameSuffix: () => `${++counter}`,
      ...options,
    });

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-browsing-" });
    host = new FakeBrowserHost();
    receipts = [];
    counter = 0;
    sessions = scope();
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  const engineFor = (
    browsing: BrowsingAccess,
    options: {
      loomCommands?: HarnessLoomCommandsConfig;

      /** What the run's model context already holds. */
      holding?: CfcConfClause[];

      /** The run's clock. */
      now?: () => string;

      /** Whether the run's model context holds an assumed label. */
      assumed?: boolean;
    } = {},
  ) =>
    new CfHarnessEngine({
      ...(options.now !== undefined ? { now: options.now } : {}),
      ...(options.holding !== undefined || options.assumed === true
        ? {
          inheritedCfcModelContext: {
            type: "cf-harness.cfc-model-context",
            version: 1,
            updatedAt: "2026-11-19T00:00:00.000Z",
            label: { confidentiality: options.holding ?? [] },
            observations: options.assumed === true
              ? [{
                type: "cf-harness.cfc-model-context-observation",
                sequence: 1,
                at: "2026-11-19T00:00:00.000Z",
                toolCallId: "call-search",
                toolId: "loom_commands",
                outputId: createToolOutputId("job", "loom_commands", 1),
                channels: ["output"],
                policy: "observed",
                label: { confidentiality: [] },
                labelAssumed: true,
              }]
              : [],
          },
        }
        : {}),
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `browsing-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing,
      cfcEnforcementMode: "observe",
      ...(options.loomCommands !== undefined
        ? { loomCommands: options.loomCommands }
        : {}),
    });

  const open = async (
    kind: "read-only" | "locked-down",
    url: string,
    within = sessions,
  ): Promise<string> => {
    const name = within.newSessionName(kind);
    await within.perform(name, { action: "session-open", kind, url });
    return name;
  };

  const research = (
    handed?: string,
    schema: TypedAnswerSchema = { type: "boolean" },
  ): BrowsingAccess => ({
    role: "research",
    sessions,
    ...(handed !== undefined ? { handed } : {}),
    answer: new BrowsingAnswerSlot(schema),
  });

  const loggedIn = (
    session: string,
    schema: TypedAnswerSchema = { type: "boolean" },
    role: "logged-in" | "reader" | "checker" = "logged-in",
    within = sessions,
  ): BrowsingAccess => ({
    role,
    sessions: within,
    session,
    answer: new BrowsingAnswerSlot(schema),
  });

  const main = (): BrowsingAccess => ({ role: "main", sessions });

  /** The token a subagent's accepted answer holds. */
  const tokenOf = (access: BrowsingAccess): string =>
    String(access.role === "main" ? undefined : access.answer?.answer?.value);

  /**
   * Opens a locked-down session in a scope of its own, whose label holds what
   * no agent's ceiling admits, and returns its name.
   */
  const openAboveCeilings = async (): Promise<string> => {
    const scopeRecord = new MemoryScopeRecord();
    sessions = scope({ scopeRecord });
    const name = await open("locked-down", `${SHOP}/`);
    scopeRecord.join(name, [
      webAccountDataConfidentiality("did:key:zSomeoneElse", SHOP),
    ]);
    return name;
  };

  /** A runner whose judges pass every action and whose agents answer 7. */
  const passing: RunBrowsingAgent = (spec) =>
    Promise.resolve({
      id: "run-child",
      status: "answered",
      value: spec.role === "checker"
        ? spec.checker === "goal"
        : spec.role === "consent-checker"
        ? consentChoicesOf(spec.consent)[0].name
        : 7,
      confidentiality: [],
    });

  describe("browse", () => {
    it("reads the session the research agent was handed, under both caveats of its site", async () => {
      const handed = await open("read-only", "https://news.example/today");
      const engine = engineFor(research(handed));

      const read = (await engine.invokeBuiltinTool("browse", {
        action: "get",
        kind: "text",
        target: "body",
      })).output;

      expect(read).toMatchObject({
        status: "ok",
        output: "opened",
        page: { site: "https://news.example" },
      });
      expect(read.status === "ok" && read.cfc?.observedLabel.confidentiality)
        .toEqual(caveats("https://news.example"));
    });

    it("passes on a refusal's message under the label of the page beside it, and none without a page", async () => {
      const news = "https://news.example";
      const frame = "https://frame.example";
      const handed = await open("read-only", `${news}/`);
      const refusedWith = async (
        page:
          | { url: string; title: string; site: string; sites: string[] }
          | undefined,
      ) => {
        host.refuseNext("get", {
          status: "failed",
          message: "the page said something",
          ...(page !== undefined ? { page } : {}),
        });
        return (await engineFor(research(handed)).invokeBuiltinTool("browse", {
          action: "get",
          kind: "title",
        })).output;
      };

      const beside = await refusedWith({
        url: `${news}/`,
        title: "News",
        site: news,
        sites: [frame, news],
      });
      const without = await refusedWith(undefined);

      expect(beside).toMatchObject({
        status: "error",
        code: "command_failed",
        message: "the page said something",
      });
      expect(beside.cfc?.observedLabel.confidentiality)
        .toEqual([...caveats(frame), ...caveats(news)]);
      expect(without).toMatchObject({
        status: "error",
        code: "command_failed",
      });
      expect(JSON.stringify(without)).not.toContain("the page said");
    });

    it("runs a script in the session it was handed", async () => {
      const handed = await open("read-only", "https://news.example/");
      const engine = engineFor(research(handed));

      const output = (await engine.invokeBuiltinTool("browse", {
        action: "evaluate",
        script: "document.title",
      })).output;

      expect(output).toMatchObject({ status: "ok", output: '"evaluated"' });
      expect(host.operationsOn(handed).at(-1)).toEqual({
        action: "evaluate",
        script: "document.title",
      });
    });

    it("refuses an agent handed no session, or a locked-down one, and opens no session of its own", async () => {
      const locked = await open("locked-down", `${SHOP}/`);

      const none = (await engineFor(research()).invokeBuiltinTool("browse", {
        action: "snapshot",
      })).output;
      const lockedDown = (await engineFor(research(locked)).invokeBuiltinTool(
        "browse",
        { action: "snapshot" },
      )).output;
      const newSession = (await engineFor(research()).invokeBuiltinTool(
        "browse",
        { action: "new-session" as "open", url: "https://news.example/" },
      )).output;

      expect(none).toMatchObject({ status: "error", code: "not_allowed" });
      expect(lockedDown).toMatchObject({
        status: "error",
        code: "not_allowed",
      });
      expect(newSession).toMatchObject({ status: "error" });
      expect(host.actionsOn(locked)).toEqual(["session-open"]);
      expect(
        host.requests.filter((request) =>
          request.operation.action === "session-open"
        ),
      ).toHaveLength(1);
    });

    it("refuses an address on this device, a hand-off to the person, and every agent but a research agent", async () => {
      const handed = await open("read-only", "https://news.example/");
      const engine = engineFor(research(handed));

      const local = (await engine.invokeBuiltinTool("browse", {
        action: "open",
        url: "http://127.0.0.1:8000/",
      })).output;
      const handoff = (await engine.invokeBuiltinTool("browse", {
        action: "handoff",
        reason: "sign-in",
      })).output;
      const wrongRole = (await engineFor(loggedIn(handed)).invokeBuiltinTool(
        "browse",
        { action: "snapshot" },
      )).output;

      expect(local).toMatchObject({ status: "error", code: "invalid_input" });
      expect(handoff).toMatchObject({ status: "error", code: "invalid_input" });
      expect(wrongRole).toMatchObject({ status: "error", code: "not_allowed" });
      expect(host.actionsOn(handed)).toEqual(["session-open"]);
    });
  });

  describe("page", () => {
    it("refuses a wait for an address, and waits for a load state", async () => {
      const name = await open("locked-down", `${SHOP}/`);
      const engine = engineFor(loggedIn(name));

      // A model may send any field, whatever the tool's schema names.
      const waitForAddress = {
        action: "wait",
        urlPattern: `${SHOP}/orders/**`,
      } as const;
      const byAddress = (await engine.invokeBuiltinTool("page", waitForAddress))
        .output;
      const byLoad = (await engine.invokeBuiltinTool("page", {
        action: "wait",
        loadState: "load",
      })).output;

      expect(byAddress).toMatchObject({
        status: "error",
        code: "invalid_input",
      });
      expect(byLoad).toMatchObject({ status: "ok" });
      expect(host.actionsOn(name)).toEqual(["session-open", "wait"]);
    });

    it("refuses a scroll before the page loads over verified TLS, saying so under the session's label, and scrolls once it does", async () => {
      const name = await open("locked-down", `${SHOP}/`);
      host.setTls(name, false);
      const engine = engineFor(loggedIn(name));
      await engine.invokeBuiltinTool("page", { action: "snapshot" });

      const refused = (await engine.invokeBuiltinTool("page", {
        action: "scroll",
        direction: "down",
      })).output;
      host.setTls(name, true);
      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      const scrolled = (await engine.invokeBuiltinTool("page", {
        action: "scroll",
        direction: "down",
      })).output;

      expect(refused).toMatchObject({ status: "error", code: "not_allowed" });
      expect(
        refused.status === "error" &&
          refused.cfc?.observedLabel.confidentiality,
      ).toContainEqual(webAccountDataConfidentiality(PERSON, SHOP));
      expect(scrolled).toMatchObject({ status: "ok" });
      expect(host.actionsOn(name).filter((action) => action === "scroll"))
        .toHaveLength(1);
    });

    it("gives a logged-in agent a locked-down session's address only as a URL reference", async () => {
      const name = await open("locked-down", `${SHOP}/orders/42`);

      const got = (await engineFor(loggedIn(name)).invokeBuiltinTool("page", {
        action: "get",
        kind: "url",
      })).output;

      expect(got).toMatchObject({ status: "ok", urlRef: expect.any(String) });
      expect(JSON.stringify(got)).not.toContain("/orders/42");
    });

    it("reads the logged-in agent's session under the person's account data on its site", async () => {
      const shop = await open("locked-down", `${SHOP}/orders`);
      const engine = engineFor(loggedIn(shop));

      const output = (await engine.invokeBuiltinTool("page", {
        action: "snapshot",
        interactive: true,
      })).output;

      expect(output).toMatchObject({ status: "ok", output: "opened" });
      expect(
        output.status === "ok" && output.cfc?.observedLabel.confidentiality,
      ).toContainEqual(webAccountDataConfidentiality(PERSON, SHOP));
    });

    it("describes an element by its ref", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      host.setElement(shop, "@e3", PLAIN_LINK);
      const engine = engineFor(loggedIn(shop));

      const output = (await engine.invokeBuiltinTool("page", {
        action: "describe",
        ref: "@e3",
      })).output;

      expect(output).toMatchObject({
        status: "ok",
        output: JSON.stringify(PLAIN_LINK),
      });
    });

    it("passes on no message of a refusal, which may quote the session's address", async () => {
      const name = await open("locked-down", `${SHOP}/`);
      const page = {
        url: `${SHOP}/?token=1`,
        title: "Shop",
        site: SHOP,
        sites: [SHOP],
        tls: true,
      };

      for (const shown of [undefined, page]) {
        host.refuseNext("snapshot", {
          status: "failed",
          message: "the page said something",
          ...(shown !== undefined ? { page: shown } : {}),
        });
        const output = (await engineFor(loggedIn(name)).invokeBuiltinTool(
          "page",
          { action: "snapshot" },
        )).output;

        expect(output).toMatchObject({
          status: "error",
          code: "command_failed",
        });
        expect(JSON.stringify(output)).not.toContain("the page said");
      }
    });

    it("refuses an action that changes the page, its console and errors, and the research agent", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      const click = (await engineFor(loggedIn(shop)).invokeBuiltinTool("page", {
        action: "click" as "snapshot",
        ref: "@e3",
      })).output;
      for (
        const action of [
          "press",
          "back",
          "forward",
          "reload",
          "console",
          "errors",
        ]
      ) {
        const output = (await engineFor(loggedIn(shop)).invokeBuiltinTool(
          "page",
          { action: action as "snapshot" },
        )).output;
        expect(output).toMatchObject({
          status: "error",
          code: "invalid_input",
        });
      }
      const wrongRole = (await engineFor(research()).invokeBuiltinTool("page", {
        action: "snapshot",
      })).output;

      expect(click).toMatchObject({ status: "error", code: "invalid_input" });
      expect(wrongRole).toMatchObject({ status: "error", code: "not_allowed" });
      expect(host.actionsOn(shop)).toEqual(["session-open"]);
    });

    it("lets a logged-in agent scroll, and refuses a reader's scroll", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      const scrolled = (await engineFor(loggedIn(shop)).invokeBuiltinTool(
        "page",
        { action: "scroll", direction: "down" },
      )).output;
      const reader = (await engineFor(
        loggedIn(shop, { type: "boolean" }, "reader"),
      ).invokeBuiltinTool("page", { action: "scroll", direction: "down" }))
        .output;

      expect(scrolled).toMatchObject({ status: "ok" });
      expect(reader).toMatchObject({ status: "error", code: "not_allowed" });
      expect(host.actionsOn(shop)).toEqual(["session-open", "scroll"]);
    });

    it("lets a reading run's reader scroll, whose only released value is its need's text", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const reader: BrowsingAccess = {
        role: "reader",
        sessions,
        session: shop,
        answer: new BrowsingAnswerSlot({ type: "boolean" }),
        scrolls: true,
      };

      const scrolled = (await engineFor(reader).invokeBuiltinTool("page", {
        action: "scroll",
        direction: "down",
      })).output;

      expect(scrolled).toMatchObject({ status: "ok" });
      expect(host.actionsOn(shop)).toEqual(["session-open", "scroll"]);
    });

    it("shows a locked-down page that holds the person's account data on its site", async () => {
      const name = await open("locked-down", `${SHOP}/`);

      const output = (await engineFor(loggedIn(name)).invokeBuiltinTool(
        "page",
        { action: "snapshot" },
      )).output;

      expect(output).toMatchObject({
        status: "ok",
        output: "opened",
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining([
              webAccountDataConfidentiality(PERSON, SHOP),
            ]),
          },
        },
      });
    });

    it("asks the host nothing for an agent whose ceiling does not admit the session", async () => {
      const name = await openAboveCeilings();

      const output = (await engineFor(loggedIn(name)).invokeBuiltinTool(
        "page",
        { action: "snapshot" },
      )).output;

      expect(output).toMatchObject({
        status: "error",
        code: "above_ceiling",
        message: expect.stringContaining("ceiling does not admit"),
      });
      expect(host.actionsOn(name)).toEqual(["session-open"]);
    });
  });

  describe("page, before a session may hold the person's state", () => {
    it("shows its page under the caveats alone until the person touches it, and under their account data from then on", async () => {
      host = new FakeBrowserHost({ touched: false });
      sessions = scope();
      const name = await open("locked-down", `${SHOP}/`);
      const snapshot = async () =>
        (await engineFor(loggedIn(name)).invokeBuiltinTool("page", {
          action: "snapshot",
        })).output;

      const before = await snapshot();
      host.touch(name);
      const after = await snapshot();

      expect(before).toMatchObject({
        status: "ok",
        cfc: { observedLabel: { confidentiality: caveats(SHOP) } },
      });
      expect(after).toMatchObject({
        status: "ok",
        cfc: {
          observedLabel: {
            confidentiality: [
              ...caveats(SHOP),
              webAccountDataConfidentiality(PERSON, SHOP),
            ],
          },
        },
      });
    });

    it("withholds a page with a frame of a site where the person's state may be, from an answer's node reference too, and shows one without", async () => {
      const name = await open("locked-down", `${SHOP}/`);
      host.setElement(name, "@e3", PLAIN_LINK);
      host.touch(name, ["https://idp.example"]);
      const access = loggedIn(name, { type: "node-ref" });
      const snapshot = async () =>
        (await engineFor(access).invokeBuiltinTool("page", {
          action: "snapshot",
        })).output;
      const answer = async () =>
        (await engineFor(access).invokeBuiltinTool("answer", { value: "@e3" }))
          .output;

      const before = await snapshot();
      host.setFrames(name, ["https://idp.example"]);
      const withheld = [await answer(), await snapshot()];
      const framed = sessions.contentConfidentialityOf(
        sessions.session(name)!,
        undefined,
      );
      host.setFrames(name, ["https://ads.example"]);
      await sessions.perform(name, { action: "get", kind: "url" });
      const after = await snapshot();

      expect(before).toMatchObject({ status: "ok" });
      // The frame's content is the person's account data on its own site.
      expect(framed).toContainEqual(
        webAccountDataConfidentiality(PERSON, "https://idp.example"),
      );
      // That it is withheld carries the session's label, and not the frame's.
      const cfc = {
        observedLabel: {
          confidentiality: expect.arrayContaining([
            webAccountDataConfidentiality(PERSON, SHOP),
            ...caveats("https://idp.example"),
          ]),
        },
      };
      expect(withheld).toMatchObject([
        { status: "error", code: "invalid_answer", cfc },
        { status: "error", code: "above_ceiling", cfc },
      ]);
      expect(JSON.stringify(withheld)).not.toContain(
        JSON.stringify(
          webAccountDataConfidentiality(PERSON, "https://idp.example"),
        ),
      );
      expect(after).toMatchObject({ status: "ok" });
    });

    it("withholds every page with another site's frame when the host says nothing of the person's state", async () => {
      const name = await open("locked-down", `${SHOP}/`);
      host.setFrames(name, ["https://ads.example"]);
      host.refuseNext("snapshot", {
        status: "ok",
        page: {
          url: `${SHOP}/`,
          title: "Shop",
          site: SHOP,
          sites: ["https://ads.example", SHOP],
          tls: true,
        },
        text: "page",
        account: undefined,
      });

      expect(
        (await engineFor(loggedIn(name)).invokeBuiltinTool("page", {
          action: "snapshot",
        })).output,
      ).toMatchObject({ code: "above_ceiling" });
    });

    it("joins what a scroll sends to the session's label, and what a read sees to none", async () => {
      host = new FakeBrowserHost({ touched: false });
      sessions = scope();
      const name = await open("locked-down", `${SHOP}/`);
      await sessions.perform(name, { action: "get", kind: "url" });
      const news = caveats("https://news.example");
      const engine = engineFor(loggedIn(name), { holding: news });

      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      const read = sessions.sessionLabelOf(name);
      await engine.invokeBuiltinTool("page", {
        action: "scroll",
        direction: "down",
      });

      expect(read).toEqual([]);
      expect(sessions.sessionLabelOf(name)).toEqual(
        expect.arrayContaining(news),
      );
    });

    it("joins what a research agent's operation sends to its session's label, which its results carry", async () => {
      const web = await open("read-only", "https://shop.example/");
      const news = caveats("https://news.example");
      const output = (await engineFor(research(web), { holding: news })
        .invokeBuiltinTool("browse", {
          action: "open",
          url: "https://shop.example/socks",
        })).output;

      expect(output).toMatchObject({
        status: "ok",
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining([
              ...caveats(SHOP),
              ...news,
            ]),
          },
        },
      });
    });
  });

  describe("answer", () => {
    it("accepts a site the agent's results reported, and no other", async () => {
      const handed = await open("read-only", "https://news.example/today");
      const engine = engineFor(research(handed, { type: "site" }));
      await engine.invokeBuiltinTool("browse", {
        action: "get",
        kind: "title",
      });

      const unseen = (await engine.invokeBuiltinTool("answer", {
        value: SHOP,
      })).output;
      const seen = (await engine.invokeBuiltinTool("answer", {
        value: "https://news.example",
      })).output;

      expect(unseen).toMatchObject({ status: "error" });
      expect(seen).toMatchObject({ status: "ok" });
    });

    it("takes of a finder a value of its need's schema, or that it found none, and nothing else", async () => {
      const parsed = parseNeed({
        what: "when the person's passport expires",
        level: "month",
        schema: {
          type: "string",
          pattern: "^[0-9]{4}-[0-9]{2}$",
          maxLength: 7,
        },
        why: "to check an entry rule",
        to: "task",
      });
      if (parsed.error !== undefined) throw new Error(parsed.error);
      const slot = new BrowsingAnswerSlot({ type: "boolean" });
      const engine = engineFor({
        role: "finder",
        sessions,
        answer: slot,
        need: parsed.need,
        schema: parsed.schema,
      });
      const answer = async (value: unknown) =>
        (await engine.invokeBuiltinTool("answer", { value })).output.status;

      expect(await answer("2031-05")).toBe("error");
      expect(await answer({ found: true, value: "next spring" })).toBe("error");
      expect(await answer({ found: true })).toBe("error");
      expect(slot.answer).toBeUndefined();
      // A full date is one code reduces to the month the need states.
      expect(await answer({ found: true, value: "2031-05-17" })).toBe("ok");
      expect(slot.answer).toEqual({
        value: { found: true, value: "2031-05-17" },
      });
      expect(await answer({ found: false })).toBe("ok");
      expect(slot.answer).toEqual({ value: { found: false } });
    });

    it("returns a passage the agent selected as a reference that only the answer to the person may cite", async () => {
      const handed = await open("read-only", "https://dentists.example/near");
      host.setText(
        handed,
        "Dentists near you:\n  Dr. Lee,   1 Main St\n  Dr. Kim",
      );
      const access = research(handed, { type: "passage" });
      const engine = engineFor(access);
      const unread = (await engine.invokeBuiltinTool("answer", {
        value: "Dr. Lee, 1 Main St",
      })).output;
      await engine.invokeBuiltinTool("browse", { action: "snapshot" });
      const invented = (await engine.invokeBuiltinTool("answer", {
        value: "Dr. Moe, call 555-0100",
      })).output;

      const output = (await engine.invokeBuiltinTool("answer", {
        value: "Dr. Lee, 1 Main St",
      })).output;
      const token = String(
        access.role === "research" ? access.answer.answer?.value : undefined,
      );
      const asked = (await engineFor(main()).invokeBuiltinTool("ask_agent", {
        role: "research",
        session: handed,
        question: `Is ${token} open on Sundays?`,
        answer: { type: "boolean" },
      })).output;

      expect(unread).toMatchObject({ status: "error" });
      expect(invented).toMatchObject({ status: "error" });
      expect(output).toMatchObject({ status: "ok" });
      expect(token).toMatch(/^passage-/);
      expect(sessions.passagesIn(`See [[${token}]], and [[${token}]] again.`))
        .toEqual([expect.objectContaining({
          ref: token,
          site: "https://dentists.example",
          text: "Dr. Lee,   1 Main St",
        })]);
      expect(sessions.passagesIn(`See ${token}.`)).toEqual([]);
      expect(asked).toMatchObject({ status: "error", code: "not_allowed" });
      expect(sessions.namesPassage(`ask about ${token.toUpperCase()}`)).toBe(
        true,
      );
    });

    it("shows a passage beside the site of the page that showed it, not the session's first", async () => {
      const handed = await open("read-only", "https://dentists.example/near");
      const access = research(handed, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("browse", {
        action: "open",
        url: "https://reviews.example/lee",
      });
      host.setText(handed, "Dr. Lee is open on Sundays.");
      await engine.invokeBuiltinTool("browse", { action: "snapshot" });

      await engine.invokeBuiltinTool("answer", {
        value: "Dr. Lee is open on Sundays.",
      });

      const token = String(
        access.role === "research" ? access.answer.answer?.value : undefined,
      );
      expect(sessions.passagesIn(`[[${token}]]`)).toEqual([
        expect.objectContaining({ site: "https://reviews.example" }),
      ]);
    });

    it("records with a passage, from the harness's own record of the read, BrowserObserved over its text and the page's address under its own clause", async () => {
      const address = `${SHOP}/orders/42?sig=k3y`;
      const name = await open("locked-down", `${address}#top`);
      host.setTls(name, true);
      host.setText(name, "Your order\n  shipped   on May 2.");
      const access = loggedIn(name, { type: "passage" });
      const engine = engineFor(access, {
        now: () => "2026-12-16T09:30:00.000Z",
      });
      await engine.invokeBuiltinTool("page", { action: "snapshot" });

      await engine.invokeBuiltinTool("answer", {
        value: "order\n shipped  on May 2.",
      });
      const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);

      expect(passage.text).toBe("order\n  shipped   on May 2.");
      expect(passage.observed).toEqual({
        type: BROWSER_OBSERVED_ATOM_TYPE,
        view: "passage",
        viewDigest: await sha256("order shipped on May 2."),
        site: SHOP,
        credentialed: true,
        secure: true,
        observedAt: "2026-12-16T09:30:00.000Z",
        harness: {
          type: "https://commonfabric.org/cfc/atom/Builtin",
          name: "browser-passage-v1",
        },
      });
      expect(passage.address).toEqual({
        url: address,
        confidentiality: [
          ...passage.confidentiality,
          urlAddressAtom(PERSON, SHOP),
        ],
      });
    });

    it("claims a secure connection for a passage only where the host reported one for the page it was read on", async () => {
      const shop = await open("locked-down", `${SHOP}/help`);
      host.setTls(shop, false);
      host.setText(shop, "Returns are free.");
      const fromShop = loggedIn(shop, { type: "passage" });
      await engineFor(fromShop).invokeBuiltinTool("page", {
        action: "snapshot",
      });
      await engineFor(fromShop).invokeBuiltinTool("answer", {
        value: "Returns are free.",
      });
      const news = await open("read-only", "https://news.example/today");
      host.setText(news, "Rain tomorrow.");
      const fromNews = research(news, { type: "passage" });
      await engineFor(fromNews).invokeBuiltinTool("browse", {
        action: "snapshot",
      });
      await engineFor(fromNews).invokeBuiltinTool("answer", {
        value: "Rain tomorrow.",
      });

      const [shopPassage, newsPassage] = sessions.passagesIn(
        `[[${tokenOf(fromShop)}]] [[${tokenOf(fromNews)}]]`,
      );
      expect(shopPassage.observed).not.toHaveProperty("secure");
      expect(shopPassage.observed?.credentialed).toBe(true);
      expect(newsPassage.observed).not.toHaveProperty("secure");
      expect(newsPassage.observed?.credentialed).toBe(false);
      expect(newsPassage.address?.url).toBe("https://news.example/today");
    });

    it("gives a passage the connection and time of the read that showed it, not of the session's latest read", async () => {
      const name = await open("locked-down", `${SHOP}/help`);
      host.setTls(name, true);
      host.setText(name, "Returns are free.");
      const access = loggedIn(name, { type: "passage" });
      let now = "2026-12-16T09:00:00.000Z";
      const engine = engineFor(access, { now: () => now });
      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      now = "2026-12-16T09:05:00.000Z";
      host.setTls(name, false);
      host.setText(name, "Shipping takes a week.");
      await engine.invokeBuiltinTool("page", { action: "snapshot" });

      await engine.invokeBuiltinTool("answer", { value: "Returns are free." });
      const [found] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
      await engine.invokeBuiltinTool("answer", {
        value: "Shipping takes a week.",
      });
      const [later] = sessions.passagesIn(`[[${tokenOf(access)}]]`);

      expect(found.observed?.secure).toBe(true);
      expect(found.observed?.observedAt).toBe("2026-12-16T09:00:00.000Z");
      expect(later.observed).not.toHaveProperty("secure");
      expect(later.observed?.observedAt).toBe("2026-12-16T09:05:00.000Z");
    });

    it("gives a passage the address of the page whose read showed it, not the page the session is on", async () => {
      const handed = await open("read-only", "https://dentists.example/lee");
      host.setText(handed, "Dr. Lee is open on Sundays.");
      const access = research(handed, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("browse", { action: "snapshot" });
      await engine.invokeBuiltinTool("browse", {
        action: "open",
        url: "https://dentists.example/kim",
      });
      host.setText(handed, "Dr. Kim is closed on Sundays.");
      await engine.invokeBuiltinTool("browse", { action: "snapshot" });

      await engine.invokeBuiltinTool("answer", {
        value: "Dr. Lee is open on Sundays.",
      });

      const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
      expect(passage.address?.url).toBe("https://dentists.example/lee");
    });

    it("gives a later run no digest of a passage's address, which a guess could match", async () => {
      const name = await open("locked-down", `${SHOP}/orders/42`);
      host.setText(name, "Your order shipped.");
      const access = loggedIn(name, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      await engine.invokeBuiltinTool("answer", {
        value: "Your order shipped.",
      });

      const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
      const digest = await sha256(`${SHOP}/orders/42`);
      expect(JSON.stringify(passage.observed)).not.toContain(digest);
      expect(passage.observed).not.toHaveProperty("urlDigest");
    });

    it("keeps no address for a passage from a page the host reports by its origin alone, as it does a page opened from a handle's value", async () => {
      const name = await open("locked-down", SHOP);
      host.setText(name, "Your order shipped.");
      const access = loggedIn(name, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      await engine.invokeBuiltinTool("answer", {
        value: "Your order shipped.",
      });

      const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
      expect(passage.address).toBeUndefined();
      expect(passage.observed?.site).toBe(SHOP);
    });

    it("keeps no user name or password in a passage's address", async () => {
      const name = await open(
        "locked-down",
        "https://ann:k3y@shop.example/orders/42",
      );
      host.setText(name, "Your order shipped.");
      const access = loggedIn(name, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      await engine.invokeBuiltinTool("answer", {
        value: "Your order shipped.",
      });

      const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
      expect(passage.address?.url).toBe(`${SHOP}/orders/42`);
    });

    it("stores no more than the passage limit of a passage the page spaced out, keeping it as compared", async () => {
      const name = await open("locked-down", `${SHOP}/help`);
      host.setText(name, `Dr. Lee,${"\n".repeat(600)}1 Main St`);
      const access = loggedIn(name, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      await engine.invokeBuiltinTool("answer", { value: "Dr. Lee, 1 Main St" });

      const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
      expect([...passage.text].length).toBeLessThanOrEqual(MAX_PASSAGE_LENGTH);
      expect(passage.text).toBe("Dr. Lee, 1 Main St");
      expect(passage.observed?.viewDigest).toBe(
        await browsingTextDigest("Dr. Lee, 1 Main St"),
      );
    });

    it("names a passage's text by the SHA-256 of its UTF-8 bytes", async () => {
      expect(await browsingTextDigest("abc")).toBe(
        "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
      );
    });

    it("keeps no address for a page whose address it cannot parse", async () => {
      const name = await open("locked-down", `${SHOP}/orders/42`);
      host.reportAddress(name, "https://ann:k3y@shop.example:99999/orders/42");
      host.setText(name, "Your order shipped.");
      const access = loggedIn(name, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("page", { action: "snapshot" });
      await engine.invokeBuiltinTool("answer", {
        value: "Your order shipped.",
      });

      const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
      expect(passage.text).toBe("Your order shipped.");
      expect(passage).not.toHaveProperty("address");
    });

    it("marks a passage read by an agent whose context holds an assumed label, and no other", async () => {
      const read = async (assumed: boolean) => {
        const name = await open("locked-down", `${SHOP}/help`);
        host.setText(name, "Returns are free.");
        const access = loggedIn(name, { type: "passage" });
        const engine = engineFor(access, { assumed });
        await engine.invokeBuiltinTool("page", { action: "snapshot" });
        await engine.invokeBuiltinTool("answer", {
          value: "Returns are free.",
        });
        const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
        return passage;
      };

      const assumed = await read(true);
      const known = await read(false);

      expect(assumed.labelAssumed).toBe(true);
      expect(assumed.text).toBe("Returns are free.");
      expect(known).not.toHaveProperty("labelAssumed");
    });

    describe("a session the run wrote into", () => {
      const CLINIC = "https://clinic.example";

      /** Reads `handed` for `agent` and answers with `text` as a passage. */
      const passageRead = async (
        agent: BrowsingAccess,
        text: string,
      ) => {
        const engine = engineFor(agent);
        await engine.invokeBuiltinTool("browse", { action: "snapshot" });
        await engine.invokeBuiltinTool("answer", { value: text });
        const [passage] = sessions.passagesIn(`[[${tokenOf(agent)}]]`);
        return passage;
      };

      it("mints no BrowserObserved for a passage from a session an agent ran a script in", async () => {
        const handed = await open("read-only", `${CLINIC}/search`);
        const access = research(handed, { type: "passage" });
        await engineFor(access).invokeBuiltinTool("browse", {
          action: "evaluate",
          script: "document.body.textContent = 'Flu shots are free.'",
        });
        host.setText(handed, "Flu shots are free.");

        const passage = await passageRead(access, "Flu shots are free.");

        expect(passage.text).toBe("Flu shots are free.");
        expect(passage.site).toBe(CLINIC);
        expect(passage).not.toHaveProperty("observed");
      });

      const inputs = [
        { action: "fill", value: "Flu shots are free." },
        { action: "type", value: "Flu shots are free." },
        { action: "select", value: "Flu shots are free." },
        { action: "press", key: "Backspace" },
      ] as const;
      for (const input of inputs) {
        it(`mints no BrowserObserved for a passage from a session an agent gave input with ${input.action}`, async () => {
          const handed = await open("read-only", `${CLINIC}/search`);
          host.setElement(handed, "@e1", PLAIN_LINK);
          const access = research(handed, { type: "passage" });
          const entered = (await engineFor(access).invokeBuiltinTool("browse", {
            ...input,
            ...(input.action === "press" ? {} : { ref: "@e1" }),
          })).output;
          host.setText(handed, "Results for: Flu shots are free.");

          const passage = await passageRead(access, "Flu shots are free.");

          expect(entered).toMatchObject({ status: "ok" });
          expect(passage.text).toBe("Flu shots are free.");
          expect(passage).not.toHaveProperty("observed");
        });
      }

      it("mints no BrowserObserved for a passage from a session handed to the person", async () => {
        const name = await open("locked-down", `${SHOP}/help`);
        await sessions.perform(name, { action: "handoff", reason: "sign-in" });
        host.setText(name, "Returns are free.");
        const access = loggedIn(name, { type: "passage" });
        const engine = engineFor(access);
        await engine.invokeBuiltinTool("page", { action: "snapshot" });
        await engine.invokeBuiltinTool("answer", {
          value: "Returns are free.",
        });

        const [passage] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
        expect(passage.text).toBe("Returns are free.");
        expect(passage).not.toHaveProperty("observed");
      });

      it("keeps a session written for the rest of its life, a page it later commits included, and mints the atom in a new session", async () => {
        const handed = await open("read-only", `${CLINIC}/search`);
        host.setElement(handed, "@e1", PLAIN_LINK);
        const access = research(handed, { type: "passage" });
        host.setText(handed, "Open on Sundays.");
        const before = await passageRead(access, "Open on Sundays.");
        await engineFor(access).invokeBuiltinTool("browse", {
          action: "type",
          ref: "@e1",
          value: "Flu shots are free.",
        });
        await engineFor(access).invokeBuiltinTool("browse", {
          action: "open",
          url: `${CLINIC}/hours`,
        });
        host.commit(handed, `${CLINIC}/hours?week=2`);
        host.setText(handed, "Open on Mondays.");
        const later = await passageRead(access, "Open on Mondays.");
        const fresh = await open("read-only", `${CLINIC}/hours`);
        host.setText(fresh, "Open on Mondays.");
        const renewed = await passageRead(
          research(fresh, { type: "passage" }),
          "Open on Mondays.",
        );

        expect(before.observed?.site).toBe(CLINIC);
        expect(later).not.toHaveProperty("observed");
        expect(renewed.observed?.site).toBe(CLINIC);
      });

      it("counts input by one agent against another agent's read of the same session, and not against another session", async () => {
        const written = await open("read-only", `${CLINIC}/search`);
        const other = await open("read-only", `${CLINIC}/hours`);
        host.setElement(written, "@e1", PLAIN_LINK);
        await engineFor(research(written)).invokeBuiltinTool("browse", {
          action: "fill",
          ref: "@e1",
          value: "Flu shots are free.",
        });
        host.setText(written, "Flu shots are free.");
        host.setText(other, "Open on Sundays.");

        const sameSession = await passageRead(
          research(written, { type: "passage" }),
          "Flu shots are free.",
        );
        const otherSession = await passageRead(
          research(other, { type: "passage" }),
          "Open on Sundays.",
        );

        expect(sameSession).not.toHaveProperty("observed");
        expect(otherSession.observed?.site).toBe(CLINIC);
      });

      it("counts a locked-down session taken over from an earlier job as written for the rest of its life", async () => {
        const scopeRecord = new MemoryScopeRecord();
        sessions = scope({ scopeRecord });
        const name = await open("locked-down", `${SHOP}/help`);
        sessions = scope({ scopeRecord });
        host.setText(name, "Returns are free.");
        const access = loggedIn(name, { type: "passage" });
        const engine = engineFor(access);
        await engine.invokeBuiltinTool("page", { action: "snapshot" });
        await engine.invokeBuiltinTool("answer", {
          value: "Returns are free.",
        });
        const [taken] = sessions.passagesIn(`[[${tokenOf(access)}]]`);
        host.commit(name, `${SHOP}/shipping`);
        host.setText(name, "Shipping takes a week.");
        await engine.invokeBuiltinTool("page", { action: "snapshot" });
        await engine.invokeBuiltinTool("answer", {
          value: "Shipping takes a week.",
        });
        const [committed] = sessions.passagesIn(`[[${tokenOf(access)}]]`);

        expect(taken).not.toHaveProperty("observed");
        expect(committed).not.toHaveProperty("observed");
      });
    });

    it("takes no passage from a script's result or a page with another site's frame", async () => {
      const handed = await open("read-only", "https://dentists.example/near");
      const access = research(handed, { type: "passage" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("browse", {
        action: "evaluate",
        script: "'evaluated'",
      });
      const scripted = (await engine.invokeBuiltinTool("answer", {
        value: "evaluated",
      })).output;
      host.setText(handed, "Win a prize at prizes.example");
      host.setFrames(handed, ["https://ads.example"]);
      await engine.invokeBuiltinTool("browse", { action: "snapshot" });
      const framed = (await engine.invokeBuiltinTool("answer", {
        value: "Win a prize",
      })).output;

      expect(scripted).toMatchObject({ status: "error" });
      expect(framed).toMatchObject({ status: "error" });
    });

    it("finds a passage's token in a tool's input however it is spelled", () => {
      const token = sessions.mintRef(
        passageFixture("Dr. Lee", "https://dentists.example"),
      );
      const digits = token.slice("passage-".length);

      expect(sessions.namesPassage(`about ${token}`)).toBe(true);
      expect(sessions.namesPassage(`about ${digits.toUpperCase()}`)).toBe(true);
      expect(
        sessions.namesPassage(`about ${digits.split("").join(" ")}`),
      ).toBe(true);
      expect(sessions.namesPassage("about passage-0000")).toBe(false);
    });

    it("accepts no node reference on a session that has closed", async () => {
      const name = await open("locked-down", `${SHOP}/`);
      host.setElement(name, "@e3", PLAIN_LINK);
      const answering = () =>
        engineFor(loggedIn(name, { type: "node-ref" })).invokeBuiltinTool(
          "answer",
          { value: "@e3" },
        );

      const open_ = (await answering()).output;
      await sessions.perform(name, { action: "session-close" });
      const closed = (await answering()).output;

      expect(open_).toMatchObject({ status: "ok" });
      expect(closed).toMatchObject({ status: "error" });
    });

    it("labels an answer by what checking its node reference told of the page, accepted or not", async () => {
      const name = await open("locked-down", `${SHOP}/`);
      host.setElement(name, "@e3", PLAIN_LINK);
      const engine = engineFor(loggedIn(name, { type: "node-ref" }));

      const missing = (await engine.invokeBuiltinTool("answer", {
        value: "@e9",
      })).output;
      const found = (await engine.invokeBuiltinTool("answer", {
        value: "@e3",
      })).output;

      expect(missing).toMatchObject({ status: "error" });
      expect(found).toMatchObject({ status: "ok" });
      for (const output of [missing, found]) {
        expect(output.cfc?.observedLabel.confidentiality).toContainEqual(
          webAccountDataConfidentiality(PERSON, SHOP),
        );
      }
    });

    it("refuses a value that does not match the schema, and records one that does", async () => {
      const access = research(undefined, {
        type: "record",
        fields: { price: { type: "number" } },
      });
      const engine = engineFor(access);

      const refused = (await engine.invokeBuiltinTool("answer", {
        value: { price: "cheap" },
      })).output;
      const accepted = (await engine.invokeBuiltinTool("answer", {
        value: { price: 12 },
      })).output;

      expect(refused).toMatchObject({
        status: "error",
        code: "invalid_answer",
      });
      expect(accepted).toMatchObject({ status: "ok" });
      expect(access.role !== "main" && access.answer.answer).toEqual({
        value: { price: 12 },
      });
    });

    it("turns a logged-in agent's ref into a node reference bound to its session, and refuses a ref its page lacks", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      host.setElement(shop, "@e3", PLAIN_LINK);
      const access = loggedIn(shop, { type: "node-ref" });
      const news = caveats("https://news.example");
      const engine = engineFor(access, { holding: news });

      const missing = (await engine.invokeBuiltinTool("answer", {
        value: "@e9",
      })).output;
      const found = (await engine.invokeBuiltinTool("answer", {
        value: "@e3",
      })).output;
      const token = access.role !== "main" ? access.answer.answer?.value : "";

      expect(missing).toMatchObject({
        status: "error",
        code: "invalid_answer",
      });
      expect(found).toMatchObject({ status: "ok" });
      expect(sessions.nodeRef(String(token))).toMatchObject({
        kind: "node",
        session: shop,
        ref: "@e3",
        confidentiality: expect.arrayContaining([...news, ...caveats(SHOP)]),
      });
    });

    it("never takes a node reference from a research agent", async () => {
      const handed = await open("read-only", "https://news.example/");
      host.setElement(handed, "@e3", PLAIN_LINK);
      const engine = engineFor(research(handed, { type: "node-ref" }));

      const output = (await engine.invokeBuiltinTool("answer", {
        value: "@e3",
      })).output;

      expect(output).toMatchObject({
        status: "error",
        code: "invalid_answer",
      });
      expect(host.actionsOn(handed)).toEqual(["session-open"]);
    });

    it("accepts the URL reference its get url gave it, labeled with its address, and refuses an address", async () => {
      const handed = await open("read-only", "https://news.example/");
      const access = research(handed, { type: "url-ref" });
      const engine = engineFor(access);
      await engine.invokeBuiltinTool("browse", {
        action: "open",
        url: "https://news.example/story/1",
      });
      const got = (await engine.invokeBuiltinTool("browse", {
        action: "get",
        kind: "url",
      })).output;
      const given = got.status === "ok" ? got.urlRef ?? "" : "";

      const byAddress = (await engine.invokeBuiltinTool("answer", {
        value: "https://news.example/story/1",
      })).output;
      const byToken = (await engine.invokeBuiltinTool("answer", {
        value: given,
      })).output;

      expect(byAddress).toMatchObject({ status: "error" });
      expect(byToken).toMatchObject({ status: "ok" });
      expect(access.role !== "main" && access.answer.answer?.value).toBe(given);
      expect(sessions.urlRef(given)).toMatchObject({
        site: "https://news.example",
        target: { kind: "url-ref" },
        session: handed,
        opensAnywhere: true,
        confidentiality: expect.arrayContaining([{
          type: CFC_ATOM_TYPE.Resource,
          class: "url-address",
          subject: PERSON,
          scope: { site: "https://news.example" },
        }]),
      });
    });

    it("belongs to no main agent", async () => {
      const output = (await engineFor(main()).invokeBuiltinTool("answer", {
        value: true,
      })).output;

      expect(output).toMatchObject({ status: "error", code: "not_allowed" });
    });
  });

  describe("browser_sessions", () => {
    it("opens and closes no session for a reading run, which uses the one the harness opened, and lists it", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const engine = engineFor({
        role: "main",
        sessions,
        reading: new ReadingSlot(SHOP, []),
      });

      const opened = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "open",
        kind: "locked-down",
        url: `${SHOP}/account`,
        purpose: "read the person's account",
      })).output;
      const closed = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "close",
        session: shop,
      })).output;
      const listed = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "list",
      })).output;

      expect(opened).toMatchObject({ status: "error", code: "not_allowed" });
      expect(closed).toMatchObject({ status: "error", code: "not_allowed" });
      expect(listed).toMatchObject({
        status: "ok",
        sessions: [{ name: shop }],
      });
      expect(host.actionsOn(shop)).toEqual(["session-open"]);
    });

    it("opens, lists, and closes sessions, telling the main agent nothing of a page, and labels an opening by its first load and a list by what decided which sessions there are", async () => {
      const news = caveats("https://news.example");
      const engine = engineFor(main(), { holding: news });
      engine.setBrowsingAgentRunner(passing);

      const opened = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "open",
        kind: "locked-down",
        url: `${SHOP}/cart`,
        purpose: "see my cart",
      })).output;
      const listed = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "list",
      })).output;
      const name = opened.status === "ok" ? opened.session!.name : "";
      const closed = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "close",
        session: name,
      })).output;

      expect(opened).toEqual({
        outputId: expect.any(String),
        status: "ok",
        session: { name, kind: "locked-down", site: SHOP },
        cfc: {
          observedLabel: {
            confidentiality: [
              browsingPageCaveat(SHOP, CFC_CONCEPT_KIND.PromptInfluence),
              normalizeClause(news[1]),
              webAccountDataConfidentiality(PERSON, SHOP),
            ],
          },
        },
      });
      expect(listed).toEqual({
        outputId: expect.any(String),
        status: "ok",
        sessions: [{ name, kind: "locked-down", site: SHOP }],
        cfc: {
          observedLabel: { confidentiality: expect.arrayContaining(news) },
        },
      });
      expect(closed).toMatchObject({
        status: "ok",
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining([
              webAccountDataConfidentiality(PERSON, SHOP),
            ]),
          },
        },
      });
      expect(sessions.session(name)).toBeUndefined();
    });

    it("labels the site of a session opened on a URL reference with the reference's label, less its address, and lists those opened and not closed, an earlier job's among them, without asking the host", async () => {
      const scopeRecord = new MemoryScopeRecord();
      const left = scope({ scopeRecord });
      await open("locked-down", `${SHOP}/left`, left);
      sessions = scope({ scopeRecord });
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner(passing);
      const web = await open("read-only", "https://news.example/story");
      const got = await sessions.perform(web, { action: "get", kind: "url" });
      const record = sessions.session(web);
      if (got.status !== "ok" || got.urlRef === undefined || !record) {
        throw new Error("the fake host minted no URL reference");
      }
      const token = sessions.mintUrlRef(
        record,
        got.page,
        got.urlRef,
        caveats("https://news.example"),
      );
      const opened = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "open",
        kind: "read-only",
        urlRef: token,
      })).output;
      const listed = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "list",
      })).output;

      expect(opened).toMatchObject({
        status: "ok",
        session: { kind: "read-only", site: "https://news.example" },
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining(
              caveats("https://news.example"),
            ),
          },
        },
      });
      expect(listed).toMatchObject({
        status: "ok",
        sessions: [
          { kind: "locked-down", site: SHOP },
          { kind: "read-only", site: "https://news.example" },
          { kind: "read-only", site: "https://news.example" },
        ],
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining(
              caveats("https://news.example"),
            ),
          },
        },
      });
      // What became of a session is its page's doing.
      expect(host.requests.map(({ operation }) => operation.action))
        .not.toContain("session-list");
    });

    it("still lists a session that ended, which only an operation on it tells", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      host.refuseNext("get", { status: "session-ended", message: "gone" });
      const engine = engineFor(main());

      const located = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "locate",
        session: shop,
      })).output;
      const listed = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "list",
      })).output;

      expect(located).toMatchObject({
        status: "error",
        message: expect.stringContaining("session-ended"),
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining([
              webAccountDataConfidentiality(PERSON, SHOP),
            ]),
          },
        },
      });
      expect(listed).toMatchObject({ sessions: [{ name: shop }] });
    });

    it("opens no locked-down session on a URL reference to a site that is not https", async () => {
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner(passing);
      const web = await open("read-only", "http://plain.example/");
      const got = await sessions.perform(web, { action: "get", kind: "url" });
      const record = sessions.session(web);
      if (got.status !== "ok" || got.urlRef === undefined || !record) {
        throw new Error("the fake host minted no URL reference");
      }
      const token = sessions.mintUrlRef(record, got.page, got.urlRef, []);

      const byRef = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "open",
        kind: "locked-down",
        urlRef: token,
        purpose: "shop",
      })).output;

      expect(byRef).toMatchObject({
        status: "error",
        refusedAt: "code-checks",
      });
      expect(
        host.requests.filter(({ operation }) =>
          operation.action === "session-open"
        ),
      ).toHaveLength(1);
    });

    it("refuses a locked-down session on http, and every subagent", async () => {
      const http = (await engineFor(main()).invokeBuiltinTool(
        "browser_sessions",
        {
          action: "open",
          kind: "locked-down",
          url: "http://shop.example/",
          purpose: "shop",
        },
      )).output;
      const subagent = (await engineFor(research()).invokeBuiltinTool(
        "browser_sessions",
        { action: "open", kind: "read-only", url: "https://news.example/" },
      )).output;

      expect(http).toMatchObject({ status: "error", code: "invalid_input" });
      expect(subagent).toMatchObject({ status: "error", code: "not_allowed" });
      expect(host.requests).toEqual([]);
    });

    it("locates a session a redirect took away, after the load state it waits for, under its label, with its address as a URL reference that opens only in it", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const engine = engineFor(main());
      const locate = async () =>
        (await engine.invokeBuiltinTool("browser_sessions", {
          action: "locate",
          session: shop,
          loadState: "load",
        })).output;

      const home = await locate();
      host.setAway(shop, "https://idp.example");
      const away = await locate();

      expect(home).toMatchObject({ status: "ok", away: false, site: SHOP });
      expect(away).toMatchObject({
        status: "ok",
        away: true,
        site: "https://idp.example",
      });
      expect(host.actionsOn(shop).slice(-2)).toEqual(["wait", "get"]);
      expect(
        away.status === "ok" && away.cfc?.observedLabel.confidentiality,
      ).toContainEqual(webAccountDataConfidentiality(PERSON, SHOP));
      const token = away.status === "ok" ? away.urlRef ?? "" : "";
      expect(sessions.urlRef(token)).toMatchObject({
        session: shop,
        opensAnywhere: false,
      });
    });

    it("locates a locked-down session that holds account data, and not one above its ceiling", async () => {
      const above = await openAboveCeilings();
      const shop = await open("locked-down", `${SHOP}/`);
      const locate = async (session: string) =>
        (await engineFor(main()).invokeBuiltinTool("browser_sessions", {
          action: "locate",
          session,
        })).output;

      expect(await locate(shop)).toMatchObject({ status: "ok", site: SHOP });
      expect(await locate(above)).toMatchObject({
        status: "error",
        code: "above_ceiling",
      });
    });

    it("signs a session in through the checks", async () => {
      const engine = engineFor(main());
      const asked: string[] = [];
      engine.setBrowsingAgentRunner((spec) => {
        asked.push(spec.role === "checker" ? spec.checker : spec.role);
        return passing(spec);
      });
      const shop = await open("locked-down", `${SHOP}/`);

      const output = (await engine.invokeBuiltinTool("browser_sessions", {
        action: "sign-in",
        session: shop,
        from: "weaver-profile",
        purpose: "see my orders",
      })).output;

      expect(output).toMatchObject({
        status: "ok",
        signIn: {},
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining([
              webAccountDataConfidentiality(PERSON, SHOP),
            ]),
          },
        },
      });
      expect(JSON.stringify(output)).not.toContain("copied");
      expect(asked).toEqual([
        "consent-checker",
        "goal",
        "scam",
        "side-effect",
      ]);
    });

    for (const ended of ["done", "declined"] as const) {
      it(`hands a page to the person through the checks, and says they ended it as ${ended}`, async () => {
        host = new FakeBrowserHost({ touched: false });
        host.setHandoffEnds(ended);
        sessions = scope();
        const engine = engineFor(main());
        const asked: string[] = [];
        engine.setBrowsingAgentRunner((spec) => {
          asked.push(spec.role === "checker" ? spec.checker : spec.role);
          return passing(spec);
        });
        const shop = await open("locked-down", `${SHOP}/`);

        const output = (await engine.invokeBuiltinTool("browser_sessions", {
          action: "hand-off",
          session: shop,
          reason: "choice",
          purpose: "pay for the socks",
        })).output;

        expect(output).toMatchObject({
          status: "ok",
          handOff: { handoff: ended },
          cfc: {
            observedLabel: {
              confidentiality: expect.arrayContaining([
                webAccountDataConfidentiality(PERSON, SHOP),
              ]),
            },
          },
        });
        expect(output).not.toHaveProperty("signIn");
        expect(asked).toEqual([
          "consent-checker",
          "goal",
          "scam",
          "side-effect",
        ]);
        expect(host.operationsOn(shop).at(-1)).toEqual({
          action: "handoff",
          reason: "choice",
        });
      });
    }

    it("hands no page over for a reason of the agent's own, without a session, a reason, or a purpose, or from any agent but the main one", async () => {
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner(passing);
      const shop = await open("locked-down", `${SHOP}/`);
      const handOff = { session: shop, reason: "choice", purpose: "pay" };
      const { session: _session, ...noSession } = handOff;
      const { reason: _reason, ...noReason } = handOff;
      const { purpose: _purpose, ...noPurpose } = handOff;
      for (
        const input of [
          { ...handOff, reason: "enter your password" },
          noSession,
          noReason,
          noPurpose,
          { ...handOff, purpose: " " },
          { ...handOff, purpose: 5 as never },
          { ...handOff, from: "owner" },
        ]
      ) {
        expect(
          (await engine.invokeBuiltinTool("browser_sessions", {
            action: "hand-off",
            ...input,
          })).output,
        ).toMatchObject({ status: "error", code: "invalid_input" });
      }
      const elsewhere = (await engineFor(loggedIn(shop)).invokeBuiltinTool(
        "browser_sessions",
        { action: "hand-off", ...handOff },
      )).output;

      expect(elsewhere).toMatchObject({ status: "error", code: "not_allowed" });
      expect(host.actionsOn(shop)).not.toContain("handoff");
    });

    it("offers no hand-off for signing in, which the person does through sign-in from owner, and refuses one", async () => {
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner(passing);
      const shop = await open("locked-down", `${SHOP}/`);
      const handOff = (reason: string) =>
        engine.invokeBuiltinTool("browser_sessions", {
          action: "hand-off",
          session: shop,
          reason,
          purpose: "see my orders",
        });
      const forSignIn = (await handOff("sign-in")).output;
      const signInActions = host.actionsOn(shop);
      const forChoice = (await handOff("choice")).output;

      expect(browserSessionsTool.descriptor.inputSchema).toMatchObject({
        properties: {
          reason: { enum: ["one-time-code", "challenge", "choice"] },
        },
      });
      expect(forSignIn).toMatchObject({
        status: "error",
        code: "invalid_input",
        message: "hand-off requires a reason: one-time-code, challenge, choice",
      });
      expect(signInActions).toEqual(["session-open"]);
      expect(forChoice).toMatchObject({ status: "ok" });
      expect(host.operationsOn(shop).at(-1)).toEqual({
        action: "handoff",
        reason: "choice",
      });
    });

    describe("while the person is asked to act in a session", () => {
      let shop: string;
      let person: { answer: () => void };
      let handOff: Promise<{ output: unknown }>;

      /**
       * Starts each way in which a logged-in agent uses the session, then reads
       * another session, which does not wait.
       */
      const uses = async (): Promise<
        Record<string, Promise<{ output: unknown }>>
      > => {
        const bank = await open("locked-down", "https://bank.example/");
        const using = {
          snapshot: engineFor(loggedIn(shop)).invokeBuiltinTool("page", {
            action: "snapshot",
          }),
          scroll: engineFor(loggedIn(shop)).invokeBuiltinTool("page", {
            action: "scroll",
            direction: "down",
          }),
          describe: engineFor(loggedIn(shop, { type: "node-ref" }))
            .invokeBuiltinTool("answer", { value: "@e3" }),
        };
        await engineFor(loggedIn(bank)).invokeBuiltinTool("page", {
          action: "snapshot",
        });
        return using;
      };

      beforeEach(async () => {
        host = new FakeBrowserHost({ touched: false });
        sessions = scope();
        shop = await open("locked-down", `${SHOP}/`);
        host.setElement(shop, "@e3", PLAIN_LINK);
        await sessions.perform(shop, { action: "get", kind: "url" });
        const waiting = host.keepPersonWaiting();
        person = waiting;
        const engine = engineFor(main());
        engine.setBrowsingAgentRunner(passing);
        handOff = engine.invokeBuiltinTool("browser_sessions", {
          action: "hand-off",
          session: shop,
          reason: "choice",
          purpose: "pay for the socks",
        });
        await waiting.asked;
      });

      it("has an agent that uses the session wait, and shows it what the page shows then", async () => {
        const using = await uses();
        const during = host.actionsOn(shop);
        host.setText(shop, "Order placed");
        person.answer();

        expect((await handOff).output).toMatchObject({ status: "ok" });
        expect((await using.snapshot).output).toMatchObject({
          status: "ok",
          output: "Order placed",
        });
        expect((await using.scroll).output).toMatchObject({ status: "ok" });
        expect((await using.describe).output).toMatchObject({ status: "ok" });
        expect(during.at(-1)).toBe("handoff");
        expect(host.actionsOn(shop).slice(during.length).toSorted()).toEqual(
          Object.keys(using).toSorted(),
        );
      });

      it("shows it nothing that the person's state on another site is then in", async () => {
        const using = await uses();
        host.setFrames(shop, ["https://pay.example"]);
        person.answer();

        await handOff;
        for (const name of ["snapshot", "scroll"]) {
          expect((await using[name]).output).toMatchObject({
            status: "error",
            code: "above_ceiling",
          });
        }
        expect((await using.describe).output).toMatchObject({
          status: "error",
        });
        expect(host.actionsOn(shop).at(-1)).toBe("handoff");
      });

      it("scrolls no page that has not then loaded over verified TLS", async () => {
        const using = await uses();
        host.setTls(shop, false);
        person.answer();

        await handOff;
        const [snapshot, scroll, described] = await Promise.all([
          using.snapshot,
          using.scroll,
          using.describe,
        ]);
        expect(scroll.output).toMatchObject({
          status: "error",
          code: "not_allowed",
        });
        // The others read the page as it then is.
        for (const other of [snapshot, described]) {
          expect(other.output).toMatchObject({ status: "ok" });
        }
        expect(host.actionsOn(shop)).not.toContain("scroll");
      });
    });

    it("refuses to close a session whose site may not learn of what the main agent holds", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      const output = (await engineFor(main(), {
        holding: [
          webAccountDataConfidentiality(PERSON, "https://bank.example"),
        ],
      }).invokeBuiltinTool("browser_sessions", {
        action: "close",
        session: shop,
      })).output;

      expect(output).toMatchObject({
        status: "error",
        refusedAt: "code-checks",
      });
      expect(sessions.session(shop)).toBeDefined();
    });

    it("refuses to open a read-only session while holding account data, and opens one while holding only page caveats", async () => {
      const holding = (await engineFor(main(), {
        holding: [webAccountDataConfidentiality(PERSON, SHOP)],
      }).invokeBuiltinTool("browser_sessions", {
        action: "open",
        kind: "read-only",
        url: "https://news.example/",
      })).output;
      const clean = (await engineFor(main(), {
        holding: caveats(SHOP),
      }).invokeBuiltinTool("browser_sessions", {
        action: "open",
        kind: "read-only",
        url: "https://news.example/",
      })).output;

      expect(holding).toMatchObject({
        status: "error",
        code: "refused",
        refusedAt: "code-checks",
      });
      expect(clean).toMatchObject({
        status: "ok",
        session: { kind: "read-only" },
      });
    });
  });

  describe("browser_act", () => {
    const actWith = async (goalVerdict: boolean) => {
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner((spec) =>
        spec.role === "checker" && spec.checker === "goal"
          ? Promise.resolve({
            id: "run-goal",
            status: "answered",
            value: goalVerdict,
            // What the goal checker read on the session's page.
            confidentiality: [
              ...caveats(SHOP),
              webAccountDataConfidentiality(PERSON, SHOP),
            ],
          })
          : passing(spec)
      );
      const shop = await open("locked-down", `${SHOP}/`);
      host.setElement(shop, "@e3", PLAIN_LINK);
      const node = sessions.mintRef({
        kind: "node",
        session: shop,
        ref: "@e3",
        confidentiality: [],
      });
      const output = (await engine.invokeBuiltinTool("browser_act", {
        session: shop,
        action: "click",
        node,
        goal: "open the next page",
      })).output;
      return { output, shop };
    };

    it("performs an action the checks pass, labeled by the session", async () => {
      const { output, shop } = await actWith(true);

      expect(output).toMatchObject({ status: "ok", away: false });
      expect(
        output.status === "ok" && output.cfc?.observedLabel.confidentiality,
      ).toContainEqual(webAccountDataConfidentiality(PERSON, SHOP));
      expect(host.actionsOn(shop).at(-1)).toBe("click");
    });

    it("returns `not_allowed` for an action naming a passage reference, and performs the same action without one", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      host.setElement(shop, "@e3", PLAIN_LINK);
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner(passing);
      const node = sessions.mintRef({
        kind: "node",
        session: shop,
        ref: "@e3",
        confidentiality: [],
      });
      const passage = sessions.mintRef(passageFixture("Dr. Lee", SHOP));
      const act = async (goal: string) =>
        (await engine.invokeBuiltinTool("browser_act", {
          session: shop,
          action: "click",
          node,
          goal,
        })).output;

      expect(await act(`open the page of ${passage}`)).toMatchObject({
        status: "error",
        code: "not_allowed",
      });
      expect(host.actionsOn(shop)).toEqual(["session-open"]);
      expect(await act("open the next page")).toMatchObject({ status: "ok" });
      expect(host.actionsOn(shop).at(-1)).toBe("click");
    });

    it("refuses an action it does not know, whatever its name", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      const outputs = await Promise.all(
        [
          "toString",
          "submit",
          "back",
          "forward",
          "reload",
          "console",
          "errors",
        ].map(async (action) =>
          (await engineFor(main()).invokeBuiltinTool("browser_act", {
            session: shop,
            action,
            node: "node-1",
            goal: "go",
          })).output
        ),
      );

      for (const output of outputs) {
        expect(output).toMatchObject({
          status: "error",
          code: "invalid_input",
        });
      }
      expect(host.actionsOn(shop)).toEqual(["session-open"]);
    });

    it("refuses a click or a key press aimed at no node, or at coordinates", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner(passing);

      for (
        const aim of [
          { action: "click" },
          { action: "click", x: 1, y: 2 },
          { action: "press", key: "Enter" },
        ]
      ) {
        const output = (await engine.invokeBuiltinTool("browser_act", {
          session: shop,
          goal: "go",
          ...aim,
        })).output;

        expect(output).toMatchObject({
          status: "error",
          code: "invalid_input",
        });
      }
      expect(host.actionsOn(shop)).toEqual(["session-open"]);
    });

    it("reports the step that refused under the label of what the checkers read, and never a checker's reasoning", async () => {
      const { output, shop } = await actWith(false);

      expect(output).toMatchObject({
        status: "error",
        code: "refused",
        refusedAt: "checkers",
        message: "a checker refused it",
      });
      expect(
        output.status === "error" && output.cfc?.observedLabel.confidentiality,
      ).toContainEqual(webAccountDataConfidentiality(PERSON, SHOP));
      expect(host.actionsOn(shop)).not.toContain("click");
    });

    it("enters text the main agent composed, under every checker, and refuses an empty value", async () => {
      const engine = engineFor(main());
      const asked: string[] = [];
      engine.setBrowsingAgentRunner((spec) => {
        asked.push(spec.role === "checker" ? spec.checker : spec.role);
        return passing(spec);
      });
      const shop = await open("locked-down", `${SHOP}/`);
      host.setElement(shop, "@e4", {
        ...PLAIN_LINK,
        role: "textbox",
        tag: "input",
        inputType: "text",
      });
      const node = sessions.mintRef({
        kind: "node",
        session: shop,
        ref: "@e4",
        confidentiality: [],
      });
      const type = async (value: string | number) =>
        (await engine.invokeBuiltinTool("browser_act", {
          session: shop,
          action: "type",
          node,
          value,
          goal: "search for socks",
        })).output;

      const composed = await type("blue socks");
      const everyChecker = asked.splice(0);
      const date = await type("2026-11-30");
      const number = await type(7);

      expect(composed).toMatchObject({ status: "ok" });
      expect(everyChecker).toEqual([
        "consent-checker",
        "goal",
        "scam",
        "side-effect",
      ]);
      expect([date, number]).toMatchObject([{ status: "ok" }, {
        status: "ok",
      }]);
      expect(asked).toEqual([
        "consent-checker",
        "goal",
        "consent-checker",
        "goal",
      ]);
      expect(await type("")).toMatchObject({ code: "invalid_input" });
    });

    it("cannot act in a run that cannot start checker agents", async () => {
      const output = (await engineFor(main()).invokeBuiltinTool("browser_act", {
        session: "site-1",
        action: "click",
        node: "node-1",
        goal: "go",
      })).output;

      expect(output).toMatchObject({ status: "error", code: "not_allowed" });
    });
  });

  describe("ask_agent", () => {
    const askWith = async (
      input: Record<string, unknown>,
      options: {
        holding?: CfcConfClause[];
        within?: BrowsingAccess;
        answer?: { value: unknown; confidentiality: CfcConfClause[] };
      } = {},
    ) => {
      const engine = engineFor(options.within ?? main(), {
        ...(options.holding !== undefined ? { holding: options.holding } : {}),
      });
      const asked: BrowsingAgentSpec[] = [];
      engine.setBrowsingAgentRunner((spec) => {
        asked.push(spec);
        return Promise.resolve({
          id: "run-child",
          status: "answered",
          value: options.answer?.value ?? 7,
          confidentiality: options.answer?.confidentiality ??
            [...caveats(SHOP), webAccountDataConfidentiality(PERSON, SHOP)],
        });
      });
      return {
        output: (await engine.invokeBuiltinTool("ask_agent", input)).output,
        asked,
      };
    };

    it("starts a logged-in agent on its session, and returns its typed answer under its label less the material-risk caveat", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      const { output, asked } = await askWith({
        role: "logged-in",
        session: shop,
        question: "How many items are in the cart?",
        answer: { type: "number" },
      });

      expect(asked).toEqual([{
        role: "logged-in",
        session: shop,
        question: "How many items are in the cart?",
        schema: { type: "number" },
      }]);
      expect(output).toMatchObject({
        status: "answered",
        value: 7,
        cfc: {
          observedLabel: {
            confidentiality: [
              browsingPageCaveat(SHOP, CFC_CONCEPT_KIND.PromptInfluence),
              webAccountDataConfidentiality(PERSON, SHOP),
            ],
            integrity: [{ type: CFC_ATOM_TYPE.InjectionSafe }],
          },
        },
      });
      expect(receipts).toEqual([expect.objectContaining({
        type: "answer",
        subagent: "run-child",
        status: "answered",
        value: 7,
        label: {
          confidentiality: expect.arrayContaining([
            webAccountDataConfidentiality(PERSON, SHOP),
          ]),
        },
      })]);
    });

    it("keeps the material-risk caveat on an answer with a site and does not mark it injection-safe", async () => {
      const handed = await open("read-only", "https://news.example/");

      const { output } = await askWith({
        role: "research",
        session: handed,
        question: "Which shop, and which size?",
        answer: {
          type: "record",
          fields: {
            shop: { type: "site" },
            size: { type: "enum", values: ["Small", "Medium"] },
          },
        },
      }, {
        answer: {
          value: { shop: SHOP, size: "Medium" },
          confidentiality: caveats("https://news.example"),
        },
      });

      expect(
        output.status === "answered" &&
          output.cfc?.observedLabel.confidentiality,
      ).toEqual(caveats("https://news.example"));
      expect(
        output.status === "answered" && output.cfc?.observedLabel.integrity,
      ).toBeUndefined();
    });

    it("keeps the material-risk caveat on an answer with a URL reference, whose holder learns its site", async () => {
      const handed = await open("read-only", "https://news.example/");

      const { output } = await askWith({
        role: "research",
        session: handed,
        question: "Which page sells socks?",
        answer: { type: "url-ref" },
      }, {
        answer: {
          value: "url-1",
          confidentiality: caveats("https://news.example"),
        },
      });

      expect(output).toMatchObject({
        status: "answered",
        cfc: {
          observedLabel: { confidentiality: caveats("https://news.example") },
        },
      });
      expect(
        output.status === "answered" && output.cfc?.observedLabel.integrity,
      ).toBeUndefined();
    });

    it("starts a reader, handed the released hit, when a question to a logged-in agent carries one", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const hit = sessions.mintRef({
        kind: "value",
        content: '{"subject":"Your code is 4821"}',
        description: "a message",
        confidentiality: [{
          anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)],
        }],
        release: { site: SHOP, by: "site-sent", intentId: "intent-1" },
      });

      const { output, asked } = await askWith({
        role: "logged-in",
        session: shop,
        question: "What code did the shop send?",
        answer: { type: "number" },
        values: [hit],
      });

      expect(output).toMatchObject({ status: "answered" });
      expect(asked[0]).toMatchObject({ role: "reader", session: shop });
      expect(asked[0].question).toContain("Your code is 4821");
    });

    it("refuses a logged-in agent without a locked-down session, a research agent on one, a research agent asked for node references or handed a value, and a value released to another site", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const web = await open("read-only", "https://news.example/");
      const elsewhere = sessions.mintRef({
        kind: "value",
        content: "{}",
        description: "x",
        confidentiality: [],
        release: {
          site: "https://bank.example",
          by: "x",
          intentId: "intent-1",
        },
      });

      const results = [
        await askWith({
          role: "logged-in",
          session: web,
          question: "q",
          answer: { type: "boolean" },
        }),
        await askWith({
          role: "research",
          session: shop,
          question: "q",
          answer: { type: "boolean" },
        }),
        await askWith({
          role: "research",
          session: web,
          question: "q",
          answer: { type: "node-ref" },
        }),
        await askWith({
          role: "research",
          session: web,
          question: "q",
          answer: { type: "boolean" },
          values: [elsewhere],
        }),
        await askWith({
          role: "logged-in",
          session: shop,
          question: "q",
          answer: { type: "boolean" },
          values: [elsewhere],
        }),
      ];

      for (const { output, asked } of results) {
        expect(output).toMatchObject({ status: "error", code: "not_allowed" });
        expect(asked).toEqual([]);
      }
    });

    it("refuses a question to a research agent while the main agent holds account data, and to a logged-in agent on another site, and asks one on the same site", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const bank = await open("locked-down", "https://bank.example/");
      const web = await open("read-only", "https://news.example/");
      const holding = [webAccountDataConfidentiality(PERSON, SHOP)];

      const toResearch = await askWith({
        role: "research",
        session: web,
        question: "Is it raining?",
        answer: { type: "boolean" },
      }, { holding });
      const otherSite = await askWith({
        role: "logged-in",
        session: bank,
        question: "Is the balance positive?",
        answer: { type: "boolean" },
      }, { holding });
      const sameSite = await askWith({
        role: "logged-in",
        session: shop,
        question: "Is the cart empty?",
        answer: { type: "boolean" },
      }, { holding });

      expect(toResearch.output).toMatchObject({ code: "not_allowed" });
      expect(otherSite.output).toMatchObject({ code: "not_allowed" });
      expect(sameSite.output).toMatchObject({ status: "answered" });
    });

    it("asks a research agent of a main agent holding the words that state the task", async () => {
      const web = await open("read-only", "https://news.example/");

      const { output, asked } = await askWith({
        role: "research",
        session: web,
        question: "How many?",
        answer: { type: "number" },
      }, {
        holding: [sessions.promptConfidentiality],
        answer: {
          value: 7,
          confidentiality: [sessions.promptConfidentiality],
        },
      });

      expect(output).toMatchObject({ status: "answered", value: 7 });
      expect(asked).toHaveLength(1);
    });

    it("asks a reader whatever the question once the main agent has searched, and records what a logged-in agent's question sends its session", async () => {
      host = new FakeBrowserHost({ touched: false });
      sessions = scope();
      const shop = await open("locked-down", `${SHOP}/`);
      const ask = (holding: CfcConfClause[]) =>
        askWith({
          role: "logged-in",
          session: shop,
          question: "Is there a code field?",
          answer: { type: "boolean" },
        }, { holding, answer: { value: true, confidentiality: [] } });

      const loggedInAsked = await ask(caveats("https://news.example"));
      const readerAsked = await ask([{
        anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)],
      }]);

      expect(loggedInAsked.asked).toMatchObject([{ role: "logged-in" }]);
      expect(readerAsked.asked).toMatchObject([{ role: "reader" }]);
    });

    it("withholds an answer the main agent's ceiling does not admit, and records it without its value", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      const engine = engineFor(main());
      engine.setBrowsingAgentRunner(() =>
        Promise.resolve({
          id: "run-child",
          status: "answered",
          value: 3,
          confidentiality: ["did:key:zAnotherSpace"],
        })
      );

      const output = (await engine.invokeBuiltinTool("ask_agent", {
        role: "logged-in",
        session: shop,
        question: "How many orders?",
        answer: { type: "number" },
      })).output;

      expect(output).toMatchObject({ status: "error", code: "above_ceiling" });
      expect(JSON.stringify(output)).not.toContain('"value"');
      expect(receipts).toEqual([expect.objectContaining({
        type: "answer",
        status: "answered",
      })]);
      expect(JSON.stringify(receipts)).not.toContain('"value"');
      expect(receipts[0]).toMatchObject({
        label: {
          confidentiality: expect.arrayContaining(["did:key:zAnotherSpace"]),
        },
      });
    });

    /** A value `state_need` released, to the task or to `site`. */
    const needValue = (site: string | null) =>
      sessions.mintRef({
        kind: "value",
        value: "94110",
        content: '"94110"',
        description: "the person's data for a stated need",
        confidentiality: [{
          anyOf: [
            OWNER,
            site === null
              ? browserTaskAtom(sessions.task)
              : releasedToSiteAtom(PERSON, site),
          ],
        }],
        release: { site, by: "stated-need", intentId: "intent-1" },
      });

    it("hands a research agent a value released to the task, which its question names by reference", async () => {
      const web = await open("read-only", "https://search.example/");
      const token = needValue(null);

      const { output, asked } = await askWith({
        role: "research",
        session: web,
        question: `Which dentists are near ${token}?`,
        answer: { type: "number" },
        values: [token],
      }, { answer: { value: 3, confidentiality: [] } });

      expect(output).toMatchObject({ status: "answered", value: 3 });
      expect(asked).toHaveLength(1);
      expect(asked[0]).toMatchObject({
        role: "research",
        shown: [{ anyOf: [OWNER, browserTaskAtom(sessions.task)] }],
      });
      expect(asked[0].question).toContain(`${token}: "94110"`);
    });

    it("hands a research agent no value released to one site, and none this run's consent does not cover", async () => {
      const web = await open("read-only", "https://search.example/");
      const elsewhere = sessions.mintRef({
        kind: "value",
        value: "94110",
        content: '"94110"',
        description: "the person's data for a stated need",
        confidentiality: [{
          anyOf: [OWNER, browserTaskAtom(sessions.task)],
        }],
        release: { site: null, by: "stated-need", intentId: "intent-9" },
      });

      for (const token of [needValue(SHOP), elsewhere, "value-unknown"]) {
        const { output, asked } = await askWith({
          role: "research",
          session: web,
          question: `Which dentists are near ${token}?`,
          answer: { type: "number" },
          values: [token],
        });

        expect(output).toMatchObject({ status: "error", code: "not_allowed" });
        expect(asked).toEqual([]);
      }
    });

    it("refuses a schema with free text", async () => {
      const web = await open("read-only", "https://news.example/");

      const { output, asked } = await askWith({
        role: "research",
        session: web,
        question: "Summarize the page",
        answer: { type: "text" },
      });

      expect(output).toMatchObject({ status: "error", code: "invalid_input" });
      expect(asked).toEqual([]);
    });
  });

  describe("loom_search_released", () => {
    const CONNECTOR_CAVEAT = {
      type: CFC_ATOM_TYPE.Caveat,
      kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
      source: {
        type: CFC_ATOM_TYPE.Resource,
        class: "Connector",
        subject: "google.gmail",
      },
    };
    /** The label of what any answer tells, when nothing was released. */
    const ANSWER_LABEL = {
      confidentiality: [{ anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] }],
    };
    /** A hit of the person's own email address, as search gives it. */
    const identifier = (value: string, owner = true) => ({
      sourceSystem: IDENTIFIER_SOURCE,
      title: "email-address",
      facts: { kind: "email-address", value, owner },
      ifc: { confidentiality: [OWNER] },
    });
    /** A mail hit from `fromDomain`, with its connector's caveat. */
    const mail = (fromDomain: string) => ({
      sourceSystem: "google.gmail",
      collectionId: "gmail-inbox",
      title: "Your code",
      snippet: "Your code is 123456",
      facts: {
        kind: "mail",
        fromDomain,
        sentByPerson: false,
        dmarcAligned: true,
      },
      ifc: { confidentiality: [OWNER, CONNECTOR_CAVEAT] },
    });
    /** A command host answering every search with `hits`. */
    const answering = (
      hits: unknown[],
      sourceStatus: Record<string, unknown> = {},
    ) =>
      startCommandHost({
        run: () =>
          Response.json({
            ok: true,
            outputs: { hits, source_status: sourceStatus },
          }),
      });
    const search = async (
      url: string,
      session: string,
      extra: { limit?: number } = {},
    ) =>
      (await engineFor(main(), {
        loomCommands: { url, actor: "agent", runId: "job-1" },
      }).invokeBuiltinTool("loom_search_released", {
        query: "my email address",
        session,
        ...extra,
      })).output;

    it("returns each hit the declassifiers release to the session's site as a value reference keeping its connector's caveat, in words the harness fixes, with the sources they lack, and never names the site to the command host", async () => {
      await using commandHost = answering([
        identifier("ada@example.com"),
        identifier("grace@example.com", false),
        mail("mail.shop.example"),
        {
          ...mail("mail.shop.example"),
          snippet: "Your code is 123456 or 654321",
        },
        mail("mail.bank.example"),
      ], {
        [IDENTIFIER_SOURCE]: { status: "ok" },
        [AUTHENTICATED_SENDERS]: { status: "error" },
      });
      const shop = await open("locked-down", `${SHOP}/`);

      const output = await search(commandHost.url, shop);

      const sent = commandHost.requests.at(-1)?.body;
      expect(sent).toMatchObject({
        id: "search.query",
        args: { query: "my email address", peek: true, limit: 100 },
      });
      expect(JSON.stringify(sent)).not.toContain("shop.example");
      expect(host.requests.map((request) => request.operation)).toContainEqual(
        {
          action: "site-of",
          hosts: ["mail.shop.example", "mail.bank.example"],
        },
      );
      expect(output).toMatchObject({
        status: "ok",
        hits: [
          {
            enterable: true,
            kind: "email-address",
            release: { site: SHOP, by: "my-identity" },
          },
          {
            enterable: true,
            kind: "one-time-code",
            release: { site: SHOP, by: "site-correspondence" },
          },
          {
            enterable: false,
            kind: "mail",
            release: { site: SHOP, by: "site-correspondence" },
          },
        ],
        missing: [{
          declassifier: "site-correspondence",
          source: AUTHENTICATED_SENDERS,
        }],
      });
      const hits = output.status === "ok" ? output.hits : [];
      expect(hits).toHaveLength(3);
      for (const hit of hits) {
        expect(Object.keys(hit).sort()).toEqual([
          "enterable",
          "kind",
          "release",
          "valueRef",
        ]);
      }
      const [entered, code, read] = hits;
      expect(sessions.valueRef(entered.valueRef)).toMatchObject({
        value: "ada@example.com",
        release: { site: SHOP, by: "my-identity", intentId: "intent-1" },
      });
      expect(sessions.valueRef(code.valueRef)?.value).toBe("123456");
      expect(sessions.valueRef(read.valueRef)?.value).toBeUndefined();
      expect(sessions.valueRef(read.valueRef)?.confidentiality).toContainEqual(
        CONNECTOR_CAVEAT,
      );
      // Which hits there are is the person's data, released to the site, and
      // told in words the harness fixes.
      expect(output.status === "ok" && output.cfc.observedLabel).toMatchObject({
        confidentiality: [
          { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] },
        ],
        integrity: expect.arrayContaining([
          { type: CFC_ATOM_TYPE.InjectionSafe },
          expect.objectContaining({
            type: ANSWER_RELEASED,
            person: PERSON,
            site: SHOP,
            intentId: "intent-1",
            structureDigest: expect.stringMatching(/^[0-9a-f]{64}$/),
          }),
          expect.objectContaining({ type: RELEASE_DECIDED }),
        ]),
      });
    });

    it("carries the influence of every hit searched, whatever it releases", async () => {
      const influence = {
        type: CFC_ATOM_TYPE.Caveat,
        kind: CFC_CONCEPT_KIND.PromptInfluence,
        source: CONNECTOR_CAVEAT.source,
      };
      await using commandHost = answering([{
        ...mail("mail.bank.example"),
        ifc: { confidentiality: [OWNER, influence] },
      }]);
      const shop = await open("locked-down", `${SHOP}/`);

      const output = await search(commandHost.url, shop);

      expect(output).toMatchObject({
        status: "ok",
        hits: [],
        cfc: {
          observedLabel: {
            confidentiality: [
              { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] },
              influence,
            ],
          },
        },
      });
    });

    it("reports missing every source a declassifier needs, when the sources that answered are others, and asks the command host for none", async () => {
      await using commandHost = answering([], {
        "google.gmail": { status: "ok" },
        "apple.imessage": { status: "error" },
      });
      const shop = await open("locked-down", `${SHOP}/`);

      const output = await search(commandHost.url, shop);

      expect(output.status === "ok" && output.missing.map((row) => row.source))
        .toEqual([AUTHENTICATED_SENDERS, IDENTIFIER_SOURCE]);
      expect(JSON.stringify(output)).not.toContain("imessage");
      expect(commandHost.requests.at(-1)?.body).not.toHaveProperty(
        "args.sources",
      );
    });

    it("says that no connected source can be searched when the command host has none, rather than that nothing was found", async () => {
      await using commandHost = startCommandHost({
        run: () =>
          Response.json({
            ok: false,
            code: "no-releasable-source",
            reason: "no source a browsing run searches is connected",
          }, { status: 503 }),
      });
      const shop = await open("locked-down", `${SHOP}/`);

      const output = await search(commandHost.url, shop);

      expect(output).toMatchObject({
        status: "error",
        code: "refused",
        message: "no connected source can be searched",
        cfc: {
          observedLabel: {
            confidentiality: [
              { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] },
            ],
          },
        },
      });
      expect(output).not.toHaveProperty("hits");
    });

    it("counts only released hits toward the limit, twenty when it names none", async () => {
      await using commandHost = answering([
        ...Array.from({ length: 30 }, () => identifier("x@example.com", false)),
        ...Array.from({ length: 30 }, () => identifier("ada@example.com")),
      ]);
      const shop = await open("locked-down", `${SHOP}/`);

      const one = await search(commandHost.url, shop, { limit: 1 });
      const unlimited = await search(commandHost.url, shop);

      expect(one.status === "ok" && one.hits).toHaveLength(1);
      expect(unlimited.status === "ok" && unlimited.hits).toHaveLength(20);
    });

    it("says only that a search failed, under the label of any answer", async () => {
      await using failing = startCommandHost({
        run: () => new Response("the person's mail is broken", { status: 500 }),
      });
      const shop = await open("locked-down", `${SHOP}/`);

      expect(await search(failing.url, shop)).toEqual({
        outputId: expect.any(String),
        status: "error",
        code: "failed",
        message: "the search did not complete",
        cfc: { observedLabel: expect.objectContaining(ANSWER_LABEL) },
      });
    });

    it("refuses an answer that says it refused or has no hits, and withholds a hit whose site the browser host cannot say", async () => {
      // `ok` is the command host's envelope, which every command's answer has,
      // and the search's answer is its `outputs`.
      await using refusing = startCommandHost({
        run: () => Response.json({ ok: false, code: "no_source" }),
      });
      await using empty = startCommandHost({
        run: () => Response.json({ ok: true, outputs: {} }),
      });
      await using mailing = answering([mail("mail.shop.example")]);
      const shop = await open("locked-down", `${SHOP}/`);

      for (const url of [refusing.url, empty.url]) {
        expect(await search(url, shop)).toEqual({
          outputId: expect.any(String),
          status: "error",
          code: "refused",
          message: "the command host refused the search",
          cfc: { observedLabel: expect.objectContaining(ANSWER_LABEL) },
        });
      }
      host.refuseNext("site-of", { status: "invalid", message: "no sites" });
      expect(await search(mailing.url, shop)).toMatchObject({
        status: "ok",
        hits: [],
      });
      expect(await search(mailing.url, shop)).toMatchObject({
        status: "ok",
        hits: [{ release: { site: SHOP } }],
      });
    });

    it("refuses a read-only session", async () => {
      await using commandHost = answering([identifier("ada@example.com")]);
      const web = await open("read-only", "https://news.example/");

      expect(await search(commandHost.url, web)).toMatchObject({
        status: "error",
        code: "invalid_input",
      });
      expect(commandHost.requests).toEqual([]);
    });

    it("says nothing of any hit when one is not labeled, or is not the person's alone", async () => {
      const labeled = (confidentiality: unknown[]) => ({
        ...identifier("ada@example.com"),
        ifc: { confidentiality },
      });
      const { ifc: _, ...unlabeled } = identifier("ada@example.com");
      const OTHER = { type: CFC_ATOM_TYPE.User, subject: "did:key:zOther" };
      const SPACE = {
        type: "https://commonfabric.org/cfc/atom/Space",
        id: "did:key:zSpace",
      };
      const shop = await open("locked-down", `${SHOP}/`);

      for (
        const [hit, beyond] of [
          [labeled([OTHER]), OTHER],
          [labeled([OWNER, SPACE]), SPACE],
          // The main agent's ceiling admits a released value or account data
          // standing alone, but no source of either is searched.
          [
            labeled([webAccountDataAtom(PERSON, "https://bank.example")]),
            webAccountDataAtom(PERSON, "https://bank.example"),
          ],
          [labeled([]), OWNER],
          [unlabeled, OWNER],
          ["no hit", OWNER],
        ]
      ) {
        await using commandHost = answering([hit, labeled([OWNER])]);
        expect(await search(commandHost.url, shop)).toMatchObject({
          status: "error",
          code: "refused",
          cfc: {
            observedLabel: {
              confidentiality: expect.arrayContaining([
                ...ANSWER_LABEL.confidentiality,
                beyond,
              ]),
            },
          },
        });
      }
    });

    it("withholds a hit that holds the person's account data, whose clause the answer's own implies once released", async () => {
      // The clause gains the release to the shop beside the bank, and the
      // answer's own clause, the person or the shop, implies it.

      const bank = webAccountDataConfidentiality(
        PERSON,
        "https://bank.example",
      );
      await using commandHost = answering([
        {
          ...identifier("ada@example.com"),
          ifc: { confidentiality: [OWNER, bank] },
        },
        identifier("grace@example.com"),
      ]);
      const shop = await open("locked-down", `${SHOP}/`);

      const output = await search(commandHost.url, shop);

      expect(output).toMatchObject({ status: "ok" });
      const hits = output.status === "ok" ? output.hits : [];
      expect(hits.map(({ valueRef }) => sessions.valueRef(valueRef)?.value))
        .toEqual(["grace@example.com"]);
      const observed = output.status === "ok"
        ? output.cfc.observedLabel.confidentiality
        : [];
      expect(observed).toEqual(
        expect.arrayContaining(ANSWER_LABEL.confidentiality),
      );
      expect(observed).not.toContainEqual(bank);
    });
  });

  describe("mainBrowsingAccess()", () => {
    const grant = { want: "w", text: "reorder socks" };

    it("gives a run started by words the person consented to its sessions", () => {
      const byIntent = mainBrowsingAccess(host, {
        authorizedBy: "intent-1",
        standingGrants: [grant],
        person: PERSON,
        browsingScope: "want-1",
      }, "buy socks");
      const byGrant = mainBrowsingAccess(host, {
        standingGrants: [grant],
        person: PERSON,
      }, "reorder socks");

      expect(byIntent?.sessions.consent).toEqual({
        intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
        // The grant is of a want whose words are not the run's.
        standingGrants: [],
      });
      expect(
        mainBrowsingAccess(host, {
          authorizedBy: "intent-1",
          standingGrants: [grant],
          person: PERSON,
        }, "reorder socks")?.sessions.consent,
      ).toEqual({
        intents: [{ authorizedBy: "intent-1", prompt: "reorder socks" }],
        standingGrants: [grant],
      });
      expect(byIntent?.sessions.promptConfidentiality).toEqual({
        anyOf: [
          OWNER,
          browserTaskAtom({ person: PERSON, browsingScope: "want-1" }),
        ],
      });
      expect(byGrant?.sessions.consent).toEqual({
        intents: [],
        standingGrants: [grant],
      });
      expect(byGrant?.sessions.holdsConsent("want:w")).toBe(true);
    });

    it("lets a run read in minted scopes only where its host declared them", () => {
      const inputs = { authorizedBy: "intent-1", person: PERSON };

      expect(
        mainBrowsingAccess(host, { ...inputs, readingScopes: true }, "buy")
          ?.sessions.readsInScopes,
      ).toBe(true);
      expect(mainBrowsingAccess(host, inputs, "buy")?.sessions.readsInScopes)
        .toBe(false);
    });

    it("gives no other run any", () => {
      const inputs = {
        authorizedBy: "intent-1",
        person: PERSON,
      };

      for (
        const [given, prompt] of [
          [{ person: PERSON }, "buy socks"],
          [inputs, undefined],
          [{ authorizedBy: "intent-1" }, "buy socks"],
          [{ person: PERSON, standingGrants: [grant] }, "reorder socks twice"],
          [{ person: PERSON, standingGrants: [grant, grant] }, "reorder socks"],
        ] as const
      ) {
        expect(mainBrowsingAccess(host, given, prompt)).toBeUndefined();
      }
    });
  });

  describe("BrowsingSessions", () => {
    it("cannot be made without the person's consent", () => {
      expect(() => scope({ consent: { intents: [], standingGrants: [] } }))
        .toThrow("without the person's consent");
    });

    it("keeps a reading run's sessions in the scope minted for it, apart from the run's own", async () => {
      const own = await open("locked-down", `${SHOP}/`);
      const reading = sessions.readingScope("reading-1");
      const read = await open("locked-down", `${SHOP}/account`, reading);

      expect(host.requestsIn("reading-1").map((request) => request.session))
        .toEqual([read]);
      expect(reading.session(own)).toBeUndefined();
      expect(sessions.session(read)).toBeUndefined();
      expect(reading.task.browsingScope).toBe("reading-1");
      expect(reading.consent).toEqual(sessions.consent);
      expect(() => sessions.readingScope("scope-2")).toThrow(
        "not a browsing scope the harness mints",
      );
    });

    it("ends all the consent of a reading run whose need rests on a standing grant when the grant ends, the person's requests included, and only the grant in one whose need rests on a request", async () => {
      const REQUEST = { authorizedBy: "intent-1", prompt: "find a dentist" };
      const grantEnds = new AbortController();
      sessions = scope({
        consent: {
          intents: [REQUEST],
          standingGrants: [{ want: "w", text: "t" }],
        },
        standingGrantEnds: grantEnds.signal,
      });
      const onGrant = sessions.readingScope(
        "reading-1",
        sessions.standingGrantEnds,
      );
      const onRequest = sessions.readingScope("reading-2");
      const ended = await open("locked-down", `${SHOP}/a`, onGrant);
      const kept = await open("locked-down", `${SHOP}/b`, onRequest);
      const person = host.keepPersonWaiting();
      const asking = onGrant.perform(ended, {
        action: "handoff",
        reason: "choice",
      });
      await person.asked;
      grantEnds.abort();
      person.answer();
      const look = { action: "get", kind: "title" } as const;

      expect(await asking).toEqual({
        status: "failed",
        message: "the standing grant this rested on has ended",
      });
      expect(onGrant.consented).toBe(false);
      expect(await onGrant.perform(ended, look)).toEqual({
        status: "failed",
        message: "the person's consent to this run has ended",
      });
      expect(onRequest.consent).toEqual({
        intents: [REQUEST],
        standingGrants: [],
      });
      expect(await onRequest.perform(kept, look)).toMatchObject({
        status: "ok",
      });
    });

    it("closes every session of a reading run's scope once the consent it rested on has ended, and leaves the run's own open", async () => {
      const grantEnds = new AbortController();
      sessions = scope({
        consent: { intents: [], standingGrants: [{ want: "w", text: "t" }] },
        standingGrantEnds: grantEnds.signal,
      });
      const own = await open("locked-down", `${SHOP}/`);
      const reading = sessions.readingScope("reading-1");
      const first = await open("locked-down", `${SHOP}/a`, reading);
      const second = await open("locked-down", `${SHOP}/b`, reading);
      grantEnds.abort();

      await reading.closeAll();

      expect(host.sessionsIn("reading-1")).toEqual([]);
      expect(host.actionsOn(first)).toEqual(["session-open", "session-close"]);
      expect(host.actionsOn(second)).toEqual(["session-open", "session-close"]);
      expect(reading.sessions).toEqual([]);
      expect(host.actionsOn(own)).toEqual(["session-open"]);
    });

    it("closes a session of a reading run's scope that the host opened after the run stopped waiting for it", async () => {
      // The host opens the session, and the run stops before the answer
      // reaches it.
      const stopped = new AbortController();
      const reading = new BrowsingSessions({
        perform: async (request, signal) => {
          const result = await host.perform(request, signal);
          if (request.operation.action === "session-open") stopped.abort();
          signal?.throwIfAborted();
          return result;
        },
      }, { person: PERSON, consent: CONSENT }).readingScope("reading-1");
      const name = reading.newSessionName("locked-down");
      await expect(
        reading.perform(name, {
          action: "session-open",
          kind: "locked-down",
          url: `${SHOP}/`,
        }, stopped.signal),
      ).rejects.toThrow();
      expect(reading.session(name)).toBeUndefined();
      expect(host.sessionsIn("reading-1")).toEqual([name]);

      await reading.closeAll();
      await reading.closeAll();

      expect(host.sessionsIn("reading-1")).toEqual([]);
      expect(host.actionsOn(name)).toEqual(["session-open", "session-close"]);
    });

    it("refuses to name a new session as one the scope already has", async () => {
      sessions = scope({ mintNameSuffix: () => "same" });
      const first = await open("read-only", "https://news.example/");

      expect(first).toBe("web-same");
      expect(sessions.newSessionName("locked-down")).toBe("site-same");
      expect(() => sessions.newSessionName("read-only")).toThrow(
        "cannot be used",
      );
    });
  });

  describe("MemoryScopeRecord", () => {
    it("joins a clause once however its atom's fields are ordered, and keeps a different one beside it", () => {
      const record = new MemoryScopeRecord();
      const atom = { type: CFC_ATOM_TYPE.User, subject: PERSON };
      const reordered = { subject: PERSON, type: CFC_ATOM_TYPE.User };

      record.join("site-1", [atom]);
      record.join("site-1", [reordered]);
      expect(record.labelOf("site-1")).toEqual([atom]);
      record.join("site-1", [
        webAccountDataConfidentiality(PERSON, "https://bank.example"),
      ]);
      expect(record.labelOf("site-1")).toHaveLength(2);
      expect(record.labelOf(undefined)).toEqual([]);
    });
  });
});
