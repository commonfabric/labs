import { expect } from "@std/expect";

import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { beforeEach, describe, it } from "@commonfabric/test-support/test";

import { BrowsingSessions } from "../../src/browsing/sessions.ts";
import {
  BrowsingStarter,
  confinedSite,
  continuableRun,
  givenMoreConfidentiality,
  startReleaseOf,
} from "../../src/browsing/starter.ts";
import {
  browserTaskAtom,
  browsingPageCaveat,
  browsingPromptConfidentiality,
  type BrowsingTask,
  releasedToSiteAtom,
  urlAddressAtom,
  webAccountDataAtom,
  webAccountDataConfidentiality,
} from "../../src/cfc-browsing.ts";
import type { HarnessCfcModelContext } from "../../src/contracts/cfc-model-context.ts";
import type { HarnessTranscriptMessage } from "../../src/contracts/transcript.ts";
import { FakeBrowserHost } from "./fake-browser-host.ts";

const PERSON = "did:key:zPerson";
const TASK: BrowsingTask = { person: PERSON, browsingScope: "want-1" };

/** The owner clause CFS puts on the person's data. */
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };
const OTHER = { type: CFC_ATOM_TYPE.User, subject: "did:key:zSomeoneElse" };

/** What reading a page on `site` leaves in an agent's context. */
const PAGE_RISK = browsingPageCaveat(
  "https://news.example",
  CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
);
const PAGE_INFLUENCE = browsingPageCaveat(
  "https://news.example",
  CFC_CONCEPT_KIND.PromptInfluence,
);

/** The label of the person's words, released to the task. */
const WORDS = browsingPromptConfidentiality(TASK);

/** The person's own data, released to the task. */
const OWNER_RELEASED = { anyOf: [OWNER, browserTaskAtom(TASK)] };

describe("starter", () => {
  describe("BrowsingStarter", () => {
    let sessions: BrowsingSessions;
    let starter: BrowsingStarter;

    beforeEach(() => {
      sessions = new BrowsingSessions(new FakeBrowserHost(), {
        person: PERSON,
        browsingScope: "want-1",
        consent: {
          intents: [{ authorizedBy: "intent-1", prompt: "find socks" }],
          standingGrants: [],
        },
      });
      starter = new BrowsingStarter({
        sessions,
        words: "find socks",
        givenMore: false,
      });
    });

    describe("instance members", () => {
      describe("noteMessage()", () => {
        it("adds a message with an intent to the consent and makes its words the latest, with each card number as a reference", () => {
          const words = starter.noteMessage(
            "Pay with 4111 1111 1111 1111.",
            "intent-2",
          );

          const token = words.match(/card-[0-9a-f-]+/)?.[0] ?? "no token";
          expect(words).not.toMatch(/4111 ?1111/);
          expect(sessions.cardRef(token)?.digits).toBe("4111111111111111");
          expect(starter.latestWords).toBe(words);
          expect(starter.givenMore).toBe(false);
          expect(sessions.consent.intents.map((each) => each.authorizedBy))
            .toEqual(["intent-1", "intent-2"]);
        });

        it("marks the job as given more for a message without an intent, and returns its card numbers as words no run may enter", () => {
          const words = starter.noteMessage(
            "Pay with 4111 1111 1111 1111.",
            undefined,
          );

          expect(words).toBe(
            "Pay with [the payment card number the person wrote, ending 1111, which this run cannot enter].",
          );
          expect(starter.givenMore).toBe(true);
          expect(starter.latestWords).toBe("find socks");
          expect(sessions.consent.intents).toHaveLength(1);
        });
      });

      describe("words", () => {
        it("returns the words that started the job, then each message with an intent, oldest first, and no message without one", () => {
          const second = starter.noteMessage("Only wool ones.", "intent-2");
          starter.noteMessage("Never mind the color.", undefined);
          const third = starter.noteMessage(
            "Pay with 4111 1111 1111 1111.",
            "intent-3",
          );

          expect(starter.words).toEqual(["find socks", second, third]);
          expect(starter.words.join()).not.toMatch(/4111 ?1111/);
        });
      });

      describe("claim()", () => {
        it("returns `true` while no run is running, and `false` until the running one is released", () => {
          expect(starter.claim()).toBe(true);
          expect(starter.claim()).toBe(false);
          starter.release();
          expect(starter.claim()).toBe(true);
        });
      });

      describe("mainLabel", () => {
        it("returns the running main agent's label until the run is released", () => {
          const label = { confidentiality: [OWNER_RELEASED] };

          expect(starter.mainLabel).toBeUndefined();
          starter.claim();
          starter.noteMain(() => label);
          expect(starter.mainLabel).toEqual(label);
          starter.release();
          expect(starter.mainLabel).toBeUndefined();
        });
      });

      describe("sessions", () => {
        it("returns the scope it was constructed with", () => {
          expect(starter.sessions).toBe(sessions);
        });
      });
    });
  });

  describe("givenMoreConfidentiality()", () => {
    it("returns the person's ownership and both caveats of text someone else may have written", () => {
      const clauses = givenMoreConfidentiality(PERSON);

      expect(clauses[0]).toEqual(OWNER);
      expect(
        clauses.slice(1).map((clause) => (clause as { kind: string }).kind),
      )
        .toEqual([
          CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
          CFC_CONCEPT_KIND.PromptInfluence,
        ]);
    });
  });

  describe("startReleaseOf()", () => {
    it("returns R-prompt with the label of the person's words for a starter that observed only them", () => {
      expect(startReleaseOf(TASK, [], true, false)).toEqual({
        rule: "prompt",
        held: [WORDS],
        confidentiality: [WORDS],
      });
    });

    it("returns R-need for a starter that holds anything, observed a tool's output, or was given more than the words", () => {
      expect(startReleaseOf(TASK, [OWNER], true, false)).toEqual({
        rule: "need",
        held: [WORDS, OWNER],
        confidentiality: [WORDS, OWNER_RELEASED],
      });
      expect(startReleaseOf(TASK, [], false, false)).toMatchObject({
        rule: "need",
        held: [WORDS],
      });
      const given = startReleaseOf(TASK, [], true, true);
      expect(given).toMatchObject({ rule: "need" });
      expect("held" in given ? given.held : []).toEqual([
        WORDS,
        ...givenMoreConfidentiality(PERSON),
      ]);
    });

    it("keeps each caveat the starter holds, and adds no clause twice", () => {
      const release = startReleaseOf(
        TASK,
        [PAGE_RISK, PAGE_INFLUENCE, PAGE_RISK, WORDS],
        false,
        false,
      );

      expect(release).toEqual({
        rule: "need",
        held: [WORDS, PAGE_RISK, PAGE_INFLUENCE],
        confidentiality: [WORDS, PAGE_RISK, PAGE_INFLUENCE],
      });
    });

    it("keeps the person's account data and a value released to one site as they are, so that the run's main agent is confined to that site", () => {
      const account = webAccountDataConfidentiality(
        PERSON,
        "https://shop.example",
      );
      const sent = {
        anyOf: [OWNER, releasedToSiteAtom(PERSON, "https://shop.example")],
      };

      expect(startReleaseOf(TASK, [OWNER, account, sent], false, false))
        .toEqual({
          rule: "need",
          held: [WORDS, OWNER, account, sent],
          confidentiality: [WORDS, OWNER_RELEASED, account, sent],
        });
    });

    it("requires a single site across clauses and within each clause", () => {
      const shop = webAccountDataAtom(PERSON, "https://shop.example");
      const bank = webAccountDataAtom(PERSON, "https://bank.example");

      for (const held of [[shop, bank], [{ anyOf: [OWNER, shop, bank] }]]) {
        expect(startReleaseOf(TASK, held, false, false)).toEqual({
          refused: "you hold data scoped to more than one site",
        });
      }
    });

    it("refuses a starter that holds an address scoped to one site, which no browsing run's main agent may hold", () => {
      const address = {
        anyOf: [OWNER, urlAddressAtom(PERSON, "https://shop.example")],
      };

      expect(startReleaseOf(TASK, [address], false, false)).toEqual({
        refused: "you hold data that no browsing run may hold",
      });
    });

    it("refuses a starter that holds a clause naming only another person", () => {
      expect(startReleaseOf(TASK, [OTHER], false, false)).toEqual({
        refused: "you hold data that is not the person's to release",
      });
      expect(startReleaseOf(TASK, [{ anyOf: [OWNER, OTHER] }], false, false))
        .toMatchObject({ rule: "need" });
    });

    it("refuses a starter that holds a clause scoped to one site with an alternative that is not the person's, and keeps one whose alternatives all are", () => {
      const SHOP = "https://shop.example";
      const account = webAccountDataConfidentiality(PERSON, SHOP);
      const refusals = [
        { anyOf: [OTHER, webAccountDataAtom(PERSON, SHOP)] },
        { anyOf: [OWNER, webAccountDataAtom(PERSON, SHOP), OTHER] },
        webAccountDataConfidentiality(OTHER.subject, SHOP),
        { anyOf: [OWNER, releasedToSiteAtom(OTHER.subject, SHOP)] },
      ];

      for (const clause of refusals) {
        expect(startReleaseOf(TASK, [clause], false, false)).toEqual({
          refused: "you hold data that is not the person's to release",
        });
      }
      expect(startReleaseOf(TASK, [account], false, false)).toMatchObject({
        rule: "need",
        confidentiality: [WORDS, account],
      });
    });
  });

  describe("confinedSite()", () => {
    const SHOP = "https://shop.example";
    const account = webAccountDataConfidentiality(PERSON, SHOP);
    const sent = { anyOf: [OWNER, releasedToSiteAtom(PERSON, SHOP)] };
    const address = { anyOf: [OWNER, urlAddressAtom(PERSON, SHOP)] };

    it("returns the one site that the clauses scoped to a site name", () => {
      expect(confinedSite([WORDS, OWNER, account])).toBe(SHOP);
      expect(confinedSite([WORDS, account, sent, address])).toBe(SHOP);
    });

    it("returns `null` where the clauses scoped to a site name several", () => {
      expect(
        confinedSite([
          account,
          webAccountDataConfidentiality(PERSON, "https://bank.example"),
        ]),
      ).toBeNull();
    });

    it("returns `undefined` where no clause is scoped to a site", () => {
      expect(confinedSite([WORDS, OWNER, OWNER_RELEASED, PAGE_RISK]))
        .toBeUndefined();
      expect(confinedSite([])).toBeUndefined();
    });
  });

  describe("continuableRun()", () => {
    const MODEL_CONTEXT: HarnessCfcModelContext = {
      type: "cf-harness.cfc-model-context",
      version: 1,
      updatedAt: "2026-12-10T00:00:00.000Z",
      label: { confidentiality: [OWNER_RELEASED] },
      observations: [],
    };
    const TRANSCRIPT: HarnessTranscriptMessage[] = [
      { role: "user", content: "find socks" },
      { role: "user", content: "a note for one turn", turnLocal: true },
      { role: "assistant", content: "Found blue socks." },
      {
        role: "assistant",
        content: "",
        toolCalls: [{
          id: "call-unanswered",
          type: "function",
          function: { name: "web_fetch", arguments: "{}" },
        }],
      },
      { role: "user", content: "a message after the unanswered call" },
    ];

    it("returns the transcript to its safe boundary, without turn-local notes, and the label of everything in it", () => {
      expect(
        continuableRun(
          {
            runState: { browses: TASK, cfcModelContext: MODEL_CONTEXT },
            transcript: TRANSCRIPT,
          },
          TASK,
        ),
      ).toEqual({
        transcript: [
          { role: "user", content: "find socks" },
          { role: "assistant", content: "Found blue socks." },
        ],
        modelContext: MODEL_CONTEXT,
      });
    });

    it("returns `undefined` for a run that browsed for another person or scope, kept no label, or has no transcript", () => {
      const runs = [
        {
          runState: { cfcModelContext: MODEL_CONTEXT },
          transcript: TRANSCRIPT,
        },
        {
          runState: {
            browses: { ...TASK, person: "did:key:zSomeoneElse" },
            cfcModelContext: MODEL_CONTEXT,
          },
          transcript: TRANSCRIPT,
        },
        {
          runState: {
            browses: { ...TASK, browsingScope: "want-2" },
            cfcModelContext: MODEL_CONTEXT,
          },
          transcript: TRANSCRIPT,
        },
        { runState: { browses: TASK }, transcript: TRANSCRIPT },
        { runState: { browses: TASK, cfcModelContext: MODEL_CONTEXT } },
      ];

      for (const run of runs) {
        expect(continuableRun(run, TASK)).toBeUndefined();
      }
    });
  });
});
