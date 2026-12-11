import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  type BrowsingAccess,
  BrowsingAnswerSlot,
} from "../../src/browsing/access.ts";
import type { BrowsingConsent } from "../../src/browsing/agents.ts";
import {
  ANSWER_RELEASED,
  IDENTIFIER_SOURCE,
} from "../../src/browsing/declassifiers.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import type {
  LoomSearchReleasedToolInput,
  LoomSearchReleasedToolOutput,
} from "../../src/tools/loom-search-released.ts";
import { type CommandHost, startCommandHost } from "../support/command-host.ts";
import { FakeBrowserHost } from "../browsing/fake-browser-host.ts";

const PERSON = "did:key:zPerson";
const SHOP = "https://shop.example";

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };

/** The consent of a run the person started with a direct command. */
const CONSENT: BrowsingConsent = {
  intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
  standingGrants: [],
};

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

/** A hit of the person's own email address, as search gives it. */
const identifier = (value: string) => ({
  sourceSystem: IDENTIFIER_SOURCE,
  title: "email-address",
  facts: { kind: "email-address", value, owner: true },
  ifc: { confidentiality: [OWNER] },
});

/** A hit of the person's data with `facts` as search gives them. */
const withFacts = (facts: unknown, snippet = "") => ({
  sourceSystem: "apple.imessage",
  snippet,
  facts,
  ifc: { confidentiality: [OWNER] },
});

/** A command host answering every search with `outputs`. */
const answering = (outputs: Record<string, unknown>): CommandHost =>
  startCommandHost({ run: () => Response.json({ ok: true, outputs }) });

describe("loom-search-released", () => {
  let artifactRoot: string;
  let host: FakeBrowserHost;
  let counter: number;

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-search-" });
    host = new FakeBrowserHost();
    counter = 0;
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  /** A scope of sessions under `consent`, with one locked-down on the shop. */
  const shopScope = async (consent = CONSENT) => {
    const sessions = new BrowsingSessions(host, {
      person: PERSON,
      consent,
      mintNameSuffix: () => `${++counter}`,
    });
    const shop = sessions.newSessionName("locked-down");
    await sessions.perform(shop, {
      action: "session-open",
      kind: "locked-down",
      url: `${SHOP}/`,
    });
    return { sessions, shop };
  };

  /** Searches as an agent with `browsing`, through the command host at `url`. */
  const searchAs = async (
    browsing: BrowsingAccess,
    url: string | undefined,
    input: LoomSearchReleasedToolInput,
  ): Promise<LoomSearchReleasedToolOutput> =>
    (await new CfHarnessEngine({
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `search-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing,
      cfcEnforcementMode: "observe",
      ...(url !== undefined
        ? { loomCommands: { url, actor: "agent", runId: "job-1" } }
        : {}),
    }).invokeBuiltinTool("loom_search_released", input)).output;

  /** Searches the shop's session as the main agent. */
  const searchShop = async (
    url: string,
    input: Partial<LoomSearchReleasedToolInput> = {},
    consent = CONSENT,
  ) => {
    const { sessions, shop } = await shopScope(consent);
    const output = await searchAs({ role: "main", sessions }, url, {
      query: "my email address",
      session: shop,
      ...input,
    });
    return { output, sessions };
  };

  /** The values of the hits `output` released, as `sessions` holds them. */
  const releasedValues = (
    sessions: BrowsingSessions,
    output: LoomSearchReleasedToolOutput,
  ) =>
    output.status === "ok"
      ? output.hits.map(({ valueRef }) => sessions.valueRef(valueRef)?.value)
      : [];

  /** The digest of the answer's structure, under which it was released. */
  const structureDigestOf = (output: LoomSearchReleasedToolOutput) =>
    output.status === "ok"
      ? output.cfc.observedLabel.integrity?.find((atom) =>
        isObjectNotArray(atom) && atom.type === ANSWER_RELEASED
      )
      : undefined;

  describe("who may search", () => {
    it("returns `not_allowed` to an agent other than the main agent, and to a run with no command host, without searching", async () => {
      await using commandHost = answering({ hits: [] });
      const { sessions, shop } = await shopScope();
      const input = { query: "my email address", session: shop };

      const research = await searchAs(
        {
          role: "research",
          sessions,
          answer: new BrowsingAnswerSlot({ type: "boolean" }),
        },
        commandHost.url,
        input,
      );
      const noHost = await searchAs(
        { role: "main", sessions },
        undefined,
        input,
      );
      const searched = commandHost.requests.length;
      const main = await searchAs(
        { role: "main", sessions },
        commandHost.url,
        input,
      );

      expect(research).toMatchObject({
        status: "error",
        code: "not_allowed",
        message: "loom_search_released belongs to the main agent",
      });
      expect(noHost).toMatchObject({
        status: "error",
        code: "not_allowed",
        message: "this run has no command host to search",
      });
      expect(searched).toBe(0);
      expect(main).toMatchObject({ status: "ok" });
    });
  });

  describe("input", () => {
    it("returns `invalid_input` for a blank query and for a limit that is not a whole number from 1 to 20, without searching", async () => {
      await using commandHost = answering({
        hits: [identifier("ada@example.com")],
      });

      const refused = [
        (await searchShop(commandHost.url, { query: "  " })).output,
        (await searchShop(commandHost.url, { limit: 0 })).output,
        (await searchShop(commandHost.url, { limit: 21 })).output,
        (await searchShop(commandHost.url, { limit: 1.5 })).output,
      ];
      const searched = commandHost.requests.length;
      const most = (await searchShop(commandHost.url, { limit: 20 })).output;

      expect(refused.map((output) => output.status === "error" && output.code))
        .toEqual([
          "invalid_input",
          "invalid_input",
          "invalid_input",
          "invalid_input",
        ]);
      expect(refused[0]).toMatchObject({
        message: "loom_search_released needs a query",
      });
      expect(refused[1]).toMatchObject({
        message: "limit is a whole number from 1 to 20",
      });
      expect(searched).toBe(0);
      expect(most).toMatchObject({ status: "ok", hits: [{}] });
    });
  });

  describe("truncated", () => {
    it("returns `truncated` true exactly when the search says it stopped short", async () => {
      await using cut = answering({
        hits: [identifier("ada@example.com")],
        truncated: true,
      });
      await using whole = answering({
        hits: [identifier("ada@example.com")],
        truncated: false,
      });
      await using silent = answering({
        hits: [identifier("ada@example.com")],
      });

      const outputs = [
        (await searchShop(cut.url)).output,
        (await searchShop(whole.url)).output,
        (await searchShop(silent.url)).output,
      ];

      expect(
        outputs.map((output) => output.status === "ok" && output.truncated),
      )
        .toEqual([true, false, false]);
    });

    it("releases whether the search stopped short as part of the answer's structure", async () => {
      await using cut = answering({
        hits: [identifier("ada@example.com")],
        truncated: true,
      });
      await using whole = answering({
        hits: [identifier("ada@example.com")],
        truncated: false,
      });
      await using wholeAgain = answering({
        hits: [identifier("ada@example.com")],
      });

      const [cutDigest, wholeDigest, wholeAgainDigest] = [
        structureDigestOf((await searchShop(cut.url)).output),
        structureDigestOf((await searchShop(whole.url)).output),
        structureDigestOf((await searchShop(wholeAgain.url)).output),
      ];

      expect(cutDigest).toMatchObject({ structureDigest: expect.any(String) });
      expect(cutDigest).not.toEqual(wholeDigest);
      expect(wholeAgainDigest).toEqual(wholeDigest);
    });
  });

  describe("consent", () => {
    it("releases under a standing grant's want whenever the run holds one, and under the intent when it holds no grant", async () => {
      await using commandHost = answering({
        hits: [identifier("ada@example.com")],
      });
      const grant = { want: "groceries", text: "keep the pantry stocked" };

      const granted = await searchShop(commandHost.url, {}, {
        intents: [],
        standingGrants: [grant],
      });
      const intended = await searchShop(commandHost.url, {}, {
        ...CONSENT,
        standingGrants: [grant],
      });

      const intentIds = [granted, intended].map(({ output, sessions }) =>
        output.status === "ok"
          ? output.hits.map(({ valueRef }) =>
            sessions.valueRef(valueRef)?.release.intentId
          )
          : []
      );
      const unGranted = await searchShop(commandHost.url, {}, CONSENT);
      const unGrantedIds = unGranted.output.status === "ok"
        ? unGranted.output.hits.map(({ valueRef }) =>
          unGranted.sessions.valueRef(valueRef)?.release.intentId
        )
        : [];
      expect(intentIds).toEqual([["want:groceries"], ["want:groceries"]]);
      expect(unGrantedIds).toEqual(["intent-1"]);
      expect(structureDigestOf(granted.output)).toMatchObject({
        intentId: "want:groceries",
      });
    });

    it("releases nothing when a standing grant the run held ends during the search, and searches nothing once the run holds no consent", async () => {
      const ends = new AbortController();
      await using commandHost = startCommandHost({
        run: () => {
          ends.abort();
          return Response.json({
            ok: true,
            outputs: { hits: [identifier("ada@example.com")] },
          });
        },
      });
      const sessions = new BrowsingSessions(host, {
        person: PERSON,
        consent: {
          ...CONSENT,
          standingGrants: [{
            want: "groceries",
            text: "keep the pantry stocked",
          }],
        },
        standingGrantEnds: ends.signal,
        mintNameSuffix: () => `${++counter}`,
      });
      const shop = sessions.newSessionName("locked-down");
      await sessions.perform(shop, {
        action: "session-open",
        kind: "locked-down",
        url: `${SHOP}/`,
      });
      const input = { query: "my email address", session: shop };

      const during = await searchAs(
        { role: "main", sessions },
        commandHost.url,
        input,
      );
      const after = await searchAs(
        { role: "main", sessions },
        commandHost.url,
        input,
      );
      const ended = new AbortController();
      ended.abort();
      const none = new BrowsingSessions(host, {
        person: PERSON,
        consent: {
          intents: [],
          standingGrants: [{
            want: "groceries",
            text: "keep the pantry stocked",
          }],
        },
        standingGrantEnds: ended.signal,
      });
      const searched = commandHost.requests.length;
      const unconsented = await searchAs(
        { role: "main", sessions: none },
        commandHost.url,
        input,
      );

      expect(during).toMatchObject({ status: "error", code: "refused" });
      expect(after).toMatchObject({ status: "ok", hits: [{}] });
      expect(
        after.status === "ok" &&
          sessions.valueRef(after.hits[0].valueRef)?.release.intentId,
      ).toBe("intent-1");
      expect(unconsented).toMatchObject({
        status: "error",
        code: "refused",
        message: "the person's consent to this run has ended",
      });
      expect(commandHost.requests.length).toBe(searched);
    });
  });

  describe("labels", () => {
    const OTHER = { type: CFC_ATOM_TYPE.User, subject: "did:key:zSomeoneElse" };

    it("releases a hit whose clause names another reader beside the person, keeping that reader, and refuses an answer that searched another person's clause of its own", async () => {
      await using shared = answering({
        hits: [{
          ...identifier("ada@example.com"),
          ifc: { confidentiality: [{ anyOf: [OWNER, OTHER] }] },
        }],
      });
      await using theirs = answering({
        hits: [{
          ...identifier("ada@example.com"),
          ifc: { confidentiality: [OWNER, OTHER] },
        }],
      });

      const released = await searchShop(shared.url);
      const refused = await searchShop(theirs.url);

      expect(releasedValues(released.sessions, released.output)).toEqual([
        "ada@example.com",
      ]);
      const [hit] = released.output.status === "ok" ? released.output.hits : [];
      expect(released.sessions.valueRef(hit.valueRef)?.confidentiality)
        .toEqual([{
          anyOf: [OWNER, OTHER, {
            type: CFC_ATOM_TYPE.Resource,
            class: "released-to-site",
            subject: PERSON,
            scope: { site: SHOP },
          }],
        }]);
      // The answer's own clause implies the shared one once it is released.
      expect(JSON.stringify(released.output.cfc?.observedLabel)).not.toContain(
        "zSomeoneElse",
      );
      expect(refused.output).toMatchObject({
        status: "error",
        code: "refused",
        message: "the search read data that is not the person's to release",
      });
    });
  });

  describe("hit facts", () => {
    it("releases the code ending a received text message for the site, and nothing of one whose facts are malformed", async () => {
      const code = "Your shop code is 4821 @shop.example #4821";
      await using wellFormed = answering({
        hits: [
          withFacts({
            kind: "message",
            receivedByPerson: true,
            clipped: false,
          }, code),
        ],
      });
      await using malformed = answering({
        hits: [
          withFacts({ kind: "message", receivedByPerson: true }, code),
          withFacts("message", code),
        ],
      });

      const released = await searchShop(wellFormed.url);
      const withheld = await searchShop(malformed.url);

      expect(releasedValues(released.sessions, released.output)).toEqual([
        "4821",
      ]);
      expect(withheld.output).toMatchObject({ status: "ok", hits: [] });
    });

    it("releases mail from the site only when its facts record an aligned DMARC pass", async () => {
      const mail = (dmarcAligned?: boolean) => ({
        sourceSystem: "google.gmail",
        title: "Your code",
        snippet: "Your code is 123456",
        facts: {
          kind: "mail",
          fromDomain: "mail.shop.example",
          sentByPerson: false,
          ...(dmarcAligned !== undefined ? { dmarcAligned } : {}),
        },
        ifc: { confidentiality: [OWNER] },
      });
      await using aligned = answering({ hits: [mail(true)] });
      await using unrecorded = answering({ hits: [mail()] });

      const released = await searchShop(aligned.url);
      const withheld = await searchShop(unrecorded.url);

      expect(releasedValues(released.sessions, released.output)).toEqual([
        "123456",
      ]);
      expect(withheld.output).toMatchObject({ status: "ok", hits: [] });
    });
  });
});
