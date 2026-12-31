# Post-quantum identities: ML-DSA-65 keys, identifiers, and signatures

This document specifies how a principal (a person, a space, a server, an agent)
is identified and how it signs. Every principal is an ML-DSA-65 key. The
[identity package](../../base/identity/README.md) implements this format in
TypeScript, and `runtime/core/identity/` implements it in Rust. The
[runtime](compiled-row-runtime/22-identity-and-delegation.md) identifies a
principal by the identifier defined here, accepts no other, and signs in a form
of its own, which
"[Signatures of the compiled row runtime](#signatures-of-the-compiled-row-runtime)"
sets beside the form of this document. Every implementation, in any language,
is checked against the test vectors in
[`base/identity/test/vectors/`](../../base/identity/test/vectors/).

## Why

ML-DSA (FIPS 204) is a signature algorithm designed to resist attack by a
quantum computer, and ML-DSA-65 is its parameter set at NIST security category
3. An ML-DSA-65 public key is 1,952 bytes. Putting it in the identifier would
break the length limits, file names, and record sizes that identifiers pass
through, so an identifier names a hash of the key instead, and whatever proves
something as that identifier carries the key beside the proof.

## Terms

- A _seed_ is the 32 bytes of secret a principal's key and every secret of
  the principal derive from, which never crosses a network. It is not the
  key-generation seed ξ of FIPS 204, which HKDF derives from it.
- An _ML-DSA-65 key_ is the ML-DSA-65 public key a principal signs with, 1,952
  bytes.
- An _identifier_ is the `did:peer:3` that names an ML-DSA-65 key (see
  "Identifiers").
- A _principal_ is named by its identifier, and signs with the key its seed
  derives.

## The signature algorithm

Every signature is an ML-DSA-65 signature as FIPS 204 specifies it, in its pure
form, which signs the message itself rather than a digest of it:

| Value       | Bytes | Encoding                              |
| ----------- | ----- | ------------------------------------- |
| public key  | 1,952 | FIPS 204 `pkEncode`                   |
| private key | 32    | the seed ξ of FIPS 204 key generation |
| signature   | 3,309 | FIPS 204 `sigEncode`                  |

This repository adds two requirements to FIPS 204:

- A signer signs in the hedged form, mixing fresh randomness into the nonce,
  unless the protocol it signs for needs a signature made again over the same
  message to be the same bytes; such a signer uses the deterministic form.
  Verifiers cannot tell the forms apart, so no other signer may assume two
  signatures over one message are equal.
- The context string `ctx` of every principal signature (see
  "[Principal signatures](#principal-signatures)") is the UTF-8 encoding of the
  DID of the principal the signature is made as. A signature made as one
  principal therefore does not verify as another. A signature of the compiled
  row runtime has the empty context instead.

## Deriving keys from a seed

An ML-DSA-65 key and everything else an identity derives come from its seed with
HKDF-SHA-256 (RFC 5869), an empty salt, and an output of 32 bytes. Info strings
are ASCII:

| Derived value                | Info string                            |
| ---------------------------- | -------------------------------------- |
| key-generation seed ξ        | `commonfabric/identity/mldsa65`        |
| child seed for the name N    | `commonfabric/identity/derive/` then N |
| named secret for the label L | `commonfabric/identity/secret/` then L |

A name or label is appended in UTF-8. A name or label holding a lone surrogate
is refused, since UTF-8 encodes every lone surrogate as U+FFFD and two names
would then derive one value.

A child seed is the seed of another principal. A named secret is a symmetric key
that only the holder of the seed can recompute.

### Where a seed comes from

A seed is made on a device that uses it, and never crosses a network. Its
person may copy it by hand to another of their devices. A seed is made one of
these ways:

- A passkey's seed is the passkey's PRF output for the input, the UTF-8 string
  `commonfabric/identity/mldsa65-seed`. No other PRF input of a passkey gives a
  seed.
- A key file's seed is 32 fresh random bytes (see "Key files and stored keys").
- A recovery phrase's seed is 32 fresh random bytes, shown to their person as
  the 24 words of its BIP-39 English encoding.

No protocol sends a seed.

## Identifiers

A principal's identifier is the `did:peer:3` of the `did:peer:2` whose one
element is its ML-DSA-65 key, for authentication, as the [Peer DID Method
Specification](https://identity.foundation/peer-did-method-spec/) defines
methods 2 and 3:

    did:peer:2.Vz<base58btc(varint(0x1211) || K)>
    did:peer:3z<base58btc(0x12 || 0x20 || SHA-256(".Vz…"))>

where K is the ML-DSA-65 key, `0x1211` is the multicodec code `mldsa-65-pub`
(its varint is the two bytes `91 24`), and the hash is over the UTF-8 encoding
of the `did:peer:2` with its `did:peer:2` prefix removed, so starting at `.V`.
`0x12 0x20` makes the digest a SHA-256 multihash. Every identifier is 57
characters long and matches `^did:peer:3zQm[1-9A-HJ-NP-Za-km-z]{44}$`; a
verifier also checks that the base58btc text decodes to the multihash and
encodes back to the same text. A space is named the same way, by the identifier
of its key.

Nothing resolves an identifier, and nothing needs to: the `did:peer:2` form is
never sent, and every signature travels with the ML-DSA-65 key the identifier
names, from which a verifier recomputes the identifier. That recomputation
base58-encodes 1,954 bytes, and the usual encoder, which divides the whole
number by 58 once per digit, takes milliseconds to do it: more than the
ML-DSA-65 verification beside it. A verifier therefore uses an encoder whose
time does not grow with the square of the input, such as one that splits the
number by powers of 58^9 (`base/identity/src/base58.ts`). An identifier is a
stable pseudonym, recognized wherever its principal acts; the method's advice to
use one identifier per relationship, against linking, does not apply.

## Principal signatures

A principal signature is the bytes that prove a principal signed a payload P:
the principal's ML-DSA-65 key K, then the ML-DSA-65 signature over P made with
the principal's DID as its context, 5,261 bytes in all.

A verifier accepts a principal signature when it is exactly 5,261 bytes long,
K's identifier is the principal's, and the ML-DSA-65 signature verifies under K
with the principal's DID as its context. `signHybrid()` and
`verifyHybridSignature()` in `base/identity/src/principal.ts`, and
`try_sign_hybrid` and `verify_hybrid_signature` in `runtime/core/identity/`,
implement this.

## Signatures of the compiled row runtime

The compiled row runtime identifies a principal by the ML-DSA-65 identifier
above. It makes no principal signature of the form above, and
[IDENT-1](compiled-row-runtime/22-identity-and-delegation.md) governs what it
signs:

- The context string is empty. The algorithm binds a signature to the key that
  made it, and a verifier derives the signer's identifier from that key.
- A signature is the 3,309 bytes alone. The signer's key travels beside it as a
  field or a byte string of its own, and no byte string holds a key followed by
  its signature.
- What is signed names the algorithm, wherever a client or a store meets the
  signature: the handshake messages, the session's signatures, and stored
  records. A binary statement there is signed as the `Sig_structure` of a
  `COSE_Sign1` (RFC 9052) whose protected header holds the ML-DSA-65 algorithm
  of RFC 9964. A JSON document is signed as the signing input of a JSON Web
  Signature (RFC 7515) whose protected header names `ML-DSA-65`. The handshake
  between two peers of a deployment is the exception: each peer signs its
  versioned transcript (`cf-row-peer/handshake/v5`) directly, and the frame
  magic carries the version of that layout.

A signature made in one form does not verify in the other, because the context
differs. `SigningKey.sign()`, `signCose()` and `verifySignature()` in
`base/identity/src/principal.ts`, and `base/identity/src/cose.ts`, implement
this form in TypeScript.

### The reserved namespace

No signer signs, and no verifier accepts a signature over, a message that begins
with the UTF-8 bytes `commonfabric/identity/`, in either form, and whether or
not a `Sig_structure` is around it. That prefix is reserved for
statements about identities themselves. No such statement is specified yet; how
a principal whose seed is lost or exposed hands its authority to a later key is
an open question.

## Where signatures travel

### UCAN delegations

A delegation carries the varsig v1 header `34 01 91 24 71`: the varsig prefix,
version 1, the code `mldsa-65-pub`, and the DAG-CBOR payload encoding. Varsig
names an algorithm by the multicodec code of its public key, and multicodec has
no code of its own for ML-DSA signatures, so this header names ML-DSA-65 by the
code of its public key. Pure ML-DSA signs the message itself, so no hash
follows. The envelope's signature is the principal signature of the issuer.

### First-party HTTP requests

A signed request carries `proof-kind: mldsa65` in its `CF-Request-Auth` header
and in the signed proof text, and the principal signature, unpadded base64url,
in `CF-Request-Proof`. That header is 7,015 characters, so every proxy on the
path must admit a request header line of at least 8 KiB. The pattern index
verifies requests of this kind.

### Everything else

Every other place a principal signature of this form travels carries it as
opaque bytes, and verifies it with the rules above. The compiled row runtime
signs everything else in its own form.

## Key files and stored keys

A key file holds one `COMMONFABRIC ML-DSA-65 SEED` PEM block: a 32-byte seed in
padded base64, in lines of 64 characters. A reader ignores whitespace around the
block and inside its body. It refuses a file holding anything else, a second
block or a block of any other label among it, rather than read part of it as an
identity. The `cf` command line keeps a seed as its 32 bytes or 64 hexadecimal
digits instead (`runtime/core/cf/src/keys.rs`).

The identity package carries an identity as its key pair `MLDSA65`. The key
pair's public key is the ML-DSA-65 key, and its private key is the seed, not ξ.
Whatever keeps a seed keeps it as bytes. A browser whose WebCrypto has ML-DSA-65
can hold a device's key without giving out its seed
([IDENT-10](compiled-row-runtime/22-identity-and-delegation.md#representing-a-principal)).

## Test vectors

[`hybrid-identity.json`](../../base/identity/test/vectors/hybrid-identity.json)
holds, as lowercase hexadecimal: for two identities, the seed, the
key-generation seed ξ and public key derived from it, the `did:peer:2` and
`did:peer:3` forms, a child seed and a named secret; principal signatures that
do and do not verify, all made deterministically, one of them over a message in
the reserved namespace; and the varsig header and HTTP proof kind.
`generate-hybrid-identity.ts` beside it writes the file again from fixed inputs.
`runtime/core/identity/tests/vectors/` holds a copy that the Rust tests check
against this one.
