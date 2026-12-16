import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import type { CfcConfClause } from "@commonfabric/runner/cfc";

import type { BrowsingAccess } from "../../src/browsing/access.ts";
import { ReadingSlot } from "../../src/browsing/reading.ts";
import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import {
  browsingPageCaveat,
  releasedToSiteAtom,
  webAccountDataAtom,
} from "../../src/cfc-browsing.ts";
import { CfHarnessEngine } from "../../src/engine.ts";
import type { SandboxRuntime } from "../../src/sandbox/types.ts";
import type { GiveValueToolInput } from "../../src/tools/give-value.ts";
import { FakeBrowserHost } from "../browsing/fake-browser-host.ts";
import { passageFixture } from "../browsing/passage-fixture.ts";

const PERSON = "did:key:zPerson";
const BENEFITS = "https://benefits.example";
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };

/** The need's text, released to the benefits site. */
const NEED_TEXT: CfcConfClause[] = [
  { anyOf: [OWNER, releasedToSiteAtom(PERSON, BENEFITS)] },
];

/** What the benefits site's signed-in pages carry. */
const ACCOUNT: CfcConfClause = {
  anyOf: [OWNER, webAccountDataAtom(PERSON, BENEFITS)],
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

describe("give_value", () => {
  let artifactRoot: string;
  let sessions: BrowsingSessions;
  let slot: ReadingSlot;

  beforeEach(async () => {
    artifactRoot = await Deno.makeTempDir({ prefix: "cf-harness-give-" });
    sessions = new BrowsingSessions(new FakeBrowserHost(), {
      person: PERSON,
      browsingScope: "reading-1",
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: "find a dentist" }],
        standingGrants: [],
      },
    });
    slot = new ReadingSlot(BENEFITS, NEED_TEXT);
  });

  afterEach(async () => {
    await Deno.remove(artifactRoot, { recursive: true });
  });

  /** Gives `input` as the main agent `browsing` describes. */
  const give = async (
    input: GiveValueToolInput,
    browsing: BrowsingAccess = { role: "main", sessions, reading: slot },
  ) =>
    (await new CfHarnessEngine({
      model: "gpt-6.1-sol",
      sandboxRuntime: sandbox,
      runId: `give-${crypto.randomUUID()}`,
      workspaceHostPath: "/tmp/cf-harness-workspace",
      artifactRoot,
      browsing,
      cfcEnforcementMode: "observe",
    }).invokeBuiltinTool("give_value", input)).output;

  /** A passage of `site`'s page holding `text`, labeled `confidentiality`. */
  const passage = (
    text: string,
    confidentiality: CfcConfClause[] = [ACCOUNT],
    site = BENEFITS,
  ) => sessions.mintRef(passageFixture(text, site, confidentiality));

  it("gives a record's field with the passage's text in place of its reference, labeled by what the agent and the page carried, less the need's text", async () => {
    const caveat = browsingPageCaveat(BENEFITS);
    const number = passage("M-123456", [ACCOUNT, caveat]);
    slot.recordAnswer("ask-1", {
      value: { member: true, number },
      confidentiality: [...NEED_TEXT, ACCOUNT],
      subagent: "run-reader",
    });

    const output = await give({
      found: true,
      answer: "ask-1",
      field: "number",
    });

    expect(output).toMatchObject({ status: "ok" });
    expect(slot.given).toEqual({
      value: "M-123456",
      confidentiality: [ACCOUNT, caveat],
      author: "run-reader",
    });
  });

  it("gives a whole answer, every passage in it as its text and every closed form as it is", async () => {
    const name = passage("Dr. Ada");
    slot.recordAnswer("ask-1", {
      value: [{ name, covered: true, since: "2026-01-01" }],
      confidentiality: [ACCOUNT],
      subagent: "run-reader",
    });

    await give({ found: true, answer: "ask-1" });

    expect(slot.given?.value).toEqual([
      { name: "Dr. Ada", covered: true, since: "2026-01-01" },
    ]);
  });

  it("gives none for found false, in place of a value given before", async () => {
    slot.recordAnswer("ask-1", {
      value: true,
      confidentiality: [ACCOUNT],
      subagent: "run-reader",
    });
    await give({ found: true, answer: "ask-1" });

    const output = await give({ found: false });

    expect(output).toMatchObject({ status: "ok" });
    expect(slot.given).toBeUndefined();
  });

  it("returns invalid_input, and gives nothing, for an answer it does not hold, a field of what is no record, a passage of another site, or another kind of reference", async () => {
    const node = sessions.mintRef({
      kind: "node",
      session: "site-1",
      ref: "@e1",
      confidentiality: [ACCOUNT],
    });
    slot.recordAnswer("ask-1", {
      value: "plain",
      confidentiality: [ACCOUNT],
      subagent: "run-reader",
    });
    slot.recordAnswer("ask-2", {
      value: { at: passage("M-1", [ACCOUNT], "https://other.example") },
      confidentiality: [ACCOUNT],
      subagent: "run-reader",
    });
    slot.recordAnswer("ask-3", {
      value: { element: node },
      confidentiality: [ACCOUNT],
      subagent: "run-reader",
    });

    for (
      const input of [
        { found: true, answer: "ask-0" },
        { found: true },
        { found: true, answer: "ask-1", field: "number" },
        { found: true, answer: "ask-2" },
        { found: true, answer: "ask-3" },
        { found: false, answer: "ask-1" },
      ] satisfies GiveValueToolInput[]
    ) {
      expect(await give(input)).toMatchObject({
        status: "error",
        code: "invalid_input",
      });
    }
    expect(slot.given).toBeUndefined();
    // The same answer gives its value where it holds no other reference.
    await give({ found: true, answer: "ask-1" });
    expect(slot.given?.value).toBe("plain");
  });

  it("returns not_allowed to a main agent outside a reading run", async () => {
    expect(await give({ found: false }, { role: "main", sessions }))
      .toMatchObject(
        { status: "error", code: "not_allowed" },
      );
  });
});
