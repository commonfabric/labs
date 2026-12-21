import { expect } from "@std/expect";

import { CFC_ATOM_TYPE, CFC_CONCEPT_KIND } from "@commonfabric/api/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import {
  AUTHENTICATED_SENDERS,
  calledFor,
  decided,
  type DeclassifierHit,
  IDENTIFIER_SOURCE,
  missingSources,
  personRelease,
  POSTAL_ADDRESS_SOURCE,
  type Release,
  releasedConfidentiality,
  releasedHits,
  searchedConfidentiality,
  type SiteOf,
} from "../../src/browsing/declassifiers.ts";
import {
  releasedToSiteAtom,
  webAccountDataAtom,
} from "../../src/cfc-browsing.ts";

const PERSON = "did:key:zPerson";
const SITE = "https://shop.example";
const OWNER = { type: CFC_ATOM_TYPE.User, subject: PERSON };
const RELEASED = releasedToSiteAtom(PERSON, SITE);
const OWNER_OR_SITE = { anyOf: [OWNER, RELEASED] };
const CONCEPTS = "https://commonfabric.org/cfc/concepts/";

/**
 * The sites a browser host would report, for the hosts these tests name: a
 * host's site is `https://` and its last two labels, except a public suffix,
 * which has none.
 */
const siteOf: SiteOf = (hosts) =>
  Promise.resolve(hosts.map((host) => {
    const labels = host.split(".");
    return host === "co.uk" || labels.length < 2
      ? null
      : `https://${labels.slice(-2).join(".")}`;
  }));

const SIGN_IN: Release = {
  site: SITE,
  consents: [{ reference: "intent_sign_in", words: "Sign in to shop.example" }],
};

/** A mail hit, with the facts CFS puts on it. */
const mail = (
  fromDomain: string,
  facts: { dmarcAligned?: boolean; sentByPerson?: boolean } = {},
): DeclassifierHit => ({
  sourceSystem: "google.gmail",
  collectionId: "gmail-inbox",
  title: "Your code",
  snippet: "Your code is 123456",
  facts: { kind: "mail", fromDomain, sentByPerson: false, ...facts },
  ifc: { confidentiality: [OWNER] },
});

const GOOD_MAIL = mail("mail.shop.example", { dmarcAligned: true });

/** A text-message hit: the message's lines joined with spaces. */
const text = (
  snippet: string,
  facts: { clipped?: boolean; receivedByPerson?: boolean } = {},
): DeclassifierHit => ({
  sourceSystem: "apple.imessage",
  collectionId: "imessage-messages",
  snippet: snippet.split(/\s+/).join(" "),
  facts: { kind: "message", receivedByPerson: true, clipped: false, ...facts },
  ifc: { confidentiality: [OWNER] },
});

/** A hit of one of the person's details. */
const detail = (
  sourceSystem: string,
  kind: "email-address" | "phone-number" | "postal-address",
  value: string,
  owner = true,
): DeclassifierHit => ({
  sourceSystem,
  title: kind,
  facts: { kind, value, owner },
  ifc: { confidentiality: [OWNER] },
});

/** What `release` releases of `hits`. */
const release = (hits: readonly DeclassifierHit[], to: Release = SIGN_IN) =>
  releasedHits(to, hits, PERSON, siteOf);

/** The values `release` releases of `hits`, or the kinds where none. */
const valuesOf = async (
  hits: readonly DeclassifierHit[],
  to: Release = SIGN_IN,
) => (await release(hits, to)).map((hit) => hit.value ?? hit.kind);

describe("declassifiers", () => {
  describe("site-correspondence", () => {
    it("releases mail only on a DMARC pass aligned with a From domain on the site", async () => {
      for (
        const hit of [
          mail("mail.shop.example"),
          mail("mail.shop.example", { dmarcAligned: false }),
          mail("other.example", { dmarcAligned: true }),
          {
            ...GOOD_MAIL,
            facts: {
              kind: "message" as const,
              receivedByPerson: true,
              clipped: false,
            },
          },
        ]
      ) {
        expect(await release([hit])).toEqual([]);
      }
      expect(await valuesOf([GOOD_MAIL])).toEqual(["123456"]);
    });

    it("releases of mail that names a code the one number that may be it, and otherwise the mail whole, for a reader", async () => {
      const saying = (title: string, snippet: string) => ({
        ...GOOD_MAIL,
        title,
        snippet,
      });

      const codes = [
        saying("Sign in", "123456 is your sign-in code."),
        saying("Sign in", "Enter PIN 4821 to go on. Tel. +1-555-0100"),
        saying("Your code: 123456", "Again, your code is 123456"),
      ];
      const whole = [
        saying("Your code", "Use 123456"),
        saying("Your code is 123456", "or 654321"),
        saying("Sign in", "Your code is 483-921. © 2026 Shop"),
        saying("Sign in", "Your code is G-482913. (c) 2026"),
        saying("Sign in", "Code: A1B2C3. Ref 99812"),
        saying("Order 48213", "Use promo code SAVE"),
        saying("Your PIN was changed", "for the card ending 4821"),
        saying("Your code", "Tap the link to see it"),
        saying("Sign in", "Your code is 123456789"),
      ];

      expect(await valuesOf(codes)).toEqual(["123456", "4821", "123456"]);
      expect(await valuesOf(whole)).toEqual(whole.map(() => "mail"));
    });

    it("binds the evidence for a code in mail to the code, and not to the mail", async () => {
      const [released] = await release([GOOD_MAIL]);

      expect(released).not.toHaveProperty("title");
      expect(released).not.toHaveProperty("snippet");
      expect(released.ifc.integrity).toEqual([
        decided("site-correspondence", SITE, {
          sourceSystem: "google.gmail",
          kind: "one-time-code",
          value: "123456",
        }, "intent_sign_in"),
      ]);
    });

    it("releases no mail the person sent", async () => {
      expect(
        await release([
          mail("mail.shop.example", { dmarcAligned: true, sentByPerson: true }),
        ]),
      ).toEqual([]);
    });

    it("releases no mail from a free mail provider or a shared platform, even to that site", async () => {
      const to = (site: string): Release => ({ ...SIGN_IN, site });

      expect(
        await release(
          [mail("gmail.com", { dmarcAligned: true })],
          to("https://gmail.com"),
        ),
      ).toEqual([]);
      expect(
        await release(
          [mail("news.sendgrid.net", { dmarcAligned: true })],
          to("https://sendgrid.net"),
        ),
      ).toEqual([]);
      // However its domain is spelled.
      for (const spelling of ["gmail.com.", "GMAIL.COM.", "gmail..com"]) {
        expect(
          await release(
            [mail(spelling, { dmarcAligned: true })],
            to("https://gmail.com"),
          ),
        ).toEqual([]);
      }
      expect(
        await valuesOf([mail("MAIL.Shop.Example", { dmarcAligned: true })]),
      ).toEqual(["123456"]);
    });

    it("releases only an origin-bound code for the site from a received, unclipped text message", async () => {
      expect(
        await valuesOf([text("Your code is 482913.\n\n@shop.example #482913")]),
      ).toEqual(["482913"]);
      // A code written for a page embedded in another is the embedded page's,
      // whatever the top-level page is.
      expect(
        await valuesOf([text("Code\n@bank.example #77AB @login.shop.example")]),
      )
        .toEqual(["77AB"]);
      expect(
        await valuesOf([
          text("Code\n@login.shop.example #77AB @frame.example"),
        ]),
      )
        .toEqual([]);
      // The top-level page must have a site of its own as well.
      expect(await valuesOf([text("Code\n@co.uk #77AB @login.shop.example")]))
        .toEqual([]);
      for (
        const other of [
          "Your code is 482913",
          "@evil.example #482913",
          "@shop.example #482913 trailing",
          "@co.uk #1234",
          "@shop.example #482913\nthanks",
          "@shop.example #12",
          `@shop.example #${"9".repeat(17)}`,
          "@shop.example #my-password!",
          "x@shop.example #482913",
        ]
      ) {
        expect(await valuesOf([text(other)])).toEqual([]);
      }
      expect(
        await valuesOf([text("@shop.example #482913", { clipped: true })]),
      ).toEqual([]);
      expect(
        await valuesOf([
          text("@shop.example #482913", { receivedByPerson: false }),
        ]),
      ).toEqual([]);
    });

    it("finds the code ending a message whose text holds an earlier one", async () => {
      expect(
        await valuesOf([
          text("Not @evil.example #1234 but @shop.example #5678"),
        ]),
      ).toEqual(["5678"]);
      expect(
        await valuesOf([text("Use @shop.example #5678 @evil.example #1234")]),
      ).toEqual([]);
    });

    it("asks the browser host only for the sites of hits it could release", async () => {
      const asked: string[][] = [];
      const recording: SiteOf = (hosts) => {
        asked.push([...hosts]);
        return siteOf(hosts);
      };

      await releasedHits(
        SIGN_IN,
        [
          GOOD_MAIL,
          mail("mail.sent.example", { dmarcAligned: true, sentByPerson: true }),
          mail("mail.unaligned.example"),
          { ...mail("mail.theirs.example", { dmarcAligned: true }), ifc: {} },
          text("@clipped.example #1234", { clipped: true }),
          text("@sms.example #1234"),
        ],
        PERSON,
        recording,
      );

      expect(asked).toEqual([["mail.shop.example", "sms.example"]]);
    });

    it("withholds every hit that needs a site when no host has one, and releases the rest", async () => {
      const unknown: SiteOf = (hosts) => Promise.resolve(hosts.map(() => null));
      const hits = [
        GOOD_MAIL,
        detail(IDENTIFIER_SOURCE, "email-address", "me@private.example"),
      ];

      expect(
        (await releasedHits(SIGN_IN, hits, PERSON, unknown)).map((hit) =>
          hit.value
        ),
      ).toEqual(["me@private.example"]);
    });
  });

  describe("my-identity and called-for", () => {
    it("releases the person's own identifiers, and a detail only when the words call for its kind", async () => {
      const shipping: Release = {
        site: SITE,
        consents: [{
          reference: "intent_ship",
          words: "Buy the kettle and ship it to me",
        }],
      };
      const address = detail(
        POSTAL_ADDRESS_SOURCE,
        "postal-address",
        "1 High Street",
      );

      expect(
        await valuesOf([
          detail(IDENTIFIER_SOURCE, "email-address", "me@private.example"),
          detail(
            IDENTIFIER_SOURCE,
            "email-address",
            "them@private.example",
            false,
          ),
        ]),
      ).toEqual(["me@private.example"]);
      expect(await valuesOf([address], shipping)).toEqual(["1 High Street"]);
      expect(await valuesOf([address])).toEqual([]);
      // A contact's address is someone else's, whatever the words.
      const contacts = detail(
        POSTAL_ADDRESS_SOURCE,
        "postal-address",
        "2 Low Road",
        false,
      );
      expect(await valuesOf([contacts], shipping)).toEqual([]);
    });

    for (
      const words of [
        "Buy the kettle and ship it to me",
        "send them to my home",
        "use my shipping address",
        "Deliver it to my flat",
        "Don't wrap it; ship it to me",
        "post it to my house",
        "Ship it to me, and don't call",
      ]
    ) {
      it(`finds "${words}" calls for the postal address`, () => {
        expect(calledFor({
          site: SITE,
          consents: [{ reference: "intent_w", words }],
        })).toBe("intent_w");
      });
    }

    for (
      const words of [
        "Post it on my blog",
        "Mail it to Sam",
        "check the delivery status",
        "deliver the slides",
        "ship the release",
        "Sign in to shop.example",
        "e-mail it to me",
        "send them to me by email",
        "mail it to me",
        "Don't ship it to me, I'll collect it",
        "never ship it to me",
        "I wouldnt want you to ship it to me",
        "I couldnt ask you to ship it to me",
        "I cannot have it ship to my home",
        "Avoid shipping it to my house",
        "Refuse to ship it to me",
        "mail it to my address",
        "post it to me on the forum",
        "Don’t ship it to me",
        "I don't want you to ship it to me",
        "I didn't ask you to ship it to me",
        "my home address must never be shared",
        "Book a table near my home address",
        "Find out my postal address",
        "What's my delivery address on file?",
        "Deliver it to me by email",
        "deliver them to me as a PDF",
      ]
    ) {
      it(`finds "${words}" calls for nothing`, () => {
        expect(calledFor({
          site: SITE,
          consents: [{ reference: "intent_w", words }],
        })).toBeUndefined();
      });
    }
  });

  describe("calledFor()", () => {
    it("reads an intent's words, and never a standing grant's", () => {
      const words = "Buy the kettle and ship it to me";

      expect(calledFor({
        site: SITE,
        consents: [{ reference: "want:want_ship", words }],
      })).toBeUndefined();
      expect(calledFor({
        site: SITE,
        consents: [
          { reference: "want:want_ship", words },
          { reference: "intent_ship", words },
        ],
      })).toBe("intent_ship");
    });
  });

  describe("missingSources()", () => {
    it("names each source a declassifier lacks, and only while it lacks it", () => {
      const shipping: Release = {
        site: SITE,
        consents: [{
          reference: "intent_ship",
          words: "Buy the kettle and ship it to me",
        }],
      };

      expect(missingSources(shipping, []).map((row) => row.source)).toEqual([
        AUTHENTICATED_SENDERS,
        IDENTIFIER_SOURCE,
        POSTAL_ADDRESS_SOURCE,
      ]);
      expect(missingSources(SIGN_IN, []).map((row) => row.source)).toEqual([
        AUTHENTICATED_SENDERS,
        IDENTIFIER_SOURCE,
      ]);
      expect(
        missingSources(shipping, [
          IDENTIFIER_SOURCE,
          POSTAL_ADDRESS_SOURCE,
        ]).map((row) => row.source),
      ).toEqual([AUTHENTICATED_SENDERS]);
    });
  });

  describe("releasedHits()", () => {
    it("releases no hit that carries no facts, and the same hit with them", async () => {
      const { facts: _facts, ...bare } = GOOD_MAIL;

      expect(await release([bare])).toEqual([]);
      expect(await release([GOOD_MAIL])).toHaveLength(1);
    });

    it("returns only what the site may have, each label releasing the person's clause to the site, with the evidence", async () => {
      const [released, code] = await release([
        { ...GOOD_MAIL, snippet: "Tap the link" },
        mail("shop.example"),
        text("Your code\n@shop.example #482913"),
      ]);

      expect(released).toMatchObject({
        sourceSystem: "google.gmail",
        kind: "mail",
        title: "Your code",
        snippet: "Tap the link",
        release: { site: SITE, by: "site-correspondence" },
      });
      expect(released).not.toHaveProperty("value");
      expect(code).toMatchObject({
        sourceSystem: "apple.imessage",
        kind: "one-time-code",
        value: "482913",
      });
      expect(code).not.toHaveProperty("snippet");
      const [owner, unscreened, influence] = code.ifc.confidentiality;
      expect(owner).toEqual(OWNER_OR_SITE);
      expect(unscreened).toMatchObject({
        kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
      });
      expect(influence).toMatchObject({
        kind: CFC_CONCEPT_KIND.PromptInfluence,
      });
      const value = {
        sourceSystem: "apple.imessage",
        kind: "one-time-code",
        value: "482913",
      };
      expect(code.ifc.integrity).toEqual([
        decided("site-correspondence", SITE, value, "intent_sign_in"),
      ]);
      expect(code.ifc.integrity[0].valueDigest).not.toBe(
        decided("site-correspondence", SITE, { ...value, value: "482914" }, "x")
          .valueDigest,
      );
    });

    it("rests a called-for detail on the consent whose words call for it", async () => {
      const [released] = await release(
        [detail(
          POSTAL_ADDRESS_SOURCE,
          "postal-address",
          "1 High Street",
        )],
        {
          site: SITE,
          consents: [
            { reference: "intent_first", words: "Find a kettle" },
            { reference: "intent_later", words: "Ship it to me" },
          ],
        },
      );

      expect(released.ifc.integrity[0].intentId).toBe("intent_later");
    });

    it("refuses a release with no consent, or to a site that is not https", async () => {
      await expect(release([GOOD_MAIL], { site: SITE, consents: [] })).rejects
        .toThrow("consent");
      await expect(
        release([GOOD_MAIL], { ...SIGN_IN, site: "http://shop.example" }),
      ).rejects.toThrow("https");
    });
  });

  describe("searchedConfidentiality()", () => {
    const OTHER = { type: CFC_ATOM_TYPE.User, subject: "did:key:zSomeoneElse" };
    const EXPIRES = {
      type: "https://commonfabric.org/cfc/atom/Expires",
      at: 1,
    };
    const of = (...labels: unknown[]) =>
      searchedConfidentiality(
        labels.map((confidentiality) => ({
          sourceSystem: "x",
          ifc: { confidentiality },
        })),
        PERSON,
      );

    it("carries every clause the person is not a reader of, and none they are", () => {
      expect(of([OWNER, { anyOf: [OWNER, OTHER] }], [OTHER])).toEqual([OTHER]);
      expect(of([{ anyOf: [OWNER, webAccountDataAtom(PERSON, SITE)] }]))
        .toEqual([]);
    });

    it("carries a malformed clause that names the person, and nothing for a hit with no label", () => {
      expect(of([{ anyOf: [OWNER, EXPIRES] }])).toEqual([{
        anyOf: [OWNER, EXPIRES],
      }]);
      expect(of([])).toBeUndefined();
    });
  });

  describe("releasedConfidentiality()", () => {
    const CAVEAT = {
      type: CFC_ATOM_TYPE.Caveat,
      kind: `${CONCEPTS}x`,
      source: {
        type: "https://commonfabric.org/cfc/atom/Resource",
        class: "c-1",
      },
    };
    const FACET = {
      type: "https://commonfabric.org/cfc/atom/Context",
      name: "facet:personal",
      subject: PERSON,
    };
    const labelled = (confidentiality: unknown): DeclassifierHit => ({
      sourceSystem: "apple.imessage",
      ifc: { confidentiality },
    });

    it("adds the site to each of the person's clauses and keeps caveats, adding to another party's text each caveat its label lacks", () => {
      const hit = labelled([OWNER, CAVEAT]);
      const own = releasedConfidentiality(hit, PERSON, RELEASED, false);
      const another = releasedConfidentiality(hit, PERSON, RELEASED, true) ??
        [];

      expect(own).toEqual([
        OWNER_OR_SITE,
        CAVEAT,
      ]);
      expect(another.slice(0, 2)).toEqual(own);
      expect(another.slice(2)).toMatchObject([
        { kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened },
        { kind: CFC_CONCEPT_KIND.PromptInfluence },
      ]);
      // A caveat of another kind lends no source.
      expect(JSON.stringify(another.slice(2))).not.toContain("c-1");
    });

    it("keeps a caveat clause of several kinds as it is, and adds each kind beside it", () => {
      // Any one alternative discharges such a clause, so it holds none of its
      // kinds for another party's text.
      const unscreened = {
        ...CAVEAT,
        kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
      };
      const either = {
        anyOf: [unscreened, {
          ...unscreened,
          kind: CFC_CONCEPT_KIND.PromptInfluence,
        }],
      };

      const released = releasedConfidentiality(
        labelled([OWNER, either]),
        PERSON,
        RELEASED,
        true,
      );

      expect(released?.slice(0, 2)).toEqual([OWNER_OR_SITE, either]);
      expect(released?.slice(2)).toMatchObject([
        { kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened },
        { kind: CFC_CONCEPT_KIND.PromptInfluence },
      ]);
    });

    it("withholds a hit search gave no label", () => {
      expect(
        releasedConfidentiality({ sourceSystem: "x" }, PERSON, RELEASED, false),
      ).toBeUndefined();
    });

    it("lends a held caveat's source to the caveat it adds", () => {
      const unscreened = {
        ...CAVEAT,
        kind: CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
      };
      const secret = {
        ...CAVEAT,
        kind: `${CONCEPTS}secret-material`,
        source: {
          type: "https://commonfabric.org/cfc/atom/Resource",
          class: "other",
        },
      };

      const added = (releasedConfidentiality(
        labelled([OWNER, secret, unscreened]),
        PERSON,
        RELEASED,
        true,
      ) ?? []).slice(3);

      expect(added).toEqual([{
        type: CFC_ATOM_TYPE.Caveat,
        kind: CFC_CONCEPT_KIND.PromptInfluence,
        source: CAVEAT.source,
      }]);
    });

    for (
      const [name, clause] of [
        ["another reader", {
          type: CFC_ATOM_TYPE.User,
          subject: "did:key:zSomeoneElse",
        }],
        ["a facet of the person's", FACET],
        [
          "a release to another site",
          releasedToSiteAtom(
            PERSON,
            "https://other.example",
          ),
        ],
      ] as const
    ) {
      it(`adds the site to a clause that holds the person beside ${name}, and keeps ${name}`, async () => {
        const hit = {
          ...text("Your code\n@shop.example #482913"),
          ifc: { confidentiality: [{ anyOf: [OWNER, clause] }] },
        };

        const [released] = await release([hit]);

        expect(released?.ifc.confidentiality[0]).toEqual({
          anyOf: [OWNER, clause, RELEASED],
        });
      });
    }

    it("leaves a clause that already holds the release to the site as it is, whatever the order of the atom's keys", () => {
      const reordered = {
        scope: { site: SITE },
        subject: PERSON,
        class: "released-to-site",
        type: CFC_ATOM_TYPE.Resource,
      };
      expect(reordered).toEqual(RELEASED);
      const clause = { anyOf: [OWNER, reordered] };

      expect(
        releasedConfidentiality(labelled([clause]), PERSON, RELEASED, false),
      ).toEqual([clause]);
      expect(
        releasedConfidentiality(labelled([OWNER]), PERSON, RELEASED, false),
      ).toEqual([OWNER_OR_SITE]);
    });

    it("withholds a value read in a signed-in session, and releases the same hit without the account data", async () => {
      const read = {
        ...text("Your code\n@shop.example #482913"),
        ifc: {
          confidentiality: [{
            anyOf: [OWNER, webAccountDataAtom(PERSON, SITE)],
          }],
        },
      };

      expect(await release([read])).toEqual([]);
      expect(
        await release([{ ...read, ifc: { confidentiality: [OWNER] } }]),
      ).toHaveLength(1);
    });

    for (
      const [name, clauses] of [
        ["a facet of the person's", [OWNER, FACET]],
        ["the person's account data", [
          OWNER,
          webAccountDataAtom(PERSON, SITE),
        ]],
        ["another person's data", [OWNER, {
          type: CFC_ATOM_TYPE.User,
          subject: "did:key:zSomeoneElse",
        }]],
        ["a resource that is not the person's", [OWNER, {
          type: "https://commonfabric.org/cfc/atom/Resource",
          class: "health",
        }]],
        ["an empty clause", [{ anyOf: [] }]],
        ["a label that is not a list", "owner"],
        ["nothing but a caveat", [CAVEAT]],
        ["no clause at all", []],
        ["junk among alternatives", [{ anyOf: [OWNER, "x", 3, null] }]],
        ["a caveat among the person's alternatives", [{
          anyOf: [OWNER, CAVEAT],
        }]],
        ["an expiry among the person's alternatives", [{
          anyOf: [OWNER, {
            type: "https://commonfabric.org/cfc/atom/Expires",
            at: 1,
          }],
        }]],
        ["a short spelling of a caveat", [OWNER, {
          ...CAVEAT,
          kind: "prompt-injection-risk-unscreened",
        }]],
      ] as const
    ) {
      it(`withholds a hit whose label holds ${name}`, async () => {
        const hit = {
          ...text("Your code\n@shop.example #482913"),
          ifc: { confidentiality: clauses },
        };

        expect(releasedConfidentiality(hit, PERSON, RELEASED, true))
          .toBeUndefined();
        expect(await release([hit])).toEqual([]);
      });
    }

    for (const ifc of [["garbage"], "owner", null, {}]) {
      it(`withholds a hit whose label is ${JSON.stringify(ifc)}`, () => {
        expect(
          releasedConfidentiality(
            { sourceSystem: "x", ifc },
            PERSON,
            RELEASED,
            true,
          ),
        ).toBeUndefined();
      });
    }
  });
});

describe("personRelease()", () => {
  const RELEASED = releasedToSiteAtom(PERSON, "https://clinic.example");
  const OTHER = { type: CFC_ATOM_TYPE.User, subject: "did:key:zSomeoneElse" };

  it("adds the alternative once to each clause that names the person, and leaves a clause that holds it", () => {
    const once = personRelease(
      [OWNER, { anyOf: [OTHER, OWNER] }],
      PERSON,
      RELEASED,
    );
    expect(once).toEqual([
      { anyOf: [OWNER, RELEASED] },
      { anyOf: [OTHER, OWNER, RELEASED] },
    ]);
    expect(personRelease(once ?? [], PERSON, RELEASED)).toEqual(once);
    // A value released to one site can be released to a second.
    const second = releasedToSiteAtom(PERSON, "https://shop.example");
    expect(personRelease([{ anyOf: [OWNER, RELEASED] }], PERSON, second))
      .toEqual([
        { anyOf: [OWNER, RELEASED, second] },
      ]);
  });

  it("releases nothing of a malformed clause, even one that names the person", () => {
    const expiry = {
      type: "https://commonfabric.org/cfc/atom/Expires",
      at: 1,
    };
    expect(personRelease([{ anyOf: [OWNER, expiry] }], PERSON, RELEASED))
      .toBeUndefined();
    expect(personRelease([OWNER], PERSON, RELEASED)).toEqual([
      { anyOf: [OWNER, RELEASED] },
    ]);
  });

  it("never learns the person from the label", () => {
    expect(personRelease([OTHER], PERSON, RELEASED)).toBeUndefined();
    expect(personRelease([{ anyOf: [OTHER, RELEASED] }], PERSON, RELEASED))
      .toBeUndefined();
  });
});
