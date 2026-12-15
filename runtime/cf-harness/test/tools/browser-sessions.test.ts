import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { normalizeClause } from "@commonfabric/runner/cfc";

import type { BrowsingAccess } from "../../src/browsing/access.ts";
import {
  consentChoicesOf,
  NO_CONSENT,
  type RunBrowsingAgent,
} from "../../src/browsing/agents.ts";
import { MemoryScopeRecord } from "../../src/browsing/scope-record.ts";
import {
  BrowsingSessions,
  type BrowsingSessionsOptions,
} from "../../src/browsing/sessions.ts";
import { webAccountDataConfidentiality } from "../../src/cfc-browsing.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import { FakeBrowserHost } from "../browsing/fake-browser-host.ts";

const PERSON = "did:key:zPerson";
const SHOP = "https://shop.example";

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

/** A runner whose judges pass every action. */
const passing: RunBrowsingAgent = (spec) =>
  Promise.resolve({
    id: "run-child",
    status: "answered",
    value: spec.role === "checker"
      ? spec.checker === "goal"
      : spec.role === "consent-checker"
      ? consentChoicesOf(spec.consent)[0].name
      : true,
    confidentiality: [],
  });

describe("browser-sessions", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let scopeRecord: MemoryScopeRecord;
  let sessions: BrowsingSessions;
  let counter: number;

  const scope = (options: Partial<BrowsingSessionsOptions> = {}) =>
    new BrowsingSessions(host, {
      person: PERSON,
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
        standingGrants: [],
      },
      mintNameSuffix: () => `${++counter}`,
      scopeRecord,
      ...options,
    });

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({
      prefix: "cf-harness-browser-sessions-",
    });
    host = new FakeBrowserHost();
    scopeRecord = new MemoryScopeRecord();
    counter = 0;
    sessions = scope();
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  const engineFor = (
    browsing: BrowsingAccess = { role: "main", sessions },
    runner?: RunBrowsingAgent,
  ) => {
    const engine = new CfHarnessEngine({
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `browser-sessions-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing,
      cfcEnforcementMode: "observe",
    });
    if (runner !== undefined) {
      engine.setBrowsingAgentRunner(runner);
    }
    return engine;
  };

  /** Calls the tool as the main agent of a run whose agents `runner` runs. */
  const call = async (
    input: Record<string, unknown>,
    runner: RunBrowsingAgent | null = passing,
  ) =>
    (await engineFor(undefined, runner ?? undefined).invokeBuiltinTool(
      "browser_sessions",
      input,
    )).output;

  const open = async (
    kind: "read-only" | "locked-down",
    url: string,
  ): Promise<string> => {
    const name = sessions.newSessionName(kind);
    await sessions.perform(name, { action: "session-open", kind, url });
    return name;
  };

  /** The host's requests to open a session. */
  const opens = () =>
    host.requests.filter(({ operation }) =>
      operation.action === "session-open"
    );

  describe("input", () => {
    it("returns invalid_input, naming the problem, for a call that describes no action it can take", async () => {
      const outputs = [
        await call({ action: "browse" }),
        await call({ action: "open", url: `${SHOP}/` }),
        await call({ action: "open", kind: "locked-down", url: `${SHOP}/` }),
        await call({
          action: "open",
          kind: "locked-down",
          url: `${SHOP}/`,
          purpose: " ",
        }),
        await call({ action: "open", kind: "read-only" }),
        await call({
          action: "open",
          kind: "read-only",
          url: "https://news.example/",
          urlRef: "url-1",
        }),
        await call({ action: "locate", session: "locked-down-9" }),
        await call({ action: "close", session: "locked-down-9" }),
      ];

      expect(outputs.map((output) => output.status === "error" && output.code))
        .toEqual(Array(outputs.length).fill("invalid_input"));
      expect(
        outputs.map((output) => output.status === "error" && output.message),
      ).toEqual([
        "action must be one of: open, list, locate, close, sign-in, hand-off",
        "open requires kind read-only or locked-down",
        "opening a locked-down session states its purpose",
        "opening a locked-down session states its purpose",
        "open takes a url or a urlRef, not both",
        "open takes a url or a urlRef, not both",
        "locate names an open session",
        "close names an open session",
      ]);
      expect(host.requests).toEqual([]);
      expect(
        await call({ action: "open", kind: "read-only", url: `${SHOP}/` }),
      ).toMatchObject({ status: "ok", session: { kind: "read-only" } });
    });

    it("returns invalid_input for a load state the host does not know, and waits for one it does", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      const unknown = await call({
        action: "locate",
        session: shop,
        loadState: "painted",
      });
      const known = await call({
        action: "locate",
        session: shop,
        loadState: "domcontentloaded",
      });

      expect(unknown).toMatchObject({
        status: "error",
        code: "invalid_input",
        message: expect.stringContaining("loadState must be one of: "),
      });
      expect(known).toMatchObject({ status: "ok", site: SHOP });
      expect(host.actionsOn(shop)).toEqual(["session-open", "wait", "get"]);
    });
  });

  describe("in a run that cannot start agents", () => {
    it("returns not_allowed for opening a locked-down session, and opens a read-only one", async () => {
      const lockedDown = await call({
        action: "open",
        kind: "locked-down",
        url: `${SHOP}/`,
        purpose: "see my cart",
      }, null);
      const readOnly = await call({
        action: "open",
        kind: "read-only",
        url: "https://news.example/",
      }, null);

      expect(lockedDown).toMatchObject({
        status: "error",
        code: "not_allowed",
        message: "this run cannot start the agents that check an action",
      });
      expect(readOnly).toMatchObject({ status: "ok" });
      expect(opens()).toHaveLength(1);
    });

    it("returns not_allowed for a sign-in, which the host is never sent", async () => {
      const shop = await open("locked-down", `${SHOP}/`);

      const output = await call({
        action: "sign-in",
        session: shop,
        from: "weaver-profile",
        purpose: "see my orders",
      }, null);

      expect(output).toMatchObject({ status: "error", code: "not_allowed" });
      expect(host.actionsOn(shop)).toEqual(["session-open"]);
    });
  });

  it("returns the refusal of a sign-in whose consent check fails, and signs in one whose check passes", async () => {
    const shop = await open("locked-down", `${SHOP}/`);
    const signIn = {
      action: "sign-in",
      session: shop,
      from: "weaver-profile",
      purpose: "see my orders",
    };
    const declining: RunBrowsingAgent = (spec) =>
      spec.role === "consent-checker"
        ? Promise.resolve({
          id: "run-consent",
          status: "answered",
          value: NO_CONSENT,
          confidentiality: [],
        })
        : passing(spec);

    const refused = await call(signIn, declining);
    const signedIn = await call(signIn);

    expect(refused).toMatchObject({ status: "error", code: "refused" });
    expect(signedIn).toMatchObject({ status: "ok", signIn: {} });
    expect(host.actionsOn(shop)).toEqual(["session-open", "sign-in"]);
  });

  describe("locate", () => {
    it("returns the host's failure to wait for a load state, under the session's label", async () => {
      const shop = await open("locked-down", `${SHOP}/`);
      host.refuseNext("wait", { status: "failed", message: "timed out" });

      const failed = await call({
        action: "locate",
        session: shop,
        loadState: "load",
      });
      const located = await call({
        action: "locate",
        session: shop,
        loadState: "load",
      });

      expect(failed).toMatchObject({
        status: "error",
        code: "failed",
        message: "the browser host answered failed",
        cfc: {
          observedLabel: {
            confidentiality: expect.arrayContaining([
              webAccountDataConfidentiality(PERSON, SHOP),
            ]),
          },
        },
      });
      expect(located).toMatchObject({ status: "ok", site: SHOP });
      expect(host.actionsOn(shop)).toEqual([
        "session-open",
        "wait",
        "wait",
        "get",
      ]);
    });

    describe("when the session's label grows while the host is asked", () => {
      /**
       * Starts a locate of `session`, and settles once the tool has read the
       * run's sessions, after which it decides nothing more before the host
       * answers.
       */
      const locating = async (session: string) => {
        const reading = Promise.withResolvers<void>();
        let built = false;
        const engine = engineFor({
          role: "main",
          get sessions() {
            if (built) {
              reading.resolve();
            }
            return sessions;
          },
        });
        // The engine reads the sessions as it is built, and the tool next.
        built = true;
        const located = engine.invokeBuiltinTool("browser_sessions", {
          action: "locate",
          session,
        });
        await reading.promise;
        return { located };
      };

      it("returns above_ceiling when the label grows beyond the main agent's ceiling", async () => {
        const shop = await open("locked-down", `${SHOP}/`);
        const someoneElse = webAccountDataConfidentiality(
          "did:key:zSomeoneElse",
          SHOP,
        );

        const { located } = await locating(shop);
        scopeRecord.join(shop, [someoneElse]);

        const output = (await located).output;
        expect(output).toMatchObject({
          status: "error",
          code: "above_ceiling",
          cfc: {
            observedLabel: {
              confidentiality: expect.arrayContaining([
                normalizeClause(someoneElse),
              ]),
            },
          },
        });
        expect(output).not.toHaveProperty("site");
      });

      it("returns where the session is, under the grown label, when its ceiling admits it", async () => {
        const shop = await open("locked-down", `${SHOP}/`);
        const bank = webAccountDataConfidentiality(
          PERSON,
          "https://bank.example",
        );

        const { located } = await locating(shop);
        scopeRecord.join(shop, [bank]);

        expect((await located).output).toMatchObject({
          status: "ok",
          site: SHOP,
          cfc: {
            observedLabel: {
              confidentiality: expect.arrayContaining([normalizeClause(bank)]),
            },
          },
        });
      });
    });
  });
});
