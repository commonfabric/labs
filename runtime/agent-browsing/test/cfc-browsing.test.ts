import { expect } from "@std/expect";

import {
  CFC_ATOM_TYPE,
  CFC_CONCEPT_KIND,
  cfcAtom,
} from "@commonfabric/api/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import {
  browserTaskAtom,
  type BrowsingCeiling,
  browsingCeilingAdmits,
  browsingCeilingOf,
  browsingHoldsMaterialRisk,
  browsingHoldsPersonsState,
  browsingInertLabel,
  browsingPageCaveat,
  browsingPromptConfidentiality,
  browsingReleasableToResearch,
  browsingReleasableToSite,
  browsingResultConfidentiality,
  browsingSentConfidentiality,
  type BrowsingTask,
  cardNumberConfidentiality,
  releasedToSiteAtom,
  urlAddressAtom,
  webAccountDataAtom,
  webAccountDataConfidentiality,
} from "../src/cfc-browsing.ts";
import { type CfcConfClause, clauseAlternatives } from "../src/labels.ts";

/** Both caveats on what a page on `site` shows. */
const caveats = (site: string) => [
  browsingPageCaveat(site, CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened),
  browsingPageCaveat(site, CFC_CONCEPT_KIND.PromptInfluence),
];

const PERSON = "did:key:zPerson";
const TASK = { person: PERSON, browsingScope: "want-1" };

/**
 * The person's account data on `site`, in the label a browsing run gives it
 * and in the label of a clause stored before that, which every rule treats
 * alike.
 */
const accountDataForms = (site: string) => [
  webAccountDataConfidentiality(PERSON, site),
  webAccountDataAtom(PERSON, site),
];

describe("cfc-browsing", () => {
  describe("browsingResultConfidentiality()", () => {
    it("returns both caveats for each site of the page, and the session's label", () => {
      const label = [webAccountDataAtom(PERSON, "https://news.example")];

      expect(
        browsingResultConfidentiality(
          ["https://ads.example", "https://news.example"],
          label,
        ),
      ).toEqual([
        ...caveats("https://ads.example"),
        ...caveats("https://news.example"),
        ...label,
      ]);
    });

    it("returns the caveats alone for a session with no label, even for a page that reports no site", () => {
      expect(browsingResultConfidentiality([], [])).toEqual(caveats("null"));
    });
  });

  describe("webAccountDataConfidentiality()", () => {
    it("returns the person's principal or their account data on the site, which a ceiling of the person's principal admits by fit", () => {
      const clause = webAccountDataConfidentiality(
        PERSON,
        "https://shop.example",
      );

      expect(clause).toEqual({
        anyOf: [
          { type: CFC_ATOM_TYPE.User, subject: PERSON },
          webAccountDataAtom(PERSON, "https://shop.example"),
        ],
      });
      expect(clauseAlternatives(clause)).toContainEqual({
        type: CFC_ATOM_TYPE.User,
        subject: PERSON,
      });
      expect(clauseAlternatives(clause)).not.toContainEqual({
        type: CFC_ATOM_TYPE.User,
        subject: "did:key:zSomeoneElse",
      });
    });
  });

  describe("browsingPromptConfidentiality()", () => {
    it("labels the person's words theirs, released to the task", () => {
      expect(browsingPromptConfidentiality(TASK)).toEqual({
        anyOf: [
          { type: CFC_ATOM_TYPE.User, subject: PERSON },
          browserTaskAtom(TASK),
        ],
      });
    });

    it("releases the task's words to any site and any read-only session of its scope, and no others", () => {
      const releasable = (words: CfcConfClause, task: BrowsingTask) => [
        browsingReleasableToSite([words], "https://shop.example", task, false),
        browsingReleasableToResearch([words], task),
      ];
      const words = browsingPromptConfidentiality(TASK);

      expect(releasable(words, TASK)).toEqual([true, true]);
      for (
        const task of [
          { ...TASK, browsingScope: "want-2" },
          { ...TASK, person: "did:key:zSomeoneElse" },
        ]
      ) {
        expect(releasable(words, task)).toEqual([false, false]);
      }
      expect(
        releasable({
          type: CFC_ATOM_TYPE.Resource,
          class: "browser-task",
          subject: PERSON,
        }, TASK),
      ).toEqual([false, false]);
    });
  });

  describe("browsingSentConfidentiality()", () => {
    it("keeps the words that state the task and the caveats, and drops the person's state, an address, and another scope's words", () => {
      const kept = [
        ...caveats("https://news.example"),
        browsingPromptConfidentiality(TASK),
      ];

      expect(
        browsingSentConfidentiality([
          ...kept,
          urlAddressAtom(PERSON, "https://shop.example"),
          ...accountDataForms("https://shop.example"),
          releasedToSiteAtom(PERSON, "https://shop.example"),
          browsingPromptConfidentiality({ ...TASK, browsingScope: "want-2" }),
        ], TASK),
      ).toEqual(kept);
    });
  });

  describe("browsingHoldsPersonsState()", () => {
    it("returns true for account data and for a released value, and false for the task, an address, and the caveats", () => {
      for (
        const clause of [
          ...accountDataForms("https://shop.example"),
          {
            anyOf: [
              PERSON,
              releasedToSiteAtom(PERSON, "https://shop.example"),
            ],
          },
        ]
      ) {
        expect(browsingHoldsPersonsState([clause])).toBe(true);
      }
      expect(
        browsingHoldsPersonsState([
          browsingPromptConfidentiality(TASK),
          urlAddressAtom(PERSON, "https://shop.example"),
          ...caveats("https://shop.example"),
        ]),
      ).toBe(false);
    });
  });

  describe("browsingReleasableToSite()", () => {
    const verifiedOnly = [
      ...accountDataForms("https://shop.example"),
      releasedToSiteAtom(PERSON, "https://shop.example"),
    ];
    const own = [
      ...verifiedOnly,
      urlAddressAtom(PERSON, "https://shop.example"),
    ];

    it("returns true for the caveats, and the person's account data, release, or address scoped to the site before a verified audience", () => {
      expect(
        browsingReleasableToSite(
          [...caveats("https://news.example"), ...own],
          "https://shop.example",
          TASK,
          true,
        ),
      ).toBe(true);
      expect(browsingReleasableToSite([], "https://shop.example", TASK, true))
        .toBe(true);
    });

    it("returns false for the person's account data or release scoped to the site before an audience not verified, and true for the caveats and an address there", () => {
      expect(
        browsingReleasableToSite(
          [urlAddressAtom(PERSON, "https://shop.example")],
          "https://shop.example",
          TASK,
          false,
        ),
      ).toBe(true);
      for (const clause of verifiedOnly) {
        expect(
          browsingReleasableToSite(
            [clause],
            "https://shop.example",
            TASK,
            false,
          ),
        ).toBe(false);
      }
      expect(
        browsingReleasableToSite(
          caveats("https://news.example"),
          "https://shop.example",
          TASK,
          false,
        ),
      ).toBe(true);
    });

    it("returns false for what is scoped to another site, what is another person's, and an atom it does not know", () => {
      for (
        const clause of [
          ...accountDataForms("https://bank.example"),
          releasedToSiteAtom(PERSON, "https://bank.example"),
          urlAddressAtom(PERSON, "https://bank.example"),
          webAccountDataAtom("did:key:zSomeoneElse", "https://shop.example"),
          webAccountDataConfidentiality(
            "did:key:zSomeoneElse",
            "https://shop.example",
          ),
          { type: CFC_ATOM_TYPE.User, subject: PERSON },
          "did:key:zSomeSpace",
        ]
      ) {
        expect(
          browsingReleasableToSite(
            [clause],
            "https://shop.example",
            TASK,
            true,
          ),
        ).toBe(false);
      }
    });

    it("returns false for a clause with a caveat beside anything else that does not allow the site", () => {
      expect(
        browsingReleasableToSite(
          [{ anyOf: [PERSON, caveats("https://shop.example")[0]] }],
          "https://shop.example",
          TASK,
          true,
        ),
      ).toBe(false);
    });

    it("returns true for a clause one of whose alternatives allows the site, as a declassifier's release adds", () => {
      expect(
        browsingReleasableToSite(
          [{
            anyOf: [
              "did:key:zContacts",
              releasedToSiteAtom(PERSON, "https://shop.example"),
            ],
          }],
          "https://shop.example",
          TASK,
          true,
        ),
      ).toBe(true);
    });
  });

  describe("browsingReleasableToResearch()", () => {
    it("returns true for the caveats alone, and false for anything of the person's", () => {
      expect(
        browsingReleasableToResearch(caveats("https://news.example"), TASK),
      )
        .toBe(true);
      for (
        const clause of [
          ...accountDataForms("https://shop.example"),
          releasedToSiteAtom(PERSON, "https://shop.example"),
          urlAddressAtom(PERSON, "https://shop.example"),
        ]
      ) {
        expect(browsingReleasableToResearch([clause], TASK)).toBe(false);
      }
    });

    it("returns true for a URL reference's address opened on its own site, and false for one on another site or with no site", () => {
      const opened = "https://news.example";

      expect(
        browsingReleasableToResearch(
          [urlAddressAtom(PERSON, "https://news.example")],
          TASK,
          opened,
        ),
      ).toBe(true);
      for (const site of ["https://shop.example", "null"]) {
        expect(
          browsingReleasableToResearch(
            [urlAddressAtom(PERSON, site)],
            TASK,
            opened,
          ),
        ).toBe(false);
      }
    });
  });

  describe("browsingInertLabel()", () => {
    it("drops the material-risk caveat, keeps the influence caveat and the account data, and is injection-safe", () => {
      const accountData = webAccountDataConfidentiality(
        PERSON,
        "https://shop.example",
      );

      expect(
        browsingInertLabel([...caveats("https://shop.example"), accountData]),
      ).toEqual({
        confidentiality: [
          browsingPageCaveat(
            "https://shop.example",
            CFC_CONCEPT_KIND.PromptInfluence,
          ),
          accountData,
        ],
        integrity: [cfcAtom.injectionSafe()],
      });
    });
  });

  describe("browsingHoldsMaterialRisk()", () => {
    it("returns true for a label with the material-risk caveat, and false for one with only the influence caveat", () => {
      expect(browsingHoldsMaterialRisk(caveats("https://shop.example")))
        .toBe(true);
      expect(
        browsingHoldsMaterialRisk([
          browsingPageCaveat(
            "https://shop.example",
            CFC_CONCEPT_KIND.PromptInfluence,
          ),
        ]),
      ).toBe(false);
      // The person's principal beside the account data is no alternative to
      // the caveat, which keeps the page's text from the main agent.
      expect(
        browsingHoldsMaterialRisk([
          webAccountDataConfidentiality(PERSON, "https://shop.example"),
          ...caveats("https://shop.example"),
        ]),
      ).toBe(true);
    });
  });

  describe("browsingCeilingAdmits()", () => {
    const bank = "https://bank.example";
    const shop = "https://shop.example";
    const words = browsingPromptConfidentiality(TASK);
    const account = (site: string) =>
      webAccountDataConfidentiality(PERSON, site);
    const released = (site: string) => ({
      anyOf: [PERSON, releasedToSiteAtom(PERSON, site)],
    });
    const admits = (ceiling: BrowsingCeiling, clause: CfcConfClause) =>
      browsingCeilingAdmits([clause], ceiling, TASK);

    it("admits a payment card number the person wrote to no agent that acts or reads a site, and releases it to no site by the label rules, while the person's words go to both", () => {
      const card = cardNumberConfidentiality(PERSON, ["intent-1"]);
      const roles = [
        "main",
        "research",
        "logged-in",
        "reader",
        "checker",
        "consent-checker",
      ] as const;

      for (const role of roles) {
        expect(admits(browsingCeilingOf(role, bank), card)).toBe(false);
        expect(admits(browsingCeilingOf(role, bank), words)).toBe(true);
      }
      expect(browsingReleasableToSite([card], bank, TASK, true)).toBe(false);
      expect(browsingReleasableToSite([words], bank, TASK, true)).toBe(true);
      expect(browsingReleasableToResearch([card], TASK)).toBe(false);
    });

    it("keeps a card number out even alongside a task or site release", () => {
      const card = cardNumberConfidentiality(PERSON, ["intent-1"]);
      for (
        const alternative of [
          browserTaskAtom(TASK),
          releasedToSiteAtom(PERSON, bank),
        ]
      ) {
        expect(admits(browsingCeilingOf("main"), {
          anyOf: [...clauseAlternatives(card), alternative],
        })).toBe(false);
      }
    });

    it("admits to the finder the person's own data, and no payment card number they wrote", () => {
      const finder = browsingCeilingOf("finder");
      const own = { type: CFC_ATOM_TYPE.User, subject: PERSON };

      expect(admits(finder, own)).toBe(true);
      expect(admits(finder, cardNumberConfidentiality(PERSON, ["intent-1"])))
        .toBe(false);
    });

    it("admits to each role the task's words, and account data and releases on the role's sites alone", () => {
      const clauses = [words, account(bank), released(bank), account(shop)];
      const stored = [
        words,
        webAccountDataAtom(PERSON, bank),
        released(bank),
        webAccountDataAtom(PERSON, shop),
      ];
      const table = [
        ["main", [true, true, true, true]],
        ["research", [true, false, false, false]],
        ["logged-in", [true, true, false, false]],
        ["reader", [true, true, true, false]],
        ["checker", [true, true, true, false]],
        ["consent-checker", [true, true, true, false]],
      ] as const;

      for (const [role, expected] of table) {
        const ceiling = browsingCeilingOf(role, bank);

        expect([role, clauses.map((clause) => admits(ceiling, clause))])
          .toEqual([role, expected]);
        expect([role, stored.map((clause) => admits(ceiling, clause))])
          .toEqual([role, expected]);
      }
    });

    it("admits no account data or release on a session with no site", () => {
      expect(admits(browsingCeilingOf("reader", null), account(bank)))
        .toBe(false);
      expect(admits(browsingCeilingOf("reader"), released(bank))).toBe(false);
    });

    it("admits the page caveats to every role", () => {
      for (const role of ["main", "research", "consent-checker"] as const) {
        for (const caveat of caveats(bank)) {
          expect(admits(browsingCeilingOf(role), caveat)).toBe(true);
        }
      }
    });

    it("admits to no role the person's unreleased data, another person's, an address, or a caveat beside anything else", () => {
      for (
        const clause of [
          { type: CFC_ATOM_TYPE.User, subject: PERSON },
          webAccountDataAtom("did:key:zSomeoneElse", bank),
          webAccountDataConfidentiality("did:key:zSomeoneElse", bank),
          urlAddressAtom(PERSON, bank),
          { anyOf: [PERSON, caveats(bank)[0]] },
          browsingPromptConfidentiality({ ...TASK, browsingScope: "want-2" }),
        ]
      ) {
        expect(admits(browsingCeilingOf("main"), clause)).toBe(false);
      }
    });
  });
});
