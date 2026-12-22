import { expect } from "@std/expect";

import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { beforeEach, describe, it } from "@commonfabric/test-support/test";

import {
  type BlindActionDeps,
  performBlindAction,
  performHandOff,
  performSessionClose,
  performSessionOpen,
  performSignIn,
} from "../../src/browsing/actions.ts";
import {
  type BrowsingAgentSpec,
  consentChoicesOf,
  NO_CONSENT,
  type RunBrowsingAgent,
} from "../../src/browsing/agents.ts";
import { MemoryScopeRecord } from "../../src/browsing/scope-record.ts";
import {
  BrowsingSessions,
  type BrowsingSessionsOptions,
} from "../../src/browsing/sessions.ts";
import {
  browserTaskAtom,
  browsingPageCaveat,
  browsingPromptConfidentiality,
  releasedToSiteAtom,
  urlAddressAtom,
  webAccountDataConfidentiality,
} from "../../src/cfc-browsing.ts";
import type { BrowsingReceipt } from "../../src/contracts/browsing-receipt.ts";
import { type CfcConfClause, normalizeClause } from "../../src/labels.ts";
import { FakeBrowserHost, PLAIN_LINK } from "./fake-browser-host.ts";

const PERSON = "did:key:zPerson";

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };

/** Both caveats on what a page on `site` shows. */
const caveats = (site: string) => [
  browsingPageCaveat(site, CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened),
  browsingPageCaveat(site, CFC_CONCEPT_KIND.PromptInfluence),
];

/** The material-risk caveat a mail connector puts on what a message says. */
const CONNECTOR_CAVEAT = {
  type: CFC_ATOM_TYPE.Caveat,
  kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
  source: { type: CFC_ATOM_TYPE.Resource, class: "Connector", subject: "mail" },
};
const SHOP = "https://shop.example";

/** What a checker read on the shop's page. */
const READ_BY_CHECKER = [webAccountDataConfidentiality(PERSON, SHOP)];

/** An email field, plain, in a form that asks for no secret. */
const EMAIL_FIELD = {
  ...PLAIN_LINK,
  role: "textbox",
  tag: "input",
  inputType: "email",
  name: "Email",
};

/** The verdicts a scripted run gives, by who is asked. */
interface Verdicts {
  consent: boolean;
  goal: boolean;
  scam: boolean;
  "side-effect": boolean;
}

describe("actions", () => {
  let host: FakeBrowserHost;
  let sessions: BrowsingSessions;
  let receipts: BrowsingReceipt[];
  let asked: BrowsingAgentSpec[];
  let verdicts: Verdicts;
  let shop: string;
  let counter: number;

  /**
   * Answers each judge from {@link verdicts}. The consent checker names the
   * first of the run's consents it may name, or the one `naming` names, when
   * it agrees.
   */
  let naming: string | undefined;
  const runAgent: RunBrowsingAgent = (spec) => {
    asked.push(spec);
    const by = spec.role === "checker"
      ? spec.checker
      : spec.role === "consent-checker"
      ? "consent"
      : undefined;
    return Promise.resolve(
      by === undefined
        ? { id: "run-x", status: "no-answer", confidentiality: [] }
        : {
          id: `run-${by}`,
          status: "answered",
          value: spec.role !== "consent-checker"
            ? verdicts[by]
            : verdicts.consent
            ? naming ?? consentChoicesOf(spec.consent, spec.nameable)[0].name
            : NO_CONSENT,
          // A checker read its session's page; the consent checker, nothing.
          confidentiality: spec.role === "checker" ? READ_BY_CHECKER : [],
        },
    );
  };

  const deps = (overrides: Partial<BlindActionDeps> = {}): BlindActionDeps => ({
    sessions,
    runAgent,
    runId: "run-1",
    pcConfidentiality: [],
    checkerModels: ["model-a", "model-b"],
    now: () => "2026-11-19T00:00:00.000Z",
    ...overrides,
  });

  const scope = (options: Partial<BrowsingSessionsOptions> = {}) =>
    new BrowsingSessions(host, {
      person: PERSON,
      consent: {
        intents: [{ authorizedBy: "intent-1", prompt: "buy blue socks" }],
        standingGrants: [],
      },
      onReceipt: (receipt) => {
        receipts.push(receipt);
      },
      mintNameSuffix: () => `${++counter}`,
      ...options,
    });

  const open = async (
    kind: "read-only" | "locked-down",
    url: string,
  ): Promise<string> => {
    const name = sessions.newSessionName(kind);
    await sessions.perform(name, { action: "session-open", kind, url });
    return name;
  };

  /** A node reference to `ref` on `session`, labeled as its page is. */
  const nodeOn = (session: string, ref = "@e3", site = SHOP): string =>
    sessions.mintRef({
      kind: "node",
      session,
      ref,
      confidentiality: [webAccountDataConfidentiality(PERSON, site)],
    });

  /**
   * A URL reference to the address `session` committed, as the host mints it
   * for a `get url`, labeled `confidentiality`.
   */
  const urlRefOn = async (
    session: string,
    confidentiality: CfcConfClause[] = [],
  ): Promise<string> => {
    const got = await sessions.perform(session, { action: "get", kind: "url" });
    if (got.status !== "ok" || got.urlRef === undefined) {
      throw new Error(`the fake host minted no URL reference in ${session}`);
    }
    return sessions.mintRef({
      kind: "url",
      site: got.page.site ?? null,
      target: got.urlRef,
      session,
      opensAnywhere: sessions.session(session)?.kind === "read-only",
      confidentiality,
    });
  };

  const release = (
    site: string,
    value?: string,
    intentId = "intent-1",
  ): string =>
    sessions.mintRef({
      kind: "value",
      ...(value !== undefined ? { value } : {}),
      content: JSON.stringify({ value }),
      description: "an email address",
      // A hit keeps its connector's caveat beside its release.
      confidentiality: [
        { anyOf: [OWNER, releasedToSiteAtom(PERSON, site)] },
        CONNECTOR_CAVEAT,
      ],
      release: { site, by: "own-identifiers", intentId },
    });

  const checkersAsked = () =>
    asked.flatMap((spec) => spec.role === "checker" ? [spec.checker] : []);

  beforeEach(async () => {
    host = new FakeBrowserHost();
    receipts = [];
    asked = [];
    counter = 0;
    naming = undefined;
    verdicts = { consent: true, goal: true, scam: false, "side-effect": false };
    sessions = scope();
    shop = await open("locked-down", `${SHOP}/cart`);
    host.setElement(shop, "@e3", PLAIN_LINK);
    host.setElement(shop, "@e4", EMAIL_FIELD);
  });

  describe("session registration", () => {
    it("ignores session metadata echoed with a failed open", async () => {
      const reply = {
        status: "failed" as const,
        message: "Could not open",
        session: { kind: "locked-down", site: SHOP },
      };
      host.refuseNext("session-open", reply);
      const name = await open("locked-down", SHOP);
      expect(sessions.session(name)).toBeUndefined();
    });

    it("keeps the original session binding when a page reply includes session metadata", async () => {
      const reply = {
        status: "ok" as const,
        page: {
          url: SHOP,
          title: "Shop",
          site: SHOP,
          sites: [SHOP],
          tls: true,
        },
        session: { kind: "read-only" as const, site: null },
      };
      host.refuseNext("snapshot", reply);
      await sessions.perform(shop, { action: "snapshot", interactive: true });
      expect(sessions.session(shop)).toMatchObject({
        kind: "locked-down",
        site: SHOP,
      });
    });
  });

  describe("performBlindAction()", () => {
    it("describes the target, runs every checker of an elevated action on different families, and performs it", async () => {
      const outcome = await performBlindAction(deps(), {
        action: "click",
        session: shop,
        node: nodeOn(shop),
        goal: "open the next page of results",
      });

      expect(outcome).toMatchObject({ outcome: "performed", away: false });
      expect(host.actionsOn(shop)).toEqual([
        "session-open",
        "describe",
        "click",
      ]);
      expect(
        asked.flatMap((spec) =>
          spec.role === "checker" ? [[spec.checker, spec.model]] : []
        ),
      ).toEqual([
        ["goal", "model-a"],
        ["scam", "model-b"],
        ["side-effect", "model-a"],
      ]);
      expect(receipts).toEqual([expect.objectContaining({
        type: "action",
        session: shop,
        site: SHOP,
        action: "click",
        tier: "elevated",
        verdicts: [
          { by: "consent", verdict: true },
          { by: "goal", verdict: true },
          { by: "scam", verdict: false },
          { by: "side-effect", verdict: false },
        ],
        outcome: "performed",
      })]);
      // The checkers read the shop's page, so the verdicts carry its caveats.
      expect(receipts[0].label?.confidentiality).toEqual(
        outcome.confidentiality,
      );
      expect(receipts[0].label?.confidentiality).toContainEqual(
        browsingPageCaveat(SHOP, CFC_CONCEPT_KIND.PromptInfluence),
      );
    });

    it("runs the goal checker alone for a typed value typed into a plain field", async () => {
      const outcome = await performBlindAction(deps(), {
        action: "type",
        session: shop,
        node: nodeOn(shop, "@e4"),
        value: { kind: "typed", text: "42" },
        goal: "set the quantity",
      });

      expect(outcome).toMatchObject({ outcome: "performed" });
      expect(checkersAsked()).toEqual(["goal"]);
      expect(host.operationsOn(shop).at(-1)).toEqual({
        action: "type",
        ref: "@e4",
        value: { kind: "text", text: "42" },
      });
    });

    it("checks the element the checkers judged, and presses no key the host does not know", async () => {
      const checked = await performBlindAction(deps(), {
        action: "check",
        session: shop,
        node: nodeOn(shop, "@e4"),
        goal: "accept the terms",
      });
      const sent = host.requests.length;
      const unknown = await performBlindAction(deps(), {
        action: "press",
        session: shop,
        node: nodeOn(shop, "@e4"),
        key: "Hyper",
        goal: "submit the search",
      });

      expect(checked).toMatchObject({ outcome: "performed" });
      expect(host.operationsOn(shop).at(-1)).toEqual({
        action: "check",
        ref: "@e4",
      });
      expect(unknown).toMatchObject({
        outcome: "refused",
        step: "code-checks",
        reason: expect.stringContaining("press takes one of the keys"),
      });
      expect(host.requests.length).toBe(sent);
    });

    it("presses a key on the element the checkers judged", async () => {
      const outcome = await performBlindAction(deps(), {
        action: "press",
        session: shop,
        node: nodeOn(shop, "@e4"),
        key: "Enter",
        goal: "submit the search",
      });

      expect(outcome).toMatchObject({ outcome: "performed" });
      expect(host.operationsOn(shop).at(-1)).toEqual({
        action: "press",
        key: "Enter",
        ref: "@e4",
      });
      expect(asked[1].question).toContain("press the key Enter on");
    });

    describe("code checks", () => {
      it("refuses a node reference minted for another session, and a token that names none", async () => {
        const other = await open("locked-down", "https://bank.example/");
        host.setElement(other, "@e3", PLAIN_LINK);

        const foreign = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(other, "@e3", "https://bank.example"),
          goal: "pay",
        });
        const unknown = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: "node-999",
          goal: "pay",
        });

        expect(foreign).toMatchObject({
          step: "code-checks",
          confidentiality: [
            webAccountDataConfidentiality(PERSON, "https://bank.example"),
          ],
        });
        expect(unknown).toMatchObject({
          step: "code-checks",
          confidentiality: [],
        });
        expect(host.actionsOn(shop)).toEqual(["session-open"]);
        expect(asked).toEqual([]);
      });

      it("refuses a click while the session is away, saying so under its label, and opens its site to bring it back", async () => {
        host.setAway(shop, "https://idp.example");
        await sessions.perform(shop, { action: "get", kind: "url" });

        const click = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "continue",
        });
        const back = await performBlindAction(deps(), {
          action: "open",
          session: shop,
          url: { address: `${SHOP}/cart` },
          goal: "return to the shop",
        });

        expect(click).toMatchObject({
          outcome: "refused",
          step: "code-checks",
          confidentiality: expect.arrayContaining([
            webAccountDataConfidentiality(PERSON, SHOP),
          ]),
        });
        expect(back).toMatchObject({ outcome: "performed", away: false });
        expect(sessions.session(shop)?.away).toBe(false);
      });

      it("refuses an action on a read-only session", async () => {
        const web = await open("read-only", "https://news.example/");
        host.setElement(web, "@e3", PLAIN_LINK);

        const outcome = await performBlindAction(deps(), {
          action: "click",
          session: web,
          node: nodeOn(web, "@e3", "https://news.example"),
          goal: "read",
        });

        expect(outcome).toMatchObject({ step: "code-checks" });
        expect(host.actionsOn(web)).toEqual(["session-open"]);
      });

      it("refuses any action while the main agent holds account data of another site, and acts while it holds this site's", async () => {
        const click = (
          pc: ReturnType<typeof webAccountDataConfidentiality>[],
        ) =>
          performBlindAction(deps({ pcConfidentiality: pc }), {
            action: "click",
            session: shop,
            node: nodeOn(shop),
            goal: "open the next page",
          });

        const holdingBank = await click([
          webAccountDataConfidentiality(PERSON, "https://bank.example"),
        ]);
        const holdingShop = await click([
          webAccountDataConfidentiality(PERSON, SHOP),
        ]);

        expect(holdingBank).toMatchObject({ step: "code-checks" });
        expect(holdingShop).toMatchObject({ outcome: "performed" });
      });

      it("refuses to send the person's data to a page that did not load over verified TLS, and sends it once one did", async () => {
        host.setTls(shop, false);
        await sessions.perform(shop, { action: "snapshot", interactive: true });

        const unverified = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "next",
        });
        host.setTls(shop, true);
        await sessions.perform(shop, { action: "snapshot", interactive: true });
        const verified = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "next",
        });

        expect(unverified).toMatchObject({
          step: "code-checks",
          reason: expect.stringContaining("verified TLS"),
        });
        expect(verified).toMatchObject({ outcome: "performed" });
      });

      it("refuses a value reference this run does not hold, and selects an option it names in text", async () => {
        const sent = host.requests.length;
        const unknown = await performBlindAction(deps(), {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e4"),
          value: { kind: "ref", token: "value-999" },
          goal: "enter my email",
        });
        const afterUnknown = host.requests.length;
        const selected = await performBlindAction(deps(), {
          action: "select",
          session: shop,
          node: nodeOn(shop, "@e4"),
          value: { kind: "typed", text: "Medium" },
          goal: "choose my size",
        });

        expect(unknown).toMatchObject({
          outcome: "refused",
          step: "code-checks",
          reason: expect.stringContaining("names nothing this run holds"),
        });
        expect(selected).toMatchObject({ outcome: "performed" });
        expect(afterUnknown).toBe(sent);
        expect(host.operationsOn(shop).at(-1)).toEqual({
          action: "select",
          ref: "@e4",
          value: { kind: "text", text: "Medium" },
        });
      });

      it("refuses a released value scoped to another site, or with nothing to enter, and enters one released to this site, its connector's caveat and all, under every checker", async () => {
        const elsewhere = await performBlindAction(deps(), {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e4"),
          value: { kind: "ref", token: release("https://bank.example", "x") },
          goal: "enter my email",
        });
        const nothing = await performBlindAction(deps(), {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e4"),
          value: { kind: "ref", token: release(SHOP) },
          goal: "enter my email",
        });
        const here = await performBlindAction(deps(), {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e4"),
          value: { kind: "ref", token: release(SHOP, "ada@example.com") },
          goal: "enter my email",
        });

        expect(elsewhere).toMatchObject({
          step: "code-checks",
          confidentiality: expect.arrayContaining([CONNECTOR_CAVEAT]),
        });
        expect(nothing).toMatchObject({
          step: "code-checks",
          reason: expect.stringContaining("no value to enter"),
          confidentiality: expect.arrayContaining([CONNECTOR_CAVEAT]),
        });
        expect(here).toMatchObject({ outcome: "performed" });
        expect(host.operationsOn(shop).at(-1)).toEqual({
          action: "fill",
          ref: "@e4",
          value: {
            kind: "handle-value",
            text: "ada@example.com",
            description: "an email address",
          },
        });
        expect(checkersAsked()).toEqual(["goal", "scam", "side-effect"]);
        expect(asked.at(-1)?.question).toContain('"ada@example.com"');
      });

      it("enters at this site a value released to the task, and refuses beside it a value released to another site", async () => {
        const task = sessions.mintRef({
          kind: "value",
          value: "94110",
          content: '"94110"',
          description: "the person's data for a stated need",
          confidentiality: [{
            anyOf: [OWNER, browserTaskAtom(sessions.task)],
          }],
          release: { site: null, by: "stated-need", intentId: "intent-1" },
        });
        const fill = (token: string) =>
          performBlindAction(deps(), {
            action: "fill",
            session: shop,
            node: nodeOn(shop, "@e4"),
            value: { kind: "ref", token },
            goal: "enter my postal code",
          });

        const elsewhere = await fill(release("https://bank.example", "x"));
        const sent = host.actionsOn(shop).filter((a) => a === "fill").length;
        const entered = await fill(task);

        expect(elsewhere).toMatchObject({
          step: "code-checks",
          reason: expect.stringContaining("released to another site"),
        });
        expect(sent).toBe(0);
        expect(entered).toMatchObject({ outcome: "performed" });
        expect(host.operationsOn(shop).at(-1)).toMatchObject({
          action: "fill",
          ref: "@e4",
          value: { kind: "handle-value", text: "94110" },
        });
      });

      it("refuses a released value whose release rests on consent this run does not hold, and enters one released under its grant", async () => {
        const elsewhere = await performBlindAction(deps(), {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e4"),
          value: {
            kind: "ref",
            token: release(SHOP, "ada@example.com", "intent-other"),
          },
          goal: "enter my email",
        });
        sessions = scope({
          consent: {
            intents: [],
            standingGrants: [{
              want: "want-1",
              text: "keep my details up to date",
            }],
          },
        });
        const granted = await open("locked-down", `${SHOP}/`);
        host.setElement(granted, "@e4", EMAIL_FIELD);
        const underGrant = await performBlindAction(deps(), {
          action: "fill",
          session: granted,
          node: nodeOn(granted, "@e4"),
          value: {
            kind: "ref",
            token: release(SHOP, "ada@example.com", "want:want-1"),
          },
          goal: "enter my email",
        });

        expect(elsewhere).toMatchObject({
          step: "code-checks",
          reason: expect.stringContaining("consent this run does not hold"),
        });
        expect(underGrant).toMatchObject({ outcome: "performed" });
      });

      it("reports the host's off-site refusal of a target in another site's frame as a code check", async () => {
        host.refuseNext("describe", {
          status: "off-site",
          message: "the element is in a frame on another site",
        });

        const outcome = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "next",
        });

        expect(outcome).toMatchObject({ step: "code-checks" });
        expect(checkersAsked()).toEqual([]);
      });
    });

    describe("consent", () => {
      it("shows the consent checker every request in order, and the whole action, its released value included", async () => {
        sessions.addIntent({
          authorizedBy: "intent-b",
          prompt: "reorder them",
        });
        await performBlindAction(deps(), {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e4"),
          value: { kind: "ref", token: release(SHOP, "ada@example.com") },
          goal: "enter my email",
        });

        const [consent] = asked;
        expect(consent).toMatchObject({
          role: "consent-checker",
          site: SHOP,
          shown: expect.arrayContaining([
            { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] },
          ]),
        });
        for (
          const shown of [
            "> buy blue socks",
            "> reorder them",
            "> enter my email",
            `> fill on ${SHOP}, entering "ada@example.com"`,
          ]
        ) {
          expect(consent.question).toContain(shown);
        }
        expect(consent.question.indexOf("> buy blue socks")).toBeLessThan(
          consent.question.indexOf("> reorder them"),
        );
      });

      it("asks for each request to be judged by its own words, so that a reply is not read as what it answered", async () => {
        sessions = scope({
          consent: {
            intents: [{ authorizedBy: "intent-2", prompt: "yes" }],
            standingGrants: [],
          },
        });
        const name = await open("locked-down", `${SHOP}/`);
        host.setElement(name, "@e3", PLAIN_LINK);
        await performBlindAction(deps(), {
          action: "click",
          session: name,
          node: nodeOn(name),
          goal: "buy blue socks",
        });

        const { question } = asked[0];
        expect(question).toContain(
          'Each covers only what its own words ask for: a request that names no act, such as "yes" or "go ahead", covers nothing, whatever it may have answered. One that takes back or narrows what an earlier one asked for does so.',
        );
        // The reply is all of the person's words the checker is shown, under
        // the name it would answer with.
        expect(question).toContain("asked for does so.\nrequest 1:\n> yes\n");
        expect(question.match(/^> /gm)).toHaveLength(3);
      });

      it("acts on a standing grant alone, quoting the grant to the consent checker", async () => {
        sessions = scope({
          consent: {
            intents: [],
            standingGrants: [{ want: "want-1", text: "reorder my socks" }],
          },
        });
        const name = await open("locked-down", `${SHOP}/`);
        host.setElement(name, "@e3", PLAIN_LINK);

        const outcome = await performBlindAction(deps(), {
          action: "click",
          session: name,
          node: nodeOn(name),
          goal: "reorder socks",
        });

        expect(outcome).toMatchObject({ outcome: "performed" });
        expect(asked[0].question).toContain("> reorder my socks");
      });

      it("refuses an action the consent checker finds outside the person's consent, before the page is described", async () => {
        verdicts.consent = false;

        const outcome = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "delete the account",
        });

        expect(outcome).toMatchObject({ outcome: "refused", step: "consent" });
        expect(host.actionsOn(shop)).toEqual(["session-open"]);
      });
    });

    it("refuses an action whose page stopped being verified while the checkers ran", async () => {
      const outcome = await performBlindAction(
        deps({
          pcConfidentiality: [webAccountDataConfidentiality(PERSON, SHOP)],
          runAgent: async (spec) => {
            if (spec.role === "checker") {
              host.setTls(shop, false);
              await sessions.perform(shop, {
                action: "snapshot",
                interactive: true,
              });
            }
            return await runAgent(spec);
          },
        }),
        {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "open the next page",
        },
      );

      expect(outcome).toMatchObject({
        step: "code-checks",
        reason: expect.stringContaining("verified TLS"),
      });
      expect(host.actionsOn(shop)).not.toContain("click");
    });

    it("labels a consent refusal with what the consent checker read", async () => {
      verdicts.consent = false;
      const outcome = await performBlindAction(
        deps({
          runAgent: async (spec) => ({
            ...await runAgent(spec),
            confidentiality: [CONNECTOR_CAVEAT],
          }),
        }),
        {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "open the next page",
        },
      );

      expect(outcome).toMatchObject({
        step: "consent",
        confidentiality: [CONNECTOR_CAVEAT],
      });
    });

    describe("describe", () => {
      it("refuses a target the host no longer finds, and runs no checker", async () => {
        const outcome = await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop, "@e9"),
          goal: "open the next page",
        });

        expect(outcome).toMatchObject({ outcome: "refused", step: "describe" });
        expect(checkersAsked()).toEqual([]);
        expect(host.actionsOn(shop)).toEqual(["session-open", "describe"]);
      });

      describe("a field the page marks", () => {
        const NO_FORM = { password: false, oneTimeCode: false, card: false };
        const fields = {
          "@e5": { ...EMAIL_FIELD, inputType: "password", name: "Password" },
          "@e6": {
            ...EMAIL_FIELD,
            inputType: "text",
            autocomplete: "section-login current-password",
          },
          "@e7": { ...EMAIL_FIELD, autocomplete: "cc-number" },
          "@e8": { ...EMAIL_FIELD, formHas: { ...NO_FORM, password: true } },
        };
        const enter = (
          ref: keyof typeof fields,
          action: "fill" | "type" = "fill",
        ) =>
          performBlindAction(deps(), {
            action,
            session: shop,
            node: nodeOn(shop, ref),
            value: { kind: "composed", text: "4111 1111 1111 1111" },
            goal: "check out",
          });

        beforeEach(() => {
          for (const [ref, element] of Object.entries(fields)) {
            host.setElement(shop, ref, element);
          }
        });

        it("refuses a value entered into a password field, by its type or its autocomplete, and runs no checker, and clicks one", async () => {
          const outcomes = [await enter("@e5"), await enter("@e6", "type")];
          const refusedActions = host.actionsOn(shop);
          const click = await performBlindAction(deps(), {
            action: "click",
            session: shop,
            node: nodeOn(shop, "@e5"),
            goal: "show the password field",
          });

          for (const outcome of outcomes) {
            expect(outcome).toMatchObject({
              outcome: "refused",
              step: "describe",
              reason: "no agent enters a value into a password field",
            });
          }
          expect(refusedActions).toEqual([
            "session-open",
            "describe",
            "describe",
          ]);
          expect(click).toMatchObject({ outcome: "performed" });
          expect(host.actionsOn(shop).at(-1)).toBe("click");
        });

        it("enters a value into a card field, and into another field of a form with a password field, under the checkers", async () => {
          const card = await enter("@e7");
          const username = await enter("@e8", "type");

          expect(card).toMatchObject({ outcome: "performed" });
          expect(username).toMatchObject({ outcome: "performed" });
          expect(checkersAsked()).toEqual([
            "goal",
            "scam",
            "side-effect",
            "goal",
            "scam",
            "side-effect",
          ]);
          expect(host.actionsOn(shop).filter((action) => action !== "describe"))
            .toEqual(["session-open", "fill", "type"]);
        });
      });
    });

    describe("checkers", () => {
      for (
        const [checker, verdict] of [
          ["goal", false],
          ["scam", true],
          ["side-effect", true],
        ] as const
      ) {
        it(`refuses the action when the ${checker} checker answers ${verdict}, telling of the page`, async () => {
          verdicts[checker] = verdict;

          const outcome = await performBlindAction(deps(), {
            action: "click",
            session: shop,
            node: nodeOn(shop),
            goal: "buy blue socks",
          });

          // Which checkers ran tells what the description showed.
          expect(outcome).toEqual({
            outcome: "refused",
            step: "checkers",
            reason: "a checker refused it",
            confidentiality: [
              ...sessions.confidentialityOf(sessions.session(shop)!, undefined),
              ...READ_BY_CHECKER,
              ...READ_BY_CHECKER,
              ...READ_BY_CHECKER,
            ],
          });
          expect(host.actionsOn(shop)).toEqual(["session-open", "describe"]);
        });
      }

      it("refuses the action when a checker gives no answer", async () => {
        const outcome = await performBlindAction(
          deps({
            runAgent: (spec) =>
              spec.role === "checker" && spec.checker === "scam"
                ? Promise.resolve({
                  id: "run-scam",
                  status: "no-answer",
                  confidentiality: [],
                })
                : runAgent(spec),
          }),
          {
            action: "click",
            session: shop,
            node: nodeOn(shop),
            goal: "next page",
          },
        );

        expect(outcome).toMatchObject({ step: "checkers" });
        expect(receipts.at(-1)).toMatchObject({
          verdicts: expect.arrayContaining([{ by: "scam", verdict: null }]),
        });
      });
    });

    describe("open", () => {
      it("opens an address with consent alone, showing the consent checker the address", async () => {
        const outcome = await performBlindAction(deps(), {
          action: "open",
          session: shop,
          url: { address: `${SHOP}/orders` },
          goal: "see my orders",
        });

        expect(outcome).toMatchObject({ outcome: "performed" });
        expect(host.actionsOn(shop)).toEqual(["session-open", "open"]);
        expect(asked.map((spec) => spec.role)).toEqual(["consent-checker"]);
        expect(asked[0].question).toContain(`${SHOP}/orders`);
      });

      it("refuses a URL reference this run does not hold, and opens one it does", async () => {
        const sent = host.requests.length;
        const unknown = await performBlindAction(deps(), {
          action: "open",
          session: shop,
          url: { token: "url-999" },
          goal: "go back",
        });
        const held = await performBlindAction(deps(), {
          action: "open",
          session: shop,
          url: { token: await urlRefOn(shop) },
          goal: "go back",
        });

        expect(unknown).toMatchObject({
          outcome: "refused",
          step: "code-checks",
          reason: expect.stringContaining("names nothing this run holds"),
        });
        expect(held).toMatchObject({ outcome: "performed" });
        // The get url, and the open.
        expect(host.requests.length).toBe(sent + 2);
      });

      it("opens a URL reference its own session or a read-only session minted", async () => {
        const web = await open("read-only", `${SHOP}/socks`);
        const own = await urlRefOn(shop);
        const fromWeb = await urlRefOn(web);

        const outcomes = [
          await performBlindAction(deps(), {
            action: "open",
            session: shop,
            url: { token: own },
            goal: "go back",
          }),
          await performBlindAction(deps(), {
            action: "open",
            session: shop,
            url: { token: fromWeb },
            goal: "see the socks",
          }),
        ];

        expect(outcomes).toMatchObject([
          { outcome: "performed" },
          { outcome: "performed" },
        ]);
        expect(host.operationsOn(shop).at(-1)).toMatchObject({
          action: "open",
          url: { kind: "url-ref" },
        });
      });

      it("refuses a URL reference another locked-down session minted, or one on another site, and an address that is not on the session's https site", async () => {
        const other = await open("locked-down", `${SHOP}/wishlist`);
        const bank = await open("read-only", "https://bank.example/");
        const otherRef = await urlRefOn(other, caveats(SHOP));
        const elsewhere = await urlRefOn(
          bank,
          caveats("https://bank.example"),
        );

        const byOtherRef = await performBlindAction(deps(), {
          action: "open",
          session: shop,
          url: { token: otherRef },
          goal: "go",
        });
        const byForeignRef = await performBlindAction(deps(), {
          action: "open",
          session: shop,
          url: { token: elsewhere },
          goal: "go",
        });
        const asks = asked.length;
        const byAddress = [];
        for (
          const address of [
            "https://bank.example/",
            "http://shop.example/",
            "https://localhost/",
            "shop.example",
          ]
        ) {
          byAddress.push(
            await performBlindAction(deps(), {
              action: "open",
              session: shop,
              url: { address },
              goal: "go",
            }),
          );
        }
        host.refuseNext("site-of", { status: "failed", message: "no" });
        byAddress.push(
          await performBlindAction(deps(), {
            action: "open",
            session: shop,
            url: { address: `${SHOP}/socks` },
            goal: "go",
          }),
        );

        expect(byOtherRef).toMatchObject({
          step: "code-checks",
          confidentiality: caveats(SHOP),
        });
        expect(byForeignRef).toMatchObject({
          step: "code-checks",
          confidentiality: caveats("https://bank.example"),
        });
        for (const outcome of byAddress) {
          expect(outcome).toMatchObject({
            outcome: "refused",
            step: "code-checks",
          });
        }
        expect(asked.length).toBe(asks);
        expect(host.actionsOn(shop)).not.toContain("open");
      });
    });
  });

  describe("performSignIn()", () => {
    it("signs the session in after the consent checker and every checker of an elevated action agree", async () => {
      const outcome = await performSignIn(deps(), {
        session: shop,
        from: "owner",
        purpose: "check my order",
      });

      expect(outcome).toMatchObject({
        outcome: "performed",
        handoff: "done",
        confidentiality: expect.arrayContaining(READ_BY_CHECKER),
      });
      expect(outcome).not.toHaveProperty("copied");
      expect(checkersAsked()).toEqual(["goal", "scam", "side-effect"]);
      expect(asked[0].question).toContain(
        `sign in to ${SHOP} to check my order`,
      );
      expect(host.operationsOn(shop).at(-1)).toEqual({
        action: "sign-in",
        from: "owner",
      });
      expect(receipts.at(-1)).toMatchObject({
        action: "sign-in",
        from: "owner",
        tier: "elevated",
        outcome: "performed",
        handoff: "done",
      });
    });

    it("copies nothing without consent, when a checker refuses, or on a read-only session", async () => {
      const web = await open("read-only", "https://news.example/");
      const signIn = (session: string) =>
        performSignIn(deps(), {
          session,
          from: "weaver-profile",
          purpose: "browse",
        });
      const outcomes = [];
      verdicts.consent = false;
      outcomes.push(await signIn(shop));
      verdicts.consent = true;
      verdicts.scam = true;
      outcomes.push(await signIn(shop));
      outcomes.push(await signIn(web));

      expect(outcomes.map((outcome) => "step" in outcome && outcome.step))
        .toEqual(["consent", "checkers", "code-checks"]);
      expect(host.actionsOn(shop)).toEqual(["session-open"]);
    });
  });

  describe("performHandOff()", () => {
    const handOff = (
      session: string,
      overrides: Partial<BlindActionDeps> = {},
    ) =>
      performHandOff(deps(overrides), {
        session,
        reason: "choice",
        purpose: "pay for the socks",
      });

    for (const ended of ["done", "declined"] as const) {
      it(`asks the person once consent and every checker of an elevated action agree, and says they ended it as ${ended}`, async () => {
        host.setHandoffEnds(ended);
        const outcome = await handOff(shop);

        expect(outcome).toMatchObject({
          outcome: "performed",
          handoff: ended,
          confidentiality: expect.arrayContaining([
            ...READ_BY_CHECKER,
            webAccountDataConfidentiality(PERSON, SHOP),
          ]),
        });
        expect(asked.map(({ role }) => role)).toEqual([
          "consent-checker",
          "checker",
          "checker",
          "checker",
        ]);
        expect(checkersAsked()).toEqual(["goal", "scam", "side-effect"]);
        for (const { question } of asked) {
          expect(question).toContain(
            `have the person act on ${SHOP} (choice) to pay for the socks`,
          );
        }
        expect(host.operationsOn(shop).at(-1)).toEqual({
          action: "handoff",
          reason: "choice",
        });
        expect(receipts).toEqual([expect.objectContaining({
          type: "action",
          session: shop,
          site: SHOP,
          action: "hand-off",
          reason: "choice",
          goal: `have the person act on ${SHOP} (choice) to pay for the socks`,
          tier: "elevated",
          verdicts: [
            { by: "consent", verdict: true },
            { by: "goal", verdict: true },
            { by: "scam", verdict: false },
            { by: "side-effect", verdict: false },
          ],
          outcome: "performed",
          handoff: ended,
          proposalDigest: expect.stringMatching(/^[0-9a-f]{64}$/),
          actionDigest: expect.stringMatching(/^[0-9a-f]{64}$/),
        })]);
      });
    }

    it("leaves the session holding account data before the checkers start, and whatever they say", async () => {
      host = new FakeBrowserHost({ touched: false });
      sessions = scope();
      const quiet = await open("locked-down", `${SHOP}/`);
      const held = () => sessions.sessionLabelOf(quiet);
      const before = held();
      verdicts.consent = false;
      await handOff(quiet);
      const unconsented = held();
      verdicts.consent = true;
      verdicts.scam = true;
      const during: (readonly CfcConfClause[])[] = [];
      await handOff(quiet, {
        runAgent: (spec) => {
          if (spec.role === "checker") during.push(held());
          return runAgent(spec);
        },
      });

      expect(before).toEqual([]);
      expect(unconsented).toEqual([]);
      const account = [
        normalizeClause(webAccountDataConfidentiality(PERSON, SHOP)),
      ];
      expect(during).toEqual([account, account, account]);
      expect(held()).toEqual(account);
      expect(host.actionsOn(quiet)).toEqual(["session-open"]);
    });

    it("does not ask the person without consent, when a checker refuses, from a context the site may not have, while the session is away, or on a read-only session", async () => {
      const web = await open("read-only", "https://news.example/");
      const outcomes = [];
      verdicts.consent = false;
      outcomes.push(await handOff(shop));
      verdicts.consent = true;
      verdicts["side-effect"] = true;
      outcomes.push(await handOff(shop));
      verdicts["side-effect"] = false;
      outcomes.push(
        await handOff(shop, {
          pcConfidentiality: [
            webAccountDataConfidentiality(PERSON, "https://bank.example"),
          ],
        }),
      );
      outcomes.push(await handOff(web));
      host.setAway(shop, "https://pay.example");
      await sessions.perform(shop, { action: "get", kind: "url" });
      outcomes.push(await handOff(shop));

      expect(outcomes.map((outcome) => "step" in outcome && outcome.step))
        .toEqual([
          "consent",
          "checkers",
          "code-checks",
          "code-checks",
          "code-checks",
        ]);
      expect(
        host.requests.filter(({ operation }) => operation.action === "handoff"),
      ).toEqual([]);
      expect(
        receipts.map((receipt) =>
          receipt.type === "action" && [receipt.action, receipt.outcome]
        ),
      ).toEqual(outcomes.map(() => ["hand-off", "refused"]));
    });

    it("leaves a page with another site's frame to no checker, so that no hand-off or other checked action follows on it", async () => {
      host.setFrames(shop, ["https://pay.example"]);
      const first = await handOff(shop);
      const again = await handOff(shop);
      host.setFrames(shop, []);
      await performBlindAction(deps(), {
        action: "open",
        session: shop,
        url: { address: `${SHOP}/orders` },
        goal: "see the order",
      });
      const elsewhere = await handOff(shop);

      expect(first).toMatchObject({ outcome: "performed" });
      expect(again).toMatchObject({ outcome: "refused", step: "checkers" });
      expect(elsewhere).toMatchObject({ outcome: "performed" });
    });

    for (const step of ["handoff", "sign-in"] as const) {
      it(`takes no ${step} on a page that lost its verified TLS while the checkers ran`, async () => {
        const overrides: Partial<BlindActionDeps> = {
          pcConfidentiality: [webAccountDataConfidentiality(PERSON, SHOP)],
          runAgent: async (spec) => {
            if (spec.role === "checker") {
              host.setTls(shop, false);
              await sessions.perform(shop, { action: "get", kind: "title" });
            }
            return runAgent(spec);
          },
        };
        await sessions.perform(shop, { action: "get", kind: "title" });
        const outcome = step === "handoff"
          ? await handOff(shop, overrides)
          : await performSignIn(deps(overrides), {
            session: shop,
            from: "weaver-profile",
            purpose: "check my order",
          });

        expect(outcome).toMatchObject({
          outcome: "refused",
          step: "code-checks",
          confidentiality: expect.arrayContaining(READ_BY_CHECKER),
        });
        expect(checkersAsked()).toEqual(["goal", "scam", "side-effect"]);
        expect(host.actionsOn(shop)).not.toContain(step);
      });
    }

    it("reports the host's refusal, and records it", async () => {
      host.refuseNext("handoff", { status: "failed", message: "withdrawn" });

      expect(await handOff(shop)).toMatchObject({
        outcome: "failed",
        code: "failed",
        confidentiality: expect.arrayContaining(READ_BY_CHECKER),
      });
      expect(receipts.at(-1)).not.toHaveProperty("handoff");
      expect(receipts.at(-1)).toMatchObject({
        action: "hand-off",
        outcome: "failed",
      });
    });
  });

  describe("a request that asks the person", () => {
    const kinds = {
      "hand-off": (session: string, overrides: Partial<BlindActionDeps> = {}) =>
        performHandOff(deps(overrides), {
          session,
          reason: "choice",
          purpose: "pay for the socks",
        }),
      "sign-in": (session: string, overrides: Partial<BlindActionDeps> = {}) =>
        performSignIn(deps(overrides), {
          session,
          from: "owner",
          purpose: "check my order",
        }),
    };
    const asksOf = () =>
      host.requests.filter(({ operation }) =>
        operation.action === "handoff" || operation.action === "sign-in"
      );

    for (const [kind, ask] of Object.entries(kinds)) {
      it(`keeps every agent off the session until they answer a ${kind}, and off no other`, async () => {
        const other = await open("locked-down", "https://bank.example/");
        const person = host.keepPersonWaiting();
        const requests = host.requests.length;
        const waiting = ask(shop);
        await person.asked;
        const meanwhile = [
          await sessions.perform(shop, {
            action: "snapshot",
            interactive: true,
          }),
          await sessions.perform(shop, { action: "get", kind: "url" }),
          await sessions.perform(shop, { action: "session-close" }),
        ];
        const elsewhere = await sessions.perform(other, {
          action: "snapshot",
          interactive: true,
        });
        const sent = host.requests.slice(requests).map(({ session }) =>
          session
        );
        person.answer();
        const outcome = await waiting;
        const after = await sessions.perform(shop, {
          action: "snapshot",
          interactive: true,
        });

        expect(meanwhile.map(({ status }) => status))
          .toEqual(["failed", "failed", "failed"]);
        expect(sessions.session(shop)).toBeDefined();
        expect(elsewhere.status).toBe("ok");
        expect(sent).toEqual([shop, other]);
        expect(outcome).toMatchObject({ outcome: "performed" });
        expect(after.status).toBe("ok");
      });

      it(`ends, for a ${kind}, with the run, and leaves the session to be used`, async () => {
        const abort = new AbortController();
        const person = host.keepPersonWaiting();
        const waiting = ask(shop, { signal: abort.signal });
        await person.asked;
        abort.abort(new Error("withdrawn"));

        await expect(waiting).rejects.toThrow("withdrawn");
        expect(receipts.at(-1)).toMatchObject({
          action: kind,
          outcome: "failed",
          verdicts: [],
          label: {
            confidentiality: sessions.confidentialityOf(
              sessions.session(shop)!,
              undefined,
            ),
          },
        });
        expect(receipts.at(-1)).not.toHaveProperty("handoff");
        expect(receipts.at(-1)).not.toHaveProperty("proposalDigest");
        expect(
          (await sessions.perform(shop, { action: "get", kind: "title" }))
            .status,
        ).toBe("ok");
      });

      it(`is not made again for the site, on any session of it, once they declined a ${kind}`, async () => {
        const again = await open("locked-down", `${SHOP}/orders`);
        const bank = await open("locked-down", "https://bank.example/");
        host.setHandoffEnds("declined");
        const declined = await ask(shop);
        host.setHandoffEnds("done");
        const asks = asksOf().length;
        const judged = asked.length;
        const refused = [await ask(shop), await ask(again)];

        expect(declined).toMatchObject({
          outcome: "performed",
          handoff: "declined",
        });
        for (const outcome of refused) {
          expect(outcome).toMatchObject({
            outcome: "refused",
            step: "code-checks",
          });
        }
        expect(asksOf().length).toBe(asks);
        expect(asked.length).toBe(judged);
        expect(await ask(bank)).toMatchObject({ outcome: "performed" });
        // Another run asks again.
        sessions = scope();
        expect(await ask(await open("locked-down", `${SHOP}/`)))
          .toMatchObject({ outcome: "performed" });
      });

      it(`tells, once they declined a ${kind}, what their answer and the session tell`, async () => {
        host = new FakeBrowserHost({ touched: false });
        sessions = scope();
        shop = await open("locked-down", `${SHOP}/`);
        const again = await open("locked-down", `${SHOP}/orders`);
        const bank = await open("locked-down", "https://bank.example/");
        const [sent] = caveats("https://sent.example");
        sessions.noteSent(again, [sent]);
        host.setHandoffEnds("declined");
        await ask(shop, {
          runAgent: async (spec) => ({
            ...await runAgent(spec),
            ...(spec.role === "checker"
              ? { confidentiality: [CONNECTOR_CAVEAT] }
              : {}),
          }),
        });
        const refused = await ask(again);
        const elsewhere = await ask(bank);

        expect(refused).toMatchObject({ step: "code-checks" });
        expect(refused.confidentiality).toEqual(
          expect.arrayContaining([CONNECTOR_CAVEAT, sent]),
        );
        expect(elsewhere.confidentiality).not.toContainEqual(CONNECTOR_CAVEAT);
        expect(elsewhere.confidentiality).not.toContainEqual(sent);
      });

      it(`is made only once the page has loaded over verified TLS, for a ${kind}`, async () => {
        host.setTls(shop, false);
        await sessions.perform(shop, { action: "snapshot", interactive: true });
        const before = asksOf().length;
        const unverified = await ask(shop);
        host.setTls(shop, true);
        await sessions.perform(shop, { action: "snapshot", interactive: true });
        const verified = await ask(shop);

        expect(unverified).toMatchObject({
          outcome: "refused",
          step: "code-checks",
          reason: expect.stringContaining("verified TLS"),
        });
        expect(verified).toMatchObject({ outcome: "performed" });
        expect(asksOf()).toHaveLength(before + 1);
      });

      it(`is made again after a ${kind} they finished, and after a failure`, async () => {
        host.refuseNext(kind === "hand-off" ? "handoff" : "sign-in", {
          status: "failed",
          message: "no",
        });

        expect(await ask(shop)).toMatchObject({ outcome: "failed" });
        expect(await ask(shop)).toMatchObject({ handoff: "done" });
        expect(await ask(shop)).toMatchObject({ handoff: "done" });
      });
    }

    it("is not one that copies a sign-in the person made", async () => {
      let meanwhile: Promise<{ status: string }> | undefined;
      sessions = new BrowsingSessions({
        perform: async (request, signal) => {
          if (request.operation.action === "sign-in") {
            // Once the harness has sent the copy, and before it ends.
            await Promise.resolve();
            meanwhile = sessions.perform(shop, {
              action: "get",
              kind: "title",
            });
          }
          return await host.perform(request, signal);
        },
      }, {
        person: PERSON,
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: "buy blue socks" }],
          standingGrants: [],
        },
        mintNameSuffix: () => `${++counter}`,
      });
      shop = await open("locked-down", `${SHOP}/`);
      const copy = await performSignIn(deps(), {
        session: shop,
        from: "weaver-profile",
        purpose: "check my order",
      });

      expect(copy).toMatchObject({ outcome: "performed" });
      expect(await meanwhile).toMatchObject({ status: "ok" });
    });

    it("tells the checkers of a sign-in whether the person is asked for it", async () => {
      await kinds["sign-in"](shop);
      const owner = asked.find(({ role }) => role === "checker")?.question;
      asked = [];
      await performSignIn(deps(), {
        session: shop,
        from: "weaver-profile",
        purpose: "check my order",
      });
      const copied = asked.find(({ role }) => role === "checker")?.question;

      expect(owner).toContain("ask the person to sign in to this site");
      expect(copied).not.toContain("ask the person");
      for (const question of [owner, copied]) {
        expect(question).toContain("copy the person's sign-in for this site");
      }
    });

    it("is not made, of two judged at once for a site, once the person declined the other", async () => {
      const again = await open("locked-down", `${SHOP}/orders`);
      host.setHandoffEnds("declined");
      const judged = Promise.withResolvers<void>();
      const second = kinds["hand-off"](again, {
        runAgent: async (spec) => {
          if (spec.role === "checker") await judged.promise;
          return await runAgent(spec);
        },
      });
      const first = await kinds["hand-off"](shop);
      judged.resolve();

      expect(first).toMatchObject({ handoff: "declined" });
      expect(await second).toMatchObject({
        outcome: "refused",
        step: "code-checks",
      });
      expect(asksOf()).toHaveLength(1);
    });

    it("is declined by kind: a declined hand-off leaves a sign-in, and a declined sign-in a hand-off and a copy", async () => {
      const copy = () =>
        performSignIn(deps(), {
          session: shop,
          from: "weaver-profile",
          purpose: "check my order",
        });
      host.setHandoffEnds("declined");
      await kinds["hand-off"](shop);
      expect(await kinds["sign-in"](shop)).toMatchObject({
        handoff: "declined",
      });
      expect(await copy()).toMatchObject({ outcome: "performed" });

      sessions = scope();
      const fresh = await open("locked-down", `${SHOP}/`);
      await kinds["sign-in"](fresh);
      expect(await kinds["hand-off"](fresh)).toMatchObject({
        handoff: "declined",
      });
    });

    it("reaches the host in no words of an agent", async () => {
      await kinds["hand-off"](shop);
      await kinds["sign-in"](shop);

      expect(asksOf().map(({ operation }) => operation)).toEqual([
        { action: "handoff", reason: "choice" },
        { action: "sign-in", from: "owner" },
      ]);
    });
  });

  describe("what those who judge an action read", () => {
    const consented = caveats("https://consented.example");
    const checked = caveats("https://checked.example");

    /** Has each judge read something of its own. */
    const reading: RunBrowsingAgent = async (spec) => ({
      ...await runAgent(spec),
      confidentiality: spec.role === "checker" ? checked : consented,
    });
    const actions: Record<
      string,
      (d: BlindActionDeps) => Promise<
        { confidentiality: readonly CfcConfClause[] }
      >
    > = {
      "a click": (d) =>
        performBlindAction(d, {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "open the next page",
        }),
      "an open that sends what was released": (d) =>
        performBlindAction({
          ...d,
          pcConfidentiality: [
            { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] },
          ],
        }, {
          action: "open",
          session: shop,
          url: { address: `${SHOP}/orders` },
          goal: "see the order",
        }),
      "a sign-in": (d) =>
        performSignIn(d, {
          session: shop,
          from: "owner",
          purpose: "check my order",
        }),
      "a hand-off": (d) =>
        performHandOff(d, { session: shop, reason: "choice", purpose: "pay" }),
    };

    beforeEach(async () => {
      await sessions.perform(shop, { action: "get", kind: "title" });
    });

    for (const [what, perform] of Object.entries(actions)) {
      it(`labels ${what} that happened, and one a checker refused, and joins the session's label once they agree`, async () => {
        verdicts.scam = true;
        const refused = await perform(deps({ runAgent: reading }));
        const before = sessions.sessionLabelOf(shop);
        verdicts.scam = false;
        const performed = await perform(deps({ runAgent: reading }));

        expect(refused).toMatchObject({ outcome: "refused" });
        expect(performed).toMatchObject({ outcome: "performed" });
        for (const { confidentiality } of [refused, performed]) {
          expect(confidentiality).toEqual(
            expect.arrayContaining([...consented, ...checked]),
          );
        }
        for (const clause of checked) {
          expect(before).not.toContainEqual(clause);
        }
        expect(sessions.sessionLabelOf(shop)).toEqual(
          expect.arrayContaining([...consented, ...checked]),
        );
      });
    }

    it("labels a refusal of the description, and a failure of the host", async () => {
      const missing = await performBlindAction(deps({ runAgent: reading }), {
        action: "click",
        session: shop,
        node: nodeOn(shop, "@e9"),
        goal: "open the next page",
      });
      host.refuseNext("click", { status: "failed", message: "no" });
      const failed = await actions["a click"](deps({ runAgent: reading }));

      expect(missing).toMatchObject({
        step: "describe",
        confidentiality: expect.arrayContaining(consented),
      });
      expect(failed).toMatchObject({
        outcome: "failed",
        code: "failed",
        confidentiality: expect.arrayContaining([...consented, ...checked]),
      });
    });

    it("is of a hand-off in words that say so", async () => {
      await actions["a hand-off"](deps());

      expect(asked[0].question).toContain(
        `on ${SHOP}: hand the page to the person to act on (choice)`,
      );
      expect(asked[1].question).toContain(
        "ask the person to act on this page themself (choice), as it stands now. The action is elevated.",
      );
    });
  });

  describe("a run that was stopped", () => {
    it("leaves a receipt of the hand-off it was waiting on", async () => {
      const abort = new AbortController();
      const waiting = performHandOff(
        deps({
          signal: abort.signal,
          runAgent: (spec) => {
            if (spec.role === "checker") {
              abort.abort(new Error("withdrawn"));
            }
            return runAgent(spec);
          },
        }),
        { session: shop, reason: "choice", purpose: "pay" },
      );

      await expect(waiting).rejects.toThrow("withdrawn");
      expect(receipts).toEqual([expect.objectContaining({
        action: "hand-off",
        reason: "choice",
        outcome: "failed",
      })]);
      expect(host.actionsOn(shop)).not.toContain("handoff");
    });

    it("sends the host nothing more, even for an action whose checks passed", async () => {
      const abort = new AbortController();
      const before = host.requests.length;
      const acting = performBlindAction(
        deps({
          signal: abort.signal,
          runAgent: (spec) => {
            if (spec.role === "consent-checker") {
              abort.abort(new Error("withdrawn"));
            }
            return runAgent(spec);
          },
        }),
        {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "open the next page",
        },
      );

      await expect(acting).rejects.toThrow("withdrawn");
      expect(host.requests.length).toBe(before);
    });
  });

  describe("a standing grant that ends while the run goes on", () => {
    const GRANT = { want: "want-1", text: "reorder wool socks" };

    /** A run holding the grant and `intents`, and the grant's end. */
    const granted = async (
      intents: BrowsingSessionsOptions["consent"]["intents"] = [],
    ) => {
      const ends = new AbortController();
      sessions = scope({
        consent: { intents, standingGrants: [GRANT] },
        standingGrantEnds: ends.signal,
      });
      shop = await open("locked-down", `${SHOP}/cart`);
      host.setElement(shop, "@e3", PLAIN_LINK);
      return ends;
    };
    const click = (overrides: Partial<BlindActionDeps> = {}) =>
      performBlindAction(deps(overrides), {
        action: "click",
        session: shop,
        node: nodeOn(shop),
        goal: "open the next page",
      });

    it("withdraws the request to the person made under it, and sends nothing more for a run it was the only consent of", async () => {
      const ends = await granted();
      const before = await click();
      const person = host.keepPersonWaiting();
      const waiting = performHandOff(deps(), {
        session: shop,
        reason: "choice",
        purpose: "pay for the socks",
      });
      await person.asked;
      ends.abort();
      const outcome = await waiting;
      const requests = host.requests.length;
      const after = await sessions.perform(shop, {
        action: "get",
        kind: "url",
      });

      expect(before).toMatchObject({ outcome: "performed" });
      expect(outcome).toMatchObject({ outcome: "failed", code: "failed" });
      expect(after).toEqual({
        status: "failed",
        message: "the person's consent to this run has ended",
      });
      expect(host.requests.length).toBe(requests);
      expect(sessions.holdsConsent("want:want-1")).toBe(false);
      expect(sessions.consent.standingGrants).toEqual([]);
    });

    it("sends nothing that the consent checker found only the grant covers once it has ended, and judges what follows by the consent that remains", async () => {
      const ends = await granted([{
        authorizedBy: "intent-1",
        prompt: "buy blue socks",
      }]);
      naming = "standing grant 1";
      const requests = host.requests.length;
      const judgedUnder = await click({
        runAgent: (spec) => {
          if (spec.role === "consent-checker") ends.abort();
          return runAgent(spec);
        },
      });
      const sent = host.requests.length;
      const judgedReceipt = receipts.at(-1);
      naming = undefined;
      const later = await click();
      const question = asked.findLast((spec) =>
        spec.role === "consent-checker"
      );

      expect(judgedUnder).toMatchObject({
        outcome: "refused",
        step: "consent",
      });
      expect(sent).toBe(requests);
      expect(judgedReceipt).not.toHaveProperty("consent");
      expect(host.actionsOn(shop).slice(-2)).toEqual(["describe", "click"]);
      expect(later).toMatchObject({ outcome: "performed" });
      expect(receipts.at(-1)).toMatchObject({ consent: "intent-1" });
      expect(question?.role === "consent-checker" && question.question)
        .not.toContain(GRANT.text);
      expect(sessions.holdsConsent("intent-1")).toBe(true);
      expect(sessions.holdsConsent("want:want-1")).toBe(false);
    });

    it("sends an action that the consent checker found the person's request covers, though the grant ends while it is judged, and cites that request", async () => {
      const ends = await granted([{
        authorizedBy: "intent-1",
        prompt: "buy blue socks",
      }]);
      const requests = host.requests.length;

      const outcome = await click({
        runAgent: (spec) => {
          if (spec.role === "consent-checker") ends.abort();
          return runAgent(spec);
        },
      });

      expect(outcome).toMatchObject({ outcome: "performed" });
      expect(host.requests.length).toBe(requests + 2);
      expect(receipts.at(-1)).toMatchObject({
        consent: "intent-1",
        verdicts: expect.arrayContaining([{ by: "consent", verdict: true }]),
      });
    });

    it("keeps asking the person for what the consent checker found their own request covers, though the grant ends while they are asked", async () => {
      const ends = await granted([{
        authorizedBy: "intent-1",
        prompt: "buy blue socks",
      }]);
      const person = host.keepPersonWaiting();
      const waiting = performHandOff(deps(), {
        session: shop,
        reason: "choice",
        purpose: "pay for the socks",
      });
      await person.asked;
      ends.abort();
      person.answer();

      expect(await waiting).toMatchObject({
        outcome: "performed",
        handoff: "done",
      });
      expect(receipts.at(-1)).toMatchObject({ consent: "intent-1" });
    });

    it("gives a run whose grant ended before it started none of it", async () => {
      const ends = new AbortController();
      ends.abort();
      sessions = scope({
        consent: { intents: [], standingGrants: [GRANT] },
        standingGrantEnds: ends.signal,
      });
      const requests = host.requests.length;

      expect(
        await sessions.perform(undefined, {
          action: "site-of",
          hosts: ["a.example"],
        }),
      ).toMatchObject({ status: "failed" });
      expect(host.requests.length).toBe(requests);
      expect(sessions.standingGrantEnds).toBeUndefined();
    });
  });

  describe("a browsing scope that ends while the run goes on", () => {
    it("lists, finds, reaches and opens none of the scope's locked-down sessions from then on, and keeps the job's read-only ones", async () => {
      const ends = new AbortController();
      sessions = scope({ scopeEnds: ends.signal });
      shop = await open("locked-down", `${SHOP}/cart`);
      const web = await open("read-only", "https://news.example/");
      const before = sessions.sessions.map(({ name }) => name);

      ends.abort();
      const requests = host.requests.length;
      const locked = await sessions.perform(shop, {
        action: "get",
        kind: "url",
      });
      const another = await sessions.perform(
        sessions.newSessionName("locked-down"),
        { action: "session-open", kind: "locked-down", url: `${SHOP}/` },
      );
      const sent = host.requests.length;
      const read = await sessions.perform(web, {
        action: "get",
        kind: "title",
      });

      expect(before).toEqual([shop, web]);
      expect(sessions.sessions.map(({ name }) => name)).toEqual([web]);
      expect(sessions.session(shop)).toBeUndefined();
      expect(sessions.session(web)?.kind).toBe("read-only");
      for (const refused of [locked, another]) {
        expect(refused).toEqual({
          status: "failed",
          message: "the browsing scope has ended",
        });
      }
      expect(sent).toBe(requests);
      expect(read.status).toBe("ok");
    });
  });

  describe("the digest of an action", () => {
    it("differs between two proposals of the same action, as the proposal's does, and covers the facts described", async () => {
      for (let index = 0; index < 2; index += 1) {
        await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "open the next page",
        });
      }

      const digests = receipts.flatMap((receipt) =>
        receipt.type === "action"
          ? [receipt.proposalDigest, receipt.actionDigest]
          : []
      );
      expect(new Set(digests).size).toBe(4);
      for (const digest of digests) {
        expect(digest).toMatch(/^[0-9a-f]{64}$/);
      }
    });
  });

  describe("a payment card number the person wrote", () => {
    const CARD = "4111111111111111";
    const DESCRIPTION = "the payment card number the person wrote, ending 1111";
    const NO_FORM = { password: false, oneTimeCode: false, card: false };
    const CARD_FIELD = {
      ...EMAIL_FIELD,
      inputType: "text",
      autocomplete: "cc-number",
      formHas: { ...NO_FORM, card: true },
    };
    const tokenIn = (words: string): string =>
      words.match(/card-[0-9a-f-]+/)?.[0] ?? "no token";
    const enterCard = (token: string, session = shop, at = "@e6") =>
      performBlindAction(deps(), {
        action: "fill",
        session,
        node: nodeOn(session, at),
        value: { kind: "ref", token },
        goal: "pay for the socks",
      });

    beforeEach(async () => {
      sessions = scope({
        consent: {
          intents: [{
            authorizedBy: "intent-1",
            prompt: "buy blue socks with 4111 1111 1111 1111, exp 12/29",
          }],
          standingGrants: [],
        },
      });
      shop = await open("locked-down", `${SHOP}/cart`);
      host.setElement(shop, "@e4", EMAIL_FIELD);
      host.setElement(shop, "@e6", CARD_FIELD);
      await sessions.perform(shop, { action: "get", kind: "title" });
    });

    it("holds the number under a token in the consent's words, the same token for the same number, and words for any number in words the run has no consent to", () => {
      const prompt = sessions.consent.intents[0].prompt;
      const token = tokenIn(prompt);

      expect(prompt).not.toMatch(/4111 ?1111/);
      expect(prompt).toBe(
        `buy blue socks with [${DESCRIPTION}: ${token}], exp 12/29`,
      );
      expect(sessions.cardRef(token)).toEqual({
        kind: "card",
        digits: CARD,
        description: DESCRIPTION,
        consents: ["intent-1"],
      });
      expect(sessions.referenceCards("again: 4111-1111-1111-1111", true))
        .toBe(`again: [${DESCRIPTION}: ${token}]`);
      // A number no consent's words hold is not held, whatever is said of
      // the words it is in.
      expect(sessions.referenceCards("or 5555 5555 5555 4444", true)).toBe(
        "or [the payment card number the person wrote, ending 4444, which this run cannot enter]",
      );
      expect(sessions.referenceCards("earlier: 4111-1111-1111-1111", false))
        .toBe(`earlier: [${DESCRIPTION}, which this run cannot enter]`);
      expect(sessions.referenceCards("or 5555 5555 5555 4444", false)).toBe(
        "or [the payment card number the person wrote, ending 4444, which this run cannot enter]",
      );
      expect(sessions.valueRef(token)).toBeUndefined();
    });

    it("names no number of a standing grant's words once the grant ends, unless the person's other words hold it too", () => {
      const ends = new AbortController();
      const granted = scope({
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: "buy socks" }],
          standingGrants: [{
            want: "want-1",
            text:
              "buy socks monthly with 5555 5555 5555 4444 or 4111 1111 1111 1111",
          }],
        },
        standingGrantEnds: ends.signal,
      });
      const [only = "none", shared = "none"] =
        granted.consent.standingGrants[0].text.match(/card-[0-9a-f-]+/g) ?? [];
      granted.addIntent({
        authorizedBy: "intent-2",
        prompt: "the card ending 1111 is 4111 1111 1111 1111",
      });
      const before = [granted.cardRef(only), granted.cardRef(shared)];
      ends.abort();

      expect(before.map((ref) => ref?.digits)).toEqual([
        "5555555555554444",
        CARD,
      ]);
      expect(granted.cardRef(only)).toBeUndefined();
      expect(granted.cardRef(shared)?.digits).toBe(CARD);
    });

    it("holds a number in a follow-up, and in a standing grant's words", () => {
      const words = sessions.addIntent({
        authorizedBy: "intent-2",
        prompt: "use 5555 5555 5555 4444 instead",
      });
      const granted = scope({
        consent: {
          intents: [],
          standingGrants: [{
            want: "want-1",
            text: "buy socks monthly with 5555 5555 5555 4444",
          }],
        },
      });
      const grantWords = granted.consent.standingGrants[0].text;

      expect(words).not.toContain("5555");
      expect(sessions.consent.intents[1].prompt).toBe(words);
      expect(sessions.cardRef(tokenIn(words))?.digits).toBe(
        "5555555555554444",
      );
      expect(grantWords).not.toContain("5555");
      expect(granted.cardRef(tokenIn(grantWords))?.digits).toBe(
        "5555555555554444",
      );
    });

    it("enters the number into a card form on a locked-down session's page loaded over verified TLS, as an elevated action whose judges see its description and token, never its digits", async () => {
      const token = tokenIn(sessions.consent.intents[0].prompt);
      const outcome = await enterCard(token);

      expect(outcome).toMatchObject({ outcome: "performed" });
      expect(checkersAsked()).toEqual(["goal", "scam", "side-effect"]);
      expect(host.operationsOn(shop).at(-1)).toEqual({
        action: "fill",
        ref: "@e6",
        value: { kind: "handle-value", text: CARD, description: DESCRIPTION },
      });
      expect(asked[0].question).toContain(`${DESCRIPTION} (${token})`);
      expect(JSON.stringify(asked)).not.toContain(CARD);
      expect(JSON.stringify(receipts)).not.toContain(CARD);
      expect(receipts.at(-1)).toMatchObject({
        action: "fill",
        tier: "elevated",
        outcome: "performed",
      });
    });

    it("enters the number only where the consent checker named a consent whose words hold it", async () => {
      sessions.addIntent({ authorizedBy: "intent-2", prompt: "and a hat" });
      const token = tokenIn(sessions.consent.intents[0].prompt);
      naming = "request 2";
      const other = await enterCard(token);
      naming = "request 1";
      const holding = await enterCard(token);

      expect(other).toMatchObject({
        outcome: "refused",
        step: "consent",
        reason:
          "the consent the consent checker named does not hold this payment card number in its words",
      });
      expect(holding).toMatchObject({ outcome: "performed" });
      expect(receipts.at(-1)).toMatchObject({ consent: "intent-1" });
      expect(host.actionsOn(shop).filter((action) => action === "fill"))
        .toEqual(["fill"]);
    });

    it("lets the consent checker name only a consent whose words hold the number, a standing grant's though a request covers the action too", async () => {
      sessions = scope({
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: "buy blue socks" }],
          standingGrants: [{
            want: "want-1",
            text: "buy blue socks monthly with 4111 1111 1111 1111",
          }],
        },
      });
      shop = await open("locked-down", `${SHOP}/cart`);
      host.setElement(shop, "@e6", CARD_FIELD);
      await sessions.perform(shop, { action: "get", kind: "title" });

      const outcome = await enterCard(
        tokenIn(sessions.consent.standingGrants[0].text),
      );
      const question = asked.find((spec) => spec.role === "consent-checker");

      expect(outcome).toMatchObject({ outcome: "performed" });
      expect(receipts.at(-1)).toMatchObject({ consent: "want:want-1" });
      expect(question).toMatchObject({ nameable: ["want:want-1"] });
      expect(question?.question).toContain(
        'whose own words hold that number: "standing grant 1".',
      );
    });

    it("lets the consent checker name only the request whose words hold the number, though a later request covers the action too", async () => {
      sessions.addIntent({
        authorizedBy: "intent-2",
        prompt: "and pay for them now",
      });
      // This checker names the latest consent it may name.
      const outcome = await performBlindAction(
        deps({
          runAgent: (spec) =>
            spec.role === "consent-checker"
              ? Promise.resolve({
                id: "run-consent",
                status: "answered",
                value: consentChoicesOf(spec.consent, spec.nameable).at(-1)
                  ?.name,
                confidentiality: [],
              })
              : runAgent(spec),
        }),
        {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e6"),
          value: {
            kind: "ref",
            token: tokenIn(sessions.consent.intents[0].prompt),
          },
          goal: "pay for the socks",
        },
      );

      expect(outcome).toMatchObject({ outcome: "performed" });
      expect(receipts.at(-1)).toMatchObject({ consent: "intent-1" });
    });

    it("enters the number through an element that tells of no account data only on a page that loaded over verified TLS, at planning and after the checkers ran", async () => {
      // A guest checkout: the node reference holds no account data and
      // nothing released, so only the card's own checks require verified TLS.
      const token = tokenIn(sessions.consent.intents[0].prompt);
      const plainNode = () =>
        sessions.mintRef({
          kind: "node",
          session: shop,
          ref: "@e6",
          confidentiality: [],
        });
      const fill = (overrides: Partial<BlindActionDeps> = {}) =>
        performBlindAction(deps(overrides), {
          action: "fill",
          session: shop,
          node: plainNode(),
          value: { kind: "ref", token },
          goal: "pay for the socks",
        });
      const verified = await fill();
      host.setTls(shop, false);
      await sessions.perform(shop, { action: "get", kind: "title" });
      const unverified = await fill();
      host.setTls(shop, true);
      await sessions.perform(shop, { action: "get", kind: "title" });
      const lost = await fill({
        runAgent: async (spec) => {
          if (spec.role === "checker") {
            host.setTls(shop, false);
            await sessions.perform(shop, { action: "get", kind: "title" });
          }
          return runAgent(spec);
        },
      });

      expect(verified).toMatchObject({ outcome: "performed" });
      for (const outcome of [unverified, lost]) {
        expect(outcome).toMatchObject({
          outcome: "refused",
          step: "code-checks",
          reason:
            "a payment card number goes only to a page that loaded over verified TLS",
        });
      }
      expect(host.actionsOn(shop).filter((action) => action === "fill"))
        .toEqual(["fill"]);
    });

    it("enters the number on no page that lost its verified TLS while the checkers ran", async () => {
      const token = tokenIn(sessions.consent.intents[0].prompt);
      const outcome = await performBlindAction(
        deps({
          runAgent: async (spec) => {
            if (spec.role === "checker") {
              host.setTls(shop, false);
              await sessions.perform(shop, { action: "get", kind: "title" });
            }
            return runAgent(spec);
          },
        }),
        {
          action: "fill",
          session: shop,
          node: nodeOn(shop, "@e6"),
          value: { kind: "ref", token },
          goal: "pay for the socks",
        },
      );

      expect(outcome).toMatchObject({
        outcome: "refused",
        step: "code-checks",
      });
      expect(checkersAsked()).toEqual(["goal", "scam", "side-effect"]);
      expect(host.actionsOn(shop)).not.toContain("fill");
    });

    it("enters the number by no select, as it does by a fill", async () => {
      const token = tokenIn(sessions.consent.intents[0].prompt);
      const select = await performBlindAction(deps(), {
        action: "select",
        session: shop,
        node: nodeOn(shop, "@e6"),
        value: { kind: "ref", token },
        goal: "pay for the socks",
      });
      const fill = await enterCard(token);

      expect(select).toMatchObject({
        outcome: "refused",
        step: "code-checks",
        reason: "a payment card number is entered only by fill or type",
      });
      expect(fill).toMatchObject({ outcome: "performed" });
      expect(host.actionsOn(shop)).not.toContain("select");
    });

    it("enters the number into no field but a card-number field, on no page that has not loaded over verified TLS, on no read-only session, and for no token it does not hold", async () => {
      const token = tokenIn(sessions.consent.intents[0].prompt);
      host.setElement(shop, "@e7", { ...CARD_FIELD, autocomplete: "cc-exp" });
      const notCard = await enterCard(token, shop, "@e4");
      const expiry = await enterCard(token, shop, "@e7");
      host.setElement(shop, "@e8", { ...CARD_FIELD, tag: "textarea" });
      const textarea = await enterCard(token, shop, "@e8");
      host.setTls(shop, false);
      await sessions.perform(shop, { action: "get", kind: "title" });
      const unverified = await enterCard(token);
      const web = await open("read-only", "https://news.example/");
      host.setElement(web, "@e6", CARD_FIELD);
      const research = await enterCard(token, web);
      host.setTls(shop, true);
      await sessions.perform(shop, { action: "get", kind: "title" });
      const unknown = await enterCard("card-nothing");

      for (const outcome of [notCard, expiry, textarea]) {
        expect(outcome).toMatchObject({
          outcome: "refused",
          step: "describe",
          reason: "a payment card number goes only into a card-number field",
        });
      }
      for (const outcome of [unverified, research, unknown]) {
        expect(outcome).toMatchObject({
          outcome: "refused",
          step: "code-checks",
        });
      }
      expect(unknown).toMatchObject({
        reason: expect.stringContaining(
          "from an earlier run is one the person writes again",
        ),
      });
      expect(host.actionsOn(shop)).not.toContain("fill");
      expect(host.actionsOn(web)).not.toContain("fill");
    });
  });

  describe("a session's label", () => {
    const words = browsingPromptConfidentiality({
      person: PERSON,
      browsingScope: "want-1",
    });
    const accountData = webAccountDataConfidentiality(PERSON, SHOP);
    const news = caveats("https://news.example");
    const labelOf = (name: string) => sessions.sessionLabelOf(name);
    const opening = [normalizeClause(words), ...news];
    const nodeHere = () =>
      sessions.mintRef({
        kind: "node",
        session: shop,
        ref: "@e4",
        confidentiality: caveats(SHOP),
      });

    beforeEach(async () => {
      host = new FakeBrowserHost({ touched: false });
      sessions = scope({ browsingScope: "want-1" });
      const opened = await performSessionOpen(
        deps({
          pcConfidentiality: [words, ...news],
        }),
        {
          kind: "locked-down",
          url: { address: `${SHOP}/` },
          purpose: "look at socks",
        },
      );
      if (opened.outcome !== "performed") {
        throw new Error("the session did not open");
      }
      shop = opened.session.name;
      host.setElement(shop, "@e4", EMAIL_FIELD);
    });

    it("holds the words and caveats an opening sent, and no account data, until the person's state may reach the session", () => {
      expect(labelOf(shop)).toEqual(expect.arrayContaining(opening));
      expect(labelOf(shop)).toHaveLength(opening.length);
      expect(sessions.confidentialityOf(sessions.session(shop)!, undefined))
        .toEqual([...caveats(SHOP), ...labelOf(shop)]);
    });

    it("gains account data once the host says the person had input in the session, or the device signed in to it, and keeps it", async () => {
      const snapshot = { action: "snapshot", interactive: true } as const;
      await sessions.perform(shop, snapshot);
      const before = labelOf(shop);
      host.signOn(shop);
      await sessions.perform(shop, snapshot);
      const signedOn = labelOf(shop);

      expect(before).not.toContainEqual(accountData);
      expect(signedOn).toContainEqual(accountData);
      expect(host.requests.at(-1)).not.toHaveProperty("holdsAccount");
      await sessions.perform(shop, snapshot);
      expect(host.requests.at(-1)).toMatchObject({ holdsAccount: true });
    });

    it("gains account data from a result that does not say what the person did, a refusal included", async () => {
      host.refuseNext("snapshot", {
        status: "failed",
        message: "no",
        account: undefined,
      });
      await sessions.perform(shop, { action: "snapshot", interactive: true });

      expect(labelOf(shop)).toContainEqual(accountData);
    });

    for (const outcome of ["passes", "is refused"] as const) {
      it(`gains account data before a sign-in's checkers start, whether it ${outcome}`, async () => {
        verdicts.scam = outcome === "is refused";
        let held: boolean | undefined;
        await performSignIn(
          deps({
            runAgent: (spec) => {
              if (spec.role === "checker") {
                held = labelOf(shop).length === opening.length + 1;
              }
              return runAgent(spec);
            },
          }),
          { session: shop, from: "weaver-profile", purpose: "check my order" },
        );

        expect(held).toBe(true);
        expect(labelOf(shop)).toContainEqual(accountData);
      });
    }

    it("gains the caveats of the context a sign-in is asked from", async () => {
      const blog = caveats("https://blog.example");
      await performSignIn(deps({ pcConfidentiality: blog }), {
        session: shop,
        from: "weaver-profile",
        purpose: "check my order",
      });

      expect(labelOf(shop)).toEqual(expect.arrayContaining(blog));
    });

    for (
      const [what, value] of [
        ["a number", { kind: "typed", text: "42" }],
        ["text the main agent composed", { kind: "composed", text: "socks" }],
        ["a released value", undefined],
      ] as const
    ) {
      it(`gains account data before an action that enters ${what} reaches the page, and no release`, async () => {
        await sessions.perform(shop, { action: "snapshot", interactive: true });
        const held: boolean[] = [];
        const outcome = await performBlindAction(
          deps({
            pcConfidentiality: [words],
            runAgent: (spec) => {
              held.push(
                labelOf(shop).some((clause) =>
                  JSON.stringify(clause) === JSON.stringify(
                    normalizeClause(accountData),
                  )
                ),
              );
              return runAgent(spec);
            },
          }),
          {
            action: "fill",
            session: shop,
            node: nodeHere(),
            value: value ??
              { kind: "ref", token: release(SHOP, "ada@example.com") },
            goal: "fill the field",
          },
        );

        expect(outcome).toMatchObject({ outcome: "performed" });
        // The consent checker is asked before anything is marked.
        expect(held[0]).toBe(false);
        expect(held.slice(1)).not.toContain(false);
        expect(JSON.stringify(labelOf(shop))).not.toContain(
          "released-to-site",
        );
      });
    }

    it("gains account data from a click in a form with a password field, and not from a click elsewhere, nor from an action refused consent", async () => {
      host.setElement(shop, "@e5", {
        ...PLAIN_LINK,
        formHas: { password: true, oneTimeCode: false, card: false },
      });
      await sessions.perform(shop, { action: "snapshot", interactive: true });
      const click = (ref: string) =>
        performBlindAction(deps({ pcConfidentiality: [words] }), {
          action: "click",
          session: shop,
          node: sessions.mintRef({
            kind: "node",
            session: shop,
            ref,
            confidentiality: [],
          }),
          goal: "go on",
        });
      verdicts.consent = false;
      await click("@e5");
      verdicts.consent = true;
      await click("@e4");
      const before = labelOf(shop);
      await click("@e5");

      expect(before).not.toContainEqual(accountData);
      expect(labelOf(shop)).toContainEqual(accountData);
    });

    it("gains no address from a URL reference opened in it", async () => {
      const web = await open("read-only", `${SHOP}/socks`);
      const ref = await urlRefOn(web, [urlAddressAtom(PERSON, SHOP)]);
      const before = labelOf(shop);
      await performBlindAction(deps(), {
        action: "open",
        session: shop,
        url: { token: ref },
        goal: "see the socks",
      });

      expect(labelOf(shop)).toEqual(before);
    });

    it("is kept for the scope's next job, which holds the account data of each session an earlier job left open", async () => {
      const scopeRecord = new MemoryScopeRecord();
      sessions = scope({ browsingScope: "want-1", scopeRecord });
      const left = await open("locked-down", `${SHOP}/`);
      const closed = await open("locked-down", `${SHOP}/`);
      await open("read-only", "https://news.example/");
      sessions.noteSent(left, [words]);
      await performSessionClose({ sessions, pcConfidentiality: [] }, closed);
      const before = labelOf(left);
      const requests = host.requests.length;
      sessions = scope({ browsingScope: "want-1", scopeRecord });

      expect(before).toEqual([normalizeClause(words)]);
      expect(sessions.sessions.map(({ name }) => name)).toEqual([left]);
      expect(labelOf(left)).toEqual(
        expect.arrayContaining([accountData, normalizeClause(words)]),
      );
      expect(host.requests.length).toBe(requests);
    });

    it("is not all a tier turns on: what the main agent holds of a release elevates a typed value", async () => {
      await sessions.perform(shop, { action: "snapshot", interactive: true });
      await performBlindAction(
        deps({
          pcConfidentiality: [{
            anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)],
          }],
        }),
        {
          action: "type",
          session: shop,
          node: nodeHere(),
          value: { kind: "typed", text: "42" },
          goal: "enter the code",
        },
      );

      expect(checkersAsked()).toEqual(["goal", "scam", "side-effect"]);
    });
  });

  describe("the sites where the person's state may be", () => {
    const IDP = "https://idp.example";

    it("keep a page with a frame of one from every checker, so that no action a checker judges is taken, while fixed fields still tell of it", async () => {
      host.touch(shop, [IDP]);
      host.setFrames(shop, [IDP]);

      const outcomes = [
        await performBlindAction(deps(), {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "open the next page",
        }),
        await performSignIn(deps(), {
          session: shop,
          from: "weaver-profile",
          purpose: "see my orders",
        }),
      ];

      for (const outcome of outcomes) {
        expect(outcome).toMatchObject({
          outcome: "refused",
          step: "checkers",
          reason: "no checker may read the session's page",
        });
        expect(JSON.stringify(outcome)).not.toContain(
          JSON.stringify(webAccountDataConfidentiality(PERSON, IDP)),
        );
      }
      expect(checkersAsked()).toEqual([]);
    });

    it("refuse an action whose checkers found a frame of one on the page", async () => {
      const outcome = await performBlindAction(
        deps({
          runAgent: async (spec) => {
            if (spec.role === "checker" && spec.checker === "goal") {
              host.touch(shop, [IDP]);
              host.setFrames(shop, [IDP]);
              await sessions.perform(shop, {
                action: "snapshot",
                interactive: true,
              });
            }
            return await runAgent(spec);
          },
        }),
        {
          action: "click",
          session: shop,
          node: nodeOn(shop),
          goal: "open the next page",
        },
      );

      expect(outcome).toMatchObject({
        outcome: "refused",
        step: "checkers",
        confidentiality: expect.arrayContaining([
          ...caveats(SHOP),
          ...caveats(IDP),
        ]),
      });
      expect(host.actionsOn(shop)).not.toContain("click");
    });
  });

  describe("an open that sends what was released to the site", () => {
    const released = [{ anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] }];
    const openOrders = (pcConfidentiality: CfcConfClause[]) =>
      performBlindAction(deps({ pcConfidentiality }), {
        action: "open",
        session: shop,
        url: { address: `${SHOP}/orders` },
        goal: "see my orders",
      });

    it("has every checker, and one of them may refuse it", async () => {
      await sessions.perform(shop, { action: "snapshot", interactive: true });
      const performed = await openOrders(released);
      verdicts.scam = true;
      const refused = await openOrders(released);

      expect(performed).toMatchObject({ outcome: "performed" });
      expect(checkersAsked().slice(0, 3)).toEqual([
        "goal",
        "scam",
        "side-effect",
      ]);
      expect(refused).toMatchObject({ outcome: "refused", step: "checkers" });
    });

    it("is refused while the session is away, as one that sends nothing released is not", async () => {
      host.setAway(shop, "https://idp.example");
      await sessions.perform(shop, { action: "get", kind: "url" });

      expect(await openOrders(released)).toMatchObject({ step: "code-checks" });
      expect(await openOrders([])).toMatchObject({ outcome: "performed" });
    });
  });

  describe("performSessionClose()", () => {
    const close = (name: string, pcConfidentiality: CfcConfClause[]) =>
      performSessionClose({ sessions, pcConfidentiality }, name);
    const bank = webAccountDataConfidentiality(PERSON, "https://bank.example");

    it("closes a session only for a context that holds nothing of the person's accounts", async () => {
      await sessions.perform(shop, { action: "snapshot", interactive: true });
      const refused = await close(shop, [
        webAccountDataConfidentiality(PERSON, SHOP),
      ]);
      const stillOpen = sessions.session(shop) !== undefined;
      const sent = caveats("https://source.example");
      sessions.noteSent(shop, sent);
      const closed = await close(shop, caveats("https://news.example"));

      expect(refused).toMatchObject({ step: "code-checks" });
      expect(stillOpen).toBe(true);
      expect(closed).toMatchObject({
        outcome: "performed",
        confidentiality: expect.arrayContaining([...caveats(SHOP), ...sent]),
      });
      expect(sessions.sessionLabelOf(shop)).toEqual([]);
      expect(host.actionsOn(shop).at(-1)).toBe("session-close");
    });

    it("closes a locked-down session only for a context that may go to its site", async () => {
      const elsewhere = close(shop, [
        urlAddressAtom(PERSON, "https://bank.example"),
      ]);

      expect(await elsewhere).toMatchObject({ step: "code-checks" });
    });

    it("closes a read-only session only for a context that may go to any site, and no session it does not know", async () => {
      const web = await open("read-only", "https://news.example/");
      const refused = await close(web, [bank]);
      const closed = await close(web, caveats("https://news.example"));
      const unknown = await close(web, []);

      expect(refused).toMatchObject({ step: "code-checks" });
      expect(closed).toMatchObject({ outcome: "performed" });
      expect(unknown).toMatchObject({ step: "code-checks" });
    });

    it("closes a session that has ended, as any other, so that no later job is given it", async () => {
      const scopeRecord = new MemoryScopeRecord();
      sessions = scope({ scopeRecord });
      const left = await open("locked-down", `${SHOP}/`);
      host.refuseNext("session-close", {
        status: "session-ended",
        message: "gone",
      });

      const sent = caveats("https://source.example");
      sessions.noteSent(left, sent);
      expect(await close(left, [])).toMatchObject({
        outcome: "performed",
        confidentiality: expect.arrayContaining(sent),
      });
      expect(scopeRecord.labelOf(left)).toEqual([]);
      expect(sessions.session(left)).toBeUndefined();
      expect(scopeRecord.sessions()).toEqual([]);
    });

    it("reports the host's refusal under the session's label", async () => {
      const web = await open("read-only", "https://news.example/");
      host.refuseNext("session-close", { status: "failed", message: "no" });

      expect(await close(web, [])).toEqual({
        outcome: "failed",
        code: "failed",
        confidentiality: caveats("https://news.example"),
      });
    });
  });

  describe("the label of which sessions there are", () => {
    it("joins the main agent's context at each opening and closing, and at no refused one", async () => {
      const news = caveats("https://news.example");
      const blog = caveats("https://blog.example");
      const bank = webAccountDataConfidentiality(
        PERSON,
        "https://bank.example",
      );
      await performSessionOpen(deps({ pcConfidentiality: [bank] }), {
        kind: "read-only",
        url: { address: "https://news.example/" },
      });
      const none = sessions.scopeLabel;
      const opened = await performSessionOpen(
        deps({ pcConfidentiality: news }),
        { kind: "read-only", url: { address: "https://news.example/" } },
      );
      if (opened.outcome !== "performed") {
        throw new Error("the session did not open");
      }
      await performSessionClose(
        { sessions, pcConfidentiality: blog },
        opened.session.name,
      );

      expect(none).toEqual([]);
      expect(sessions.scopeLabel).toHaveLength(4);
      expect(sessions.scopeLabel).toEqual(
        expect.arrayContaining([...news, ...blog]),
      );
    });
  });

  describe("performSessionOpen()", () => {
    it("opens no session on a URL reference this run does not hold, or for a context that may not go to the site", async () => {
      const before = host.requests.length;
      const unknown = await performSessionOpen(deps(), {
        kind: "locked-down",
        url: { token: "url-999" },
        purpose: "look",
      });
      const someoneElses = await performSessionOpen(
        deps({
          pcConfidentiality: [
            { type: CFC_ATOM_TYPE.User, subject: "did:key:zSomeoneElse" },
          ],
        }),
        {
          kind: "locked-down",
          url: { address: "https://bank.example/" },
          purpose: "look",
        },
      );
      const opened = await performSessionOpen(deps(), {
        kind: "locked-down",
        url: { address: "https://bank.example/" },
        purpose: "look",
      });

      expect(unknown).toMatchObject({
        step: "code-checks",
        reason: expect.stringContaining("names nothing this run holds"),
      });
      expect(someoneElses).toMatchObject({ step: "code-checks" });
      expect(opened).toMatchObject({ outcome: "performed" });
      expect(host.requests.length).toBe(before + 1);
    });

    it("opens a read-only session while the main agent holds nothing of the person's, asking nobody", async () => {
      const outcome = await performSessionOpen(deps(), {
        kind: "read-only",
        url: { address: "https://news.example/" },
      });

      expect(outcome).toMatchObject({
        outcome: "performed",
        session: { kind: "read-only" },
      });
      expect(asked).toEqual([]);
    });

    it("opens no session, even on the same site, while the main agent holds account data or what was released", async () => {
      const before = host.requests.length;

      for (
        const held of [
          webAccountDataConfidentiality(PERSON, SHOP),
          { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] },
        ]
      ) {
        for (const kind of ["read-only", "locked-down"] as const) {
          expect(
            await performSessionOpen(deps({ pcConfidentiality: [held] }), {
              kind,
              url: { address: `${SHOP}/` },
              purpose: "look",
            }),
          ).toMatchObject({ step: "code-checks" });
        }
      }
      expect(host.requests.length).toBe(before);
    });

    it("opens a locked-down session under consent, showing the checker the address, and refuses one the consent checker rejects", async () => {
      const opened = await performSessionOpen(deps(), {
        kind: "locked-down",
        url: { address: "https://bank.example/" },
        purpose: "check my balance",
      });
      verdicts.consent = false;
      const refused = await performSessionOpen(deps(), {
        kind: "locked-down",
        url: { address: "https://bank.example/" },
        purpose: "move my money",
      });

      expect(opened).toMatchObject({
        outcome: "performed",
        session: { kind: "locked-down", site: "https://bank.example" },
      });
      expect(refused).toMatchObject({ outcome: "refused", step: "consent" });
      expect(asked[0].question).toContain(
        "open a session on https://bank.example/ to check my balance",
      );
      expect(
        receipts.map((receipt) => receipt.type === "action" && receipt.outcome),
      ).toEqual(["performed", "refused"]);
    });

    it("labels a failed opening on a reference by the reference and its bound site, and says nothing of why one by address failed", async () => {
      const web = await open("read-only", "https://bank.example/login");
      const fromWeb = await urlRefOn(web, caveats("https://bank.example"));
      const refuse = () =>
        host.refuseNext("session-open", {
          status: "off-site",
          message: "the page said something",
        });

      refuse();
      const byRef = await performSessionOpen(deps(), {
        kind: "locked-down",
        url: { token: fromWeb },
        purpose: "check my balance",
      });
      refuse();
      const byAddress = await performSessionOpen(deps(), {
        kind: "locked-down",
        url: { address: "https://bank.example/login" },
        purpose: "check my balance",
      });

      expect(byRef).toMatchObject({
        outcome: "failed",
        code: "off-site",
        confidentiality: expect.arrayContaining([
          ...caveats("https://bank.example"),
          webAccountDataConfidentiality(PERSON, "https://bank.example"),
        ]),
      });
      expect(byAddress).toEqual({
        outcome: "failed",
        code: "failed",
        confidentiality: caveats("null"),
      });
    });

    it("opens a new session from a URL reference a read-only session minted", async () => {
      const web = await open("read-only", "https://bank.example/login");
      const fromWeb = await urlRefOn(web);

      const opened = await performSessionOpen(deps(), {
        kind: "locked-down",
        url: { token: fromWeb },
        purpose: "check my balance",
      });

      expect(opened).toMatchObject({
        outcome: "performed",
        session: { kind: "locked-down", site: "https://bank.example" },
      });
      expect(asked[0].question).toContain(
        "open a session on https://bank.example to check my balance",
      );
    });

    it("refuses a new session from a URL reference a locked-down session minted, or one whose label may not go to its site", async () => {
      host.setAway(shop, "https://idp.example");
      const minted = await urlRefOn(shop);
      const web = await open("read-only", "https://idp.example/continue");
      const fromShop = await urlRefOn(web, [
        webAccountDataConfidentiality(PERSON, SHOP),
      ]);

      const outcomes = [
        await performSessionOpen(deps(), {
          kind: "locked-down",
          url: { token: minted },
          purpose: "finish signing in",
        }),
        await performSessionOpen(deps(), {
          kind: "locked-down",
          url: { token: fromShop },
          purpose: "finish signing in",
        }),
      ];

      for (const outcome of outcomes) {
        expect(outcome).toMatchObject({ step: "code-checks" });
      }
      expect(asked).toEqual([]);
    });
  });
});
