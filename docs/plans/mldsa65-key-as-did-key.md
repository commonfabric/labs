# Common Fabric identifiers and signing keys

**Proposed for the new runtime.** A signature travels with the public key needed
to verify it. A reference to a principal or space needs only a short, stable
identifier. A verifier can derive that identifier from the key without a
lookup or a Base58 conversion of the public key.

## What travels on the wire

| What the field carries | Form           | Where it appears                                                  |
| ---------------------- | -------------- | ----------------------------------------------------------------- |
| Signing key            | `did:key:ukS…` | `iss` of a signed invocation or delegation                        |
| Compact identifier     | `did:cf:1z…`   | Audience, subject, space, access list, invite, recorded principal |
| Signature              | 3,309 bytes    | Signature field beside the signed statement                       |

An identifier alone conveys no authority. A signature authenticates a
statement by the signing key. A verified delegation chain determines whose
authority the signer may exercise and within what scope.

## Deriving a `did:cf` identifier

Let `K` be the 1,952 raw public key bytes of an ML-DSA-65 key in the
[`pkEncode` format of FIPS 204](https://doi.org/10.6028/NIST.FIPS.204).
The proposed rule is

```text
digest = SHA-256(K)
identifier = "did:cf:1z" || base58btc(digest)
```

Here `||` means concatenation. The method name is `cf`. The digit `1`
selects ML-DSA-65 and SHA-256. The `z` is the multibase marker for the Bitcoin
Base58 alphabet. The encoder writes that marker exactly once.

Hash exactly `K`. Exclude the multicodec tag, any text encoding, and all DID
prefixes. Encode the 32 digest bytes directly, without a multihash header.
Preserve each leading zero byte as a leading `1`. The encoded digest has
32 to 44 characters, so the whole identifier has 41 to 53 ASCII characters.

A reader requires the exact prefix, decodes the suffix as Base58btc, requires
32 bytes, and checks that re-encoding gives the identical text. It rejects
unknown selectors, other alphabets, whitespace, and padding. Comparisons are
case-sensitive. For binary comparisons, retain the selector alongside the
digest. A different public key algorithm or hash needs a distinct selector
because the hash input carries no algorithm tag.

## Audience of a signed memory invocation

| Field | `session.open`          | `connection.auth`       |
| ----- | ----------------------- | ----------------------- |
| `iss` | Signer's `did:key:ukS…` | Signer's `did:key:ukS…` |
| `aud` | Service's `did:cf:1z…`  | Service's `did:cf:1z…`  |
| `sub` | Space's `did:cf:1z…`    | Absent                  |

At startup the server derives its expected audience from the service's raw
public key `S`. In multibase notation the rule is

```text
aud = "did:cf:1" || multibase_base58btc(SHA-256(S))
```

The multibase output includes the `z`. All instances serving one logical
endpoint use the same service identity and advertise the same audience in
`hello.ok`. The client takes that value from the authenticated connection
to the intended service and signs it as part of the invocation.

The server rejects a missing `aud` or one that differs from its own expected
value. This check takes one exact string comparison. A valid signature for
another service fails that check. Changing the signed audience invalidates
the signature. For `session.open`, the server also checks that `sub` matches
the requested space. For example, opening two spaces on one service changes
`sub` and leaves `aud` unchanged.

Rotating the service identity key changes the audience. Clients obtain the
new audience and sign fresh invocations for it. A deployment that needs to
rotate instance keys independently can keep a stable service identity and
delegate authority to the instances. The service key still determines
`aud` in that design.

## Sending and verifying a key

The signer uses the ML-DSA-65 form in the
[`did:key` draft](https://w3c-ccg.github.io/did-key-spec/).

```text
iss = "did:key:u" || base64url_unpadded(0x91 0x24 || K)
```

The two bytes `91 24` encode the unsigned varint for multicodec `0x1211`.
The result starts with `did:key:ukS` and has 2,615 ASCII characters. The
reader checks the prefix and length, decodes once, checks the tag and key
length, and requires canonical unpadded Base64url, including zero unused
bits in the final character. A prefix match alone cannot validate a key.

For a signed `session.open` or `connection.auth` invocation, the verifier
performs these checks.

1. Decode the signer's `iss` to obtain `K`. Keep the signed invocation
   intact. Replacing `iss` with the compact identifier changes the signed
   bytes.
2. Verify the bare ML-DSA-65 signature with `K` over the protocol's signed
   message. Check the command, audience, challenge, validity interval and
   request fields that the invocation covers. Use the empty ML-DSA context.
   Every signed format must distinguish its purpose in the signed bytes.
3. Derive the signer's `did:cf` from `K`. Without a delegation, this is
   the authenticated principal. With a delegation, verify the chain before
   selecting the acting principal or granting access.

For each delegation, verify the signature with the key in its own `iss`.
Compare its `aud` with the compact identifier derived from the next link's
`iss`, or with the session signer's identifier at the end of the chain.
Apply scope, expiry, revocation and delegation rules independently of key
verification. For example, a device that represents a person signs as the
device. The delegation supplies the authority to act as the person.

A connection authenticated by `connection.auth` can retain the validated key
and identifier for the authentication lifetime. A session opened under that
authentication still needs an authorization decision. A recipient given
only a compact identifier needs a matching public key to verify a signature.

## Interoperability check

Use `seeds[0].publicKey` in the
[identity test vectors](https://github.com/commonfabric/labs/blob/0e0339e1118d7e7beab84a4ee023416033a4e276/base/identity/test/vectors/hybrid-identity.json).
Hex-decode that field before hashing. The expected values are

```text
SHA-256(K) in hex
bdd2bbd7c668739bec721bb93aaf72540f9415f55c4a9d96600e21fa22284076

Compact identifier
did:cf:1zDmzRsmLNQjHJCpeMJc1ysn6pVE6jVLcNWVcfFrtFMK8y
```

The corresponding signer starts with `did:key:ukSRND5rayDxTNlr`. Deriving
the identifier from the full `did:key` and from the raw key must give the
same result. Hashing the tagged key or the text of the signer must fail the
comparison.

## Implementation and rollout

1. Specify the key encoding, identifier, signature and signing inputs together
   in the ML-DSA-65 identity specification. Share vectors between TypeScript
   and Rust. Cover leading zero digest bytes, wrong tags, noncanonical text,
   key substitutions, and mismatched delegation links.
2. Give signing keys and compact identifiers separate parsers and types.
   Check field limits independently. A 256-character limit fits a compact
   reference and rejects a signer. Audit HTTP headers, routed records and
   stored proofs as well as session messages.
3. Update verifiers and signers together for the fresh runtime. Check signed
   invocations, delegations, revocations, space creation, and statements that
   authorize durable changes. Test that a signature for one purpose cannot
   authorize another, including when the protocol signs a digest. Check
   that a valid invocation for one audience fails at a different audience
   and that a signed open for one space fails for a different space.
4. Use compact identifiers consistently in access checks, labels, and storage.
   A `did:peer:3` digest alone cannot be converted into a `did:cf` digest.
   A fresh deployment creates new identities. Any retained data needs an
   explicit migration with authenticated keys and a decision about which
   grants to carry forward. Rewriting signed records invalidates signatures.

## Decisions before adoption

- Confirm the selector assignment and digest format with implementers.
  The proposal fixes `1` to ML-DSA-65 with SHA-256 over the raw public key.
- Decide whether Common Fabric will publish a DID method specification.
  Public interoperability requires defining resolution, DID document
  construction, key lifecycle, and security and privacy considerations under
  [DID Core §8](https://www.w3.org/TR/did-core/#methods). This draft defines
  an identifier and its verification given a key. It assumes no public
  registry or resolution service.
