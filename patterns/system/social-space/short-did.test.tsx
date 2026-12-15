/** Display boundaries for the method-specific part of a DID. */

import { test } from "@commonfabric/pattern-language/test";

import Display from "./short-did.ts";

/** Shortens a long key. */
export const longDidKey = test("shortens a long key", (t) => {
  const owner = t.owner("Ada");
  const display = Display({
    did: "did:key:z6MkecWJLQz2vTvJQeDQbKjZ7CMuGJQDW62248YMiefPYdTN",
  });
  return [owner.sees(display.label, "did:key:…YdTN")];
});

/** Shows a part of twenty characters whole. */
export const partOfTwentyWhole =
  test("shows a part of twenty characters whole", (t) => {
    const owner = t.owner("Ada");
    const display = Display({ did: "did:key:aaaaaaaaaaaaaaaaaaaa" });
    return [owner.sees(display.label, "did:key:aaaaaaaaaaaaaaaaaaaa")];
  });

/** Shortens a part of twenty-one characters. */
export const partOfTwentyOneShortened =
  test("shortens a part of twenty-one characters", (t) => {
    const owner = t.owner("Ada");
    const display = Display({ did: "did:key:aaaaaaaaaaaaaaaaaaaaa" });
    return [owner.sees(display.label, "did:key:…aaaa")];
  });

/** Keeps the final four characters. */
export const lastFourNotFirstFour =
  test("keeps the final four characters", (t) => {
    const owner = t.owner("Ada");
    const display = Display({ did: "did:key:aaaaaaaaaaaaaaaaaaaaWXYZ" });
    return [owner.sees(display.label, "did:key:…WXYZ")];
  });

/** Shows a short web DID whole. */
export const shortDidWebWhole = test("shows a short web DID whole", (t) => {
  const owner = t.owner("Ada");
  const display = Display({ did: "did:web:example.com" });
  return [owner.sees(display.label, "did:web:example.com")];
});

/** Counts colons inside a web identifier. */
export const longPartWithColonsShortened =
  test("counts colons inside a web identifier", (t) => {
    const owner = t.owner("Ada");
    const display = Display({
      did: "did:web:example.com:users:alice-in-wonderland",
    });
    return [owner.sees(display.label, "did:web:…land")];
  });

/** Keeps an empty identifier. */
export const emptyPartWhole = test("keeps an empty identifier", (t) => {
  const owner = t.owner("Ada");
  const display = Display({ did: "did:key:" });
  return [owner.sees(display.label, "did:key:")];
});

/** Keeps twenty code points even with surrogate pairs. */
export const twentyCodePointsWhole =
  test("keeps twenty code points even with surrogate pairs", (t) => {
    const owner = t.owner("Ada");
    const display = Display({ did: "did:key:aaaaaaaaaaaaaaaa🍩🍩🍩🍩" });
    return [owner.sees(display.label, "did:key:aaaaaaaaaaaaaaaa🍩🍩🍩🍩")];
  });

/** Keeps four complete supplementary characters. */
export const twentyOneCodePointsCutByCodePoint =
  test("keeps four complete supplementary characters", (t) => {
    const owner = t.owner("Ada");
    const display = Display({ did: "did:key:aaaaaaaaaaaaaaaaa🍩🍩🍩🍩" });
    return [owner.sees(display.label, "did:key:…🍩🍩🍩🍩")];
  });

/** Preserves the wildcard. */
export const starUnchanged = test("preserves the wildcard", (t) => {
  const owner = t.owner("Ada");
  const display = Display({ did: "*" });
  return [owner.sees(display.label, "*")];
});

/** Preserves a name. */
export const nameUnchanged = test("preserves a name", (t) => {
  const owner = t.owner("Ada");
  const display = Display({ did: "alice" });
  return [owner.sees(display.label, "alice")];
});

/** Preserves text with an empty method. */
export const emptyMethodUnchanged =
  test("preserves text with an empty method", (t) => {
    const owner = t.owner("Ada");
    const display = Display({ did: "did::aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" });
    return [owner.sees(display.label, "did::aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")];
  });

/** Preserves a missing separator. */
export const noPartUnchanged = test("preserves a missing separator", (t) => {
  const owner = t.owner("Ada");
  const display = Display({ did: "did:key" });
  return [owner.sees(display.label, "did:key")];
});

/** Requires the lowercase prefix. */
export const uppercasePrefixUnchanged =
  test("requires the lowercase prefix", (t) => {
    const owner = t.owner("Ada");
    const display = Display({ did: "DID:key:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" });
    return [
      owner.sees(display.label, "DID:key:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
    ];
  });

/** Preserves the empty string. */
export const emptyStringEmpty = test("preserves the empty string", (t) => {
  const owner = t.owner("Ada");
  const display = Display({ did: "" });
  return [owner.sees(display.label, "")];
});

/** Shows an empty label for an absent DID. */
export const undefinedEmpty =
  test("shows an empty label for an absent DID", (t) => {
    const owner = t.owner("Ada");
    const display = Display({});
    return [owner.sees(display.label, "")];
  });
