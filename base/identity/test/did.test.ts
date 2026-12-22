import { assertEquals, assertThrows } from "@std/assert";

import {
  assertNotDID,
  DID_PREFIX,
  isDID,
  isWellFormedDID,
  parseDID,
} from "../src/did.ts";
import { test } from "@commonfabric/test-support/test";

// The whole rule: the exact prefix `did:`, and nothing else about the string.
// These tests are the place that rule is pinned, so each case names the
// property it holds rather than a DID that happens to be handy.

test("isDID accepts any string carrying the exact `did:` prefix", () => {
  assertEquals(isDID("did:example:abcExample"), true);
  assertEquals(isDID("did:web:example.com"), true);
  // No second colon, no method-specific id, no method at all: still a DID.
  assertEquals(isDID("did:example"), true);
  assertEquals(isDID("did:"), true);
  // Extra colons are the caller's business, not this predicate's.
  assertEquals(isDID("did:example:abc:more:parts"), true);
  // Whitespace and control characters after the prefix do not disqualify it.
  assertEquals(isDID("did:example:abc\n"), true);
});

test("isDID rejects a string whose prefix differs in any character", () => {
  assertEquals(isDID("DID:example:abcExample"), false);
  assertEquals(isDID("Did:example:abcExample"), false);
  assertEquals(isDID(" did:example:abcExample"), false);
  assertEquals(isDID("xdid:example:abcExample"), false);
  assertEquals(isDID("did"), false);
  assertEquals(isDID(""), false);
});

test("isDID rejects a value that is not a string", () => {
  assertEquals(isDID(undefined), false);
  assertEquals(isDID(null), false);
  assertEquals(isDID(42), false);
  assertEquals(isDID({ toString: () => "did:example:abc" }), false);
  assertEquals(isDID(["did:example:abc"]), false);
});

test("parseDID splits a DID into its method and identifier", () => {
  assertEquals(parseDID("did:example:abcExample"), {
    did: "did:example:abcExample",
    method: "example",
    id: "abcExample",
  });
  // Everything after the method's colon is the identifier, colons included.
  assertEquals(parseDID("did:web:example.com%3A8080#frag"), {
    did: "did:web:example.com%3A8080#frag",
    method: "web",
    id: "example.com%3A8080#frag",
  });
  assertEquals(parseDID("did:example:a:b"), {
    did: "did:example:a:b",
    method: "example",
    id: "a:b",
  });
});

test("parseDID reports an empty identifier when no colon follows the method", () => {
  assertEquals(parseDID("did:example"), {
    did: "did:example",
    method: "example",
    id: "",
  });
  assertEquals(parseDID("did:"), { did: "did:", method: "", id: "" });
});

test("parseDID returns `undefined` for anything that is not a DID", () => {
  assertEquals(parseDID("DID:example:abcExample"), undefined);
  assertEquals(parseDID("my-space"), undefined);
  assertEquals(parseDID(undefined), undefined);
});

test("assertNotDID throws for a DID, naming the role and the value", () => {
  const error = assertThrows(
    () => assertNotDID("did:example:abcExample", "A space name"),
    Error,
    "A space name must not be a DID",
  );
  assertEquals(error.message.includes('"did:example:abcExample"'), true);
  assertEquals(error.message.includes("DIDs are not accepted here"), true);
});

test("assertNotDID returns for a value that is not a DID", () => {
  assertNotDID("my-space", "A space name");
  assertNotDID("DID:example:abcExample", "A space name");
  assertNotDID("", "A space name");
});

test("the prefix is the literal string the rule is written against", () => {
  assertEquals(DID_PREFIX, "did:");
});

test("isWellFormedDID accepts a DID in DID Core syntax as written", () => {
  assertEquals(isWellFormedDID("did:example:abcExample"), true);
  assertEquals(isWellFormedDID("did:web:example.com:user%20a"), true);
});

test("isWellFormedDID refuses every other spelling isDID admits", () => {
  // Each passes isDID, and each could be shown or compared as a principal it
  // is not.
  for (
    const spelling of [
      "did:example:abcExample ",
      "did:example:abcExample\n",
      "did:example:abc\u200bExample",
      "did:example:abc Example",
      "did:EXAMPLE:abcExample",
      "did:example:",
      "did:example",
      "did:example:abcExample:",
      `did:example:${"z".repeat(256)}`,
    ]
  ) {
    assertEquals(isDID(spelling), true, spelling);
    assertEquals(isWellFormedDID(spelling), false, spelling);
  }
  assertEquals(isWellFormedDID(" did:example:abcExample"), false);
  assertEquals(isWellFormedDID(undefined), false);
});
