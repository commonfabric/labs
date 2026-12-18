import { assert, assertEquals } from "@std/assert";
import { Identity, VerifierIdentity } from "@commonfabric/identity";
import { test } from "@commonfabric/test-support/test";
import { fromDID } from "../util.ts";
import { alice } from "./principal.ts";

test("fromDID rejects non-DID strings", async () => {
  const result = await fromDID("not-a-did");

  assert(result.error instanceof SyntaxError);
  assertEquals(
    result.error.message,
    'Invalid DID "not-a-did", must start with "did:"',
  );
});

test("fromDID rejects DID methods no principal's DID has", async () => {
  const result = await fromDID("did:web:example.com");

  assert(result.error instanceof SyntaxError);
  assertEquals(
    result.error.message,
    'Invalid DID "did:web:example.com", only a principal\'s "did:key:" or ' +
      '"did:peer:3" is supported',
  );
});

test("fromDID wraps did:key parser errors as syntax errors", async () => {
  const unsupportedDid =
    "did:key:z6DtMrg4Kv51UMAM8vJcCLcRywJfEB4dpHVxPCR6qm6hSV3N";

  const result = await fromDID(unsupportedDid);

  assert(result.error instanceof SyntaxError);
  assertEquals(
    result.error.message,
    `Invalid DID "${unsupportedDid}", RangeError: ${unsupportedDid} names no ` +
      "principal: it is not an ML-DSA-65 identifier or a canonical Ed25519 " +
      "did:key.",
  );
});

test("fromDID parses an ML-DSA-65 principal's did:peer:3 into a verifier", async () => {
  const did = Identity.fromMldsa65Seed(new Uint8Array(32).fill(3)).did();

  const result = await fromDID(did);

  assert(result.ok instanceof VerifierIdentity);
  assertEquals(result.ok.did(), did);
});

test("fromDID parses a valid did:key into a verifier", async () => {
  const did = alice.did();

  const result = await fromDID(did);

  assert(result.ok instanceof VerifierIdentity);
  assertEquals(result.ok.did(), did);
});
