// Flat `test()` cases: this package's tests also run in a browser through
// `deno-web-test`, where `describe()` is not available.
//
// A real ceremony needs an authenticator and a user gesture, so these cases
// hand `PassKey` a host whose credential store answers as an authenticator
// would, and record what it was asked.

import { expect } from "@std/expect";

import { Identity } from "../src/identity.ts";
import { PassKey, type PassKeyHost } from "../src/pass-key.ts";
import { test } from "@commonfabric/test-support/test";

/** What the stand-in authenticator hands back: a credential, or nothing. */
type Answer = { id: string; prf?: AuthenticationExtensionsPRFOutputs } | null;

/**
 * A host for relying party `example.test` whose credential store answers
 * every request with `answer`, and the options each request carried.
 */
function hostAnswering(answer: Answer) {
  const created: CredentialCreationOptions[] = [];
  const got: CredentialRequestOptions[] = [];
  const credential = answer === null ? null : {
    id: answer.id,
    type: "public-key",
    getClientExtensionResults: () => ({ prf: answer.prf }),
  };
  const host: PassKeyHost = {
    rpId: "example.test",
    credentials: {
      create: (options) => {
        created.push(options ?? {});
        return Promise.resolve(credential);
      },
      get: (options) => {
        got.push(options ?? {});
        return Promise.resolve(credential);
      },
    },
  };
  return { host, created, got };
}

const SEED = new Uint8Array(32).map((_, i) => i);

test("PassKey.create() asks for a discoverable key with PRF for the host's relying party", async () => {
  const { host, created } = hostAnswering({
    id: "cred-1",
    prf: { enabled: true },
  });

  const passKey = await PassKey.create("ada", "Ada", host);

  expect(passKey.id()).toBe("cred-1");
  const publicKey = created[0]?.publicKey;
  expect(publicKey?.rp).toEqual({ id: "example.test", name: "Common Fabric" });
  expect(publicKey?.user.name).toBe("ada");
  expect(publicKey?.user.displayName).toBe("Ada");
  expect(publicKey?.authenticatorSelection?.residentKey).toBe("required");
  expect(publicKey?.extensions?.prf?.eval?.first).toEqual(
    new TextEncoder().encode("PRF_SALT"),
  );
});

test("PassKey.create() throws when no credential is made, or one is made without PRF", async () => {
  await expect(PassKey.create("ada", "Ada", hostAnswering(null).host))
    .rejects.toThrow("Could not create passkey");
  await expect(
    PassKey.create("ada", "Ada", hostAnswering({ id: "cred-1" }).host),
  ).rejects.toThrow("prf extension not supported");
  await expect(
    PassKey.create(
      "ada",
      "Ada",
      hostAnswering({ id: "cred-1", prf: { enabled: false } }).host,
    ),
  ).rejects.toThrow("prf extension not supported");
});

test("PassKey.createRootKey() throws for a passkey that was just created", async () => {
  // Creation reports PRF as enabled but carries no PRF output.
  const { host } = hostAnswering({ id: "cred-1", prf: { enabled: true } });
  const passKey = await PassKey.create("ada", "Ada", host);

  await expect(passKey.createRootKey()).rejects.toThrow("No PRF found");
});

test("PassKey.get() asks the host's relying party for a credential with PRF, as the options say", async () => {
  const { host, got } = hostAnswering({
    id: "cred-2",
    prf: { results: { first: SEED.buffer } },
  });
  const allowCredentials: PublicKeyCredentialDescriptor[] = [
    { type: "public-key", id: new Uint8Array([1, 2, 3]) },
  ];

  const passKey = await PassKey.get(
    {
      mediation: "conditional",
      userVerification: "required",
      allowCredentials,
    },
    host,
  );
  const defaulted = await PassKey.get(undefined, host);

  expect([passKey.id(), defaulted.id()]).toEqual(["cred-2", "cred-2"]);
  expect(got[0]?.mediation).toBe("conditional");
  expect(got[0]?.publicKey?.rpId).toBe("example.test");
  expect(got[0]?.publicKey?.userVerification).toBe("required");
  expect(got[0]?.publicKey?.allowCredentials).toEqual(allowCredentials);
  expect(got[1]?.mediation).toBeUndefined();
  expect(got[1]?.publicKey?.userVerification).toBe("preferred");
  expect(got[1]?.publicKey?.allowCredentials).toEqual([]);
});

test("PassKey.get() throws when no credential is found, or one is found without PRF output", async () => {
  await expect(PassKey.get({}, hostAnswering(null).host)).rejects.toThrow(
    "Could not create credentials",
  );
  await expect(
    PassKey.get({}, hostAnswering({ id: "cred-2", prf: {} }).host),
  ).rejects.toThrow("prf extension not supported");
});

test("PassKey.createRootKey() returns the identity whose seed is the PRF output", async () => {
  const expected = (await Identity.fromRaw(SEED)).did();
  // The output as an `ArrayBuffer`, and as a view into a larger buffer.
  const padded = new Uint8Array(40);
  padded.set(SEED, 4);
  for (const first of [SEED.buffer, padded.subarray(4, 36)]) {
    const { host } = hostAnswering({
      id: "cred-2",
      prf: { results: { first } },
    });
    const passKey = await PassKey.get({}, host);

    expect((await passKey.createRootKey()).did()).toBe(expected);
  }
});

test("PassKey.get() asks for the ML-DSA-65 seed's PRF output beside the root key's, and createRootKey() binds its ML-DSA-65 key", async () => {
  const mldsa65Seed = new Uint8Array(32).fill(5);
  const { host, got } = hostAnswering({
    id: "cred-3",
    prf: { results: { first: SEED.buffer, second: mldsa65Seed.buffer } },
  });
  const passKey = await PassKey.get({}, host);
  const prfEval = got[0]?.publicKey?.extensions?.prf?.eval;
  expect(new TextDecoder().decode(prfEval?.second as Uint8Array)).toBe(
    "commonfabric/identity/mldsa65-seed",
  );

  const root = await passKey.createRootKey();
  expect(root.did()).toBe((await Identity.fromRaw(SEED)).did());
  expect(root.mldsa65Did).toBe(
    Identity.fromMldsa65Seed(mldsa65Seed).did(),
  );
});

test("PassKey.createRootKey() binds no ML-DSA-65 key when the authenticator returns one PRF output", async () => {
  const { host } = hostAnswering({
    id: "cred-4",
    prf: { results: { first: SEED.buffer } },
  });
  expect((await (await PassKey.get({}, host)).createRootKey()).mldsa65Did)
    .toBeUndefined();
});
