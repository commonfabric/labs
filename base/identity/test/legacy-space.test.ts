import { assertEquals, assertNotEquals, assertRejects } from "@std/assert";

import { legacySpaceDid } from "../src/legacy-space.ts";
import { test } from "@commonfabric/test-support/test";

test("legacySpaceDid returns the DID the published derivation has always given the name", async () => {
  assertEquals(
    await legacySpaceDid("team-lunch"),
    "did:key:z6MkhAKxuP8cXuDNjyUJ2xgmjjgENQGm7zzo5Tg3V7vyYnzr",
  );
});

test("legacySpaceDid returns one DID per name, whoever asks", async () => {
  assertEquals(
    await legacySpaceDid("team-lunch"),
    await legacySpaceDid("team-lunch"),
  );
  assertNotEquals(
    await legacySpaceDid("team-lunch"),
    await legacySpaceDid("team-dinner"),
  );
});

test("legacySpaceDid returns a string and no key", async () => {
  assertEquals(typeof await legacySpaceDid("team-lunch"), "string");
});

test("legacySpaceDid refuses a name that is a DID", async () => {
  await assertRejects(
    () => legacySpaceDid("did:key:z6MkName"),
    Error,
    "A space name must not be a DID",
  );
});
