/** Checks the owner controls and the profile that readers receive. */

import {
  button,
  control,
  field,
  mockFile,
  test,
} from "@commonfabric/pattern-language/test";

import { Profile } from "./main.tsx";

export const naming =
  test("only an owner names the profile, and it names that owner", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cy = t.reader("Cy");
    const eve = t.stranger("Eve");
    const card = Profile({});
    return [
      cy.sees(card.profile, undefined),
      ben.sends(card.rename, { displayName: "Ada" }).refused("role"),
      cy.sends(card.rename, { displayName: "Ada" }).refused("role"),
      eve.sends(card.rename, { displayName: "Ada" }).refused("not-found"),
      ada.sends(card.rename, { displayName: "  " }).refused("handler"),
      ada.sends(card.rename, { displayName: "Ada L." }),
      cy.sees(card.profile, { displayName: "Ada L." }),
      ada.sees(card.mine, true),
      cy.sees(card.mine, false),
      ben.lacks(button("Save name", card)),
      cy.lacks(button("Save name", card)),
    ];
  });

export const picture =
  test("the picture is an image the owner stored in this space", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const card = Profile({});
    return [
      ada.sends(card.setPicture, {
        files: [{ name: "a.png", file: mockFile("image/png", "png") }],
      }).refused("handler"),
      ada.sends(card.rename, { displayName: "Ada" }),
      ada.sends(card.setPicture, {
        files: [{ name: "a.txt", file: mockFile("text/plain", "text") }],
      }).refused("handler"),
      ben.sends(card.setPicture, {
        files: [{ name: "b.png", file: mockFile("image/png", "png") }],
      }).refused("role"),
      ada.sends(card.setPicture, {
        files: [{ name: "a.png", file: mockFile("image/png", "png") }],
      }),
      ben.sees(card.profile, (p) => p !== undefined && p.picture !== undefined),
      ben.lacks(control("cf-avatar", "", card)),
      ada.sends(card.rename, { displayName: "Ada L." }),
      ben.sees(card.profile, (p) => p !== undefined && p.picture !== undefined),
      ada.sends(card.clearPicture, undefined),
      ben.sees(card.profile, (p) => p !== undefined && p.picture === undefined),
    ];
  });

/** The owner publishes a draft by pressing the profile's save button. */
export const publish =
  test("a reader sees the name saved through the form", (t) => {
    const ada = t.owner("Ada");
    const cy = t.reader("Cy");
    const card = Profile({});
    return [
      ada.fills(field("Profile name"), "Ada L."),
      cy.sees(card.profile, undefined),
      ada.presses(button("Save name")),
      cy.sees(card.profile, { displayName: "Ada L." }),
    ];
  });

/** The owner's device can publish and revoke without a UI gesture. */
export const identityAccess =
  test("only owners can publish and revoke external identities", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cy = t.reader("Cy");
    const eve = t.stranger("Eve");
    const card = Profile({});
    return [
      cy.sees(card.verifiedIdentities, []),
      ben.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("role"),
      cy.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("role"),
      eve.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("not-found"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }),
      cy.sees(card.profile, undefined),
      cy.sees(card.verifiedIdentities, []),
      cy.lacks(control("ul", "")),
      ada.sends(card.rename, { displayName: "Ada" }),
      ben.sends(card.revokeVerifiedIdentity, { type: "github", value: "ada" })
        .refused("role"),
      cy.sends(card.revokeVerifiedIdentity, { type: "github", value: "ada" })
        .refused("role"),
      eve.sends(card.revokeVerifiedIdentity, { type: "github", value: "ada" })
        .refused("not-found"),
      cy.sees(card.verifiedIdentities, [{
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }]),
      cy.sees(control("ul", "").textContent, "github ada entered by "),
      ada.sees(control("note", "Entered by").textContent, "You"),
      cy.sees(
        control("note", "Entered by").textContent,
        (name) =>
          name !== "Ada" && name !== "You" && name !== "Unknown author" &&
          name !== "Multiple authors" && name !== "",
      ),
      ada.sends(card.revokeVerifiedIdentity, { type: "github", value: "ada" }),
      cy.sees(card.verifiedIdentities, []),
      cy.lacks(control("ul", "")),
    ];
  });

/** Both operations require canonical keys. */
export const invalidIdentity =
  test("rejects malformed identity keys on publish and revoke", (t) => {
    const ada = t.owner("Ada");
    const card = Profile({});
    return [
      ada.sends(card.rename, { displayName: "Ada" }),
      ada.sends(card.publishVerifiedIdentity, {
        type: "",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "GitHub",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: " github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada ",
        verifiedAt: "2026-12-01T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.revokeVerifiedIdentity, { type: "", value: "ada" })
        .refused("handler"),
      ada.sends(card.revokeVerifiedIdentity, { type: "GitHub", value: "ada" })
        .refused("handler"),
      ada.sends(card.revokeVerifiedIdentity, { type: "github ", value: "ada" })
        .refused("handler"),
      ada.sends(card.revokeVerifiedIdentity, { type: "github", value: "" })
        .refused("handler"),
      ada.sends(card.revokeVerifiedIdentity, { type: "github", value: " ada" })
        .refused("handler"),
      ada.sees(card.verifiedIdentities, []),
    ];
  });

/** A malformed refresh must leave the previous claim intact. */
export const invalidVerificationTime =
  test("rejects malformed timestamps and impossible dates", (t) => {
    const ada = t.owner("Ada");
    const card = Profile({});
    return [
      ada.sends(card.rename, { displayName: "Ada" }),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: " 2026-12-01T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "yesterday",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-02-29T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-02-30T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-13-01T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T24:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:60:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00+25:00",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01t12:00:00z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "1900-02-29T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-04-31T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-01-00T12:00:00Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:60Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00-05:60",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00.Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00.1234567890Z",
      }).refused("handler"),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z ",
      }).refused("handler"),
      ada.sees(card.verifiedIdentities, [{
        verifiedAt: "2026-12-01T12:00:00Z",
      }]),
    ];
  });

/** Readers receive the supplied offset and fractional precision. */
export const verificationTime =
  test("preserves valid verification timestamps", (t) => {
    const ada = t.owner("Ada");
    const cy = t.reader("Cy");
    const card = Profile({});
    return [
      ada.sends(card.rename, { displayName: "Ada" }),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }),
      cy.sees(card.verifiedIdentities, [{
        verifiedAt: "2026-12-01T12:00:00Z",
      }]),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2024-02-29T23:59:59.123Z",
      }),
      cy.sees(card.verifiedIdentities, [{
        verifiedAt: "2024-02-29T23:59:59.123Z",
      }]),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2026-12-01T12:00:00-05:00",
      }),
      cy.sees(card.verifiedIdentities, [{
        verifiedAt: "2026-12-01T12:00:00-05:00",
      }]),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada",
        verifiedAt: "2000-02-29T00:00:00.123456789+23:59",
      }),
      cy.sees(card.verifiedIdentities, [{
        verifiedAt: "2000-02-29T00:00:00.123456789+23:59",
      }]),
    ];
  });

/** A refresh and repeated revocation leave neighboring keys alone. */
export const identityLifecycle =
  test("readers see each identity until its exact key is revoked", (t) => {
    const ada = t.owner("Ada");
    const cy = t.reader("Cy");
    const card = Profile({});
    return [
      ada.sends(card.rename, { displayName: "Ada" }),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "Ada",
        verifiedAt: "2026-12-01T12:00:00Z",
      }),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "Ada",
        verifiedAt: "2026-12-02T12:00:00Z",
      }),
      cy.sees(card.verifiedIdentities, [{
        type: "github",
        value: "Ada",
        verifiedAt: "2026-12-02T12:00:00Z",
      }]),
      ada.sends(card.publishVerifiedIdentity, {
        type: "signal",
        value: "Ada",
        verifiedAt: "2026-12-03T12:00:00Z",
      }),
      ada.sends(card.publishVerifiedIdentity, {
        type: "github",
        value: "ada-l",
        verifiedAt: "2026-12-04T12:00:00Z",
      }),
      cy.sees(card.verifiedIdentities, [
        { type: "github", value: "Ada" },
        { type: "signal", value: "Ada" },
        { type: "github", value: "ada-l" },
      ]),
      ada.sends(card.revokeVerifiedIdentity, { type: "github", value: "Ada" }),
      ada.sends(card.revokeVerifiedIdentity, { type: "github", value: "Ada" }),
      cy.sees(card.verifiedIdentities, [
        { type: "signal", value: "Ada" },
        { type: "github", value: "ada-l" },
      ]),
      cy.sees(card.profile, { displayName: "Ada" }),
    ];
  });

/** Each owner can replace or revoke only their own attested row. */
export const identityPrincipal =
  test("a named profile shows only its principal's identities", (t) => {
    const ada = t.owner("Ada");
    const ben = t.owner("Ben");
    const cy = t.reader("Cy");
    const card = Profile({});
    return [
      ada.sends(card.publishVerifiedIdentity, {
        type: "email",
        value: "team@example.org",
        verifiedAt: "2026-12-01T12:00:00Z",
      }),
      ben.sends(card.publishVerifiedIdentity, {
        type: "email",
        value: "team@example.org",
        verifiedAt: "2026-12-02T12:00:00Z",
      }),
      cy.sees(card.profile, undefined),
      cy.sees(card.verifiedIdentities, []),
      cy.lacks(control("ul", "")),
      ada.sends(card.rename, { displayName: "Ada" }),
      ada.sees(card.mine, true),
      ben.sees(card.mine, false),
      cy.sees(card.verifiedIdentities, [{
        verifiedAt: "2026-12-01T12:00:00Z",
      }]),
      ben.sends(card.rename, { displayName: "Ben" }),
      ben.sees(card.mine, true),
      cy.sees(card.verifiedIdentities, [{
        verifiedAt: "2026-12-02T12:00:00Z",
      }]),
      ben.sends(card.revokeVerifiedIdentity, {
        type: "email",
        value: "team@example.org",
      }),
      ben.sees(card.verifiedIdentities, []),
      cy.sees(card.verifiedIdentities, []),
      ada.sends(card.rename, { displayName: "Ada" }),
      cy.sees(card.verifiedIdentities, [{
        type: "email",
        value: "team@example.org",
        verifiedAt: "2026-12-01T12:00:00Z",
      }]),
    ];
  });

/** Creation inputs alone cannot attest to the principal they name. */
export const unattestedIdentity =
  test("readers never see an identity supplied for another principal", (t) => {
    const ada = t.owner("Ada");
    const ben = t.owner("Ben");
    const cy = t.reader("Cy");
    const card = Profile({
      verifiedIdentities: [{
        principal: ben,
        type: "email",
        value: "ada@example.org",
        verifiedAt: "2026-12-01T12:00:00Z",
      }],
    });
    return [
      ben.sends(card.rename, { displayName: "Ben" }),
      cy.sees(card.profile, { displayName: "Ben" }),
      ada.sees(card.verifiedIdentities, []),
      cy.sees(card.verifiedIdentities, []),
    ];
  });
