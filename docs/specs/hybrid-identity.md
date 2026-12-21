# Post-quantum identities: ML-DSA-65 keys, identifiers, and signatures

The [identity package](../../base/identity/README.md) implements this format.
The [runtime](compiled-row-runtime/22-identity-and-delegation.md)
identifies a principal by the ML-DSA-65 identifier defined here and signs in a
form of its own, which
"[Signatures of the compiled row runtime](#signatures-of-the-compiled-row-runtime)"
sets beside the form of this document. The transition tool verifies frozen bindings
before mapping an Ed25519 principal to its ML-DSA-65 identifier.

This document specifies how a principal (a person, a space, a server, an agent)
is identified and how it signs with ML-DSA-65, and how a principal identified by
an Ed25519 key hands its authority to an ML-DSA-65 key while keeping its
identifier. Every implementation, in any language, is checked against the test
vectors in [`base/identity/test/vectors/`](../../base/identity/test/vectors/).

## Why

Until now every principal was one Ed25519 key, and its identifier was a
`did:key` holding that key. Advice published in December 2026 (NSA advisory
PP-26-4956) treats EdDSA as due for replacement, and several cryptographers read
it as saying the Curve25519 family is weakened. ML-DSA (FIPS 204) is not in
question, and the advisory asks for post-quantum algorithms where they are
available. From step 2 of the rollout, new keys are therefore ML-DSA-65 keys
alone, and no new Ed25519 key is made.

An ML-DSA-65 public key is 1,952 bytes. Putting it in the identifier would break
the length limits, file names, and record sizes that identifiers pass through,
so an identifier names a hash of the key instead, and whatever proves something
as that identifier carries the key beside the proof.

## Terms

- An *Ed25519 seed* is the 32-byte private key of an Ed25519 principal: a
  passkey's PRF output, the entropy of a BIP-39 phrase, or the bytes of an
  Ed25519 key file.
- An *ML-DSA-65 seed* is the 32 bytes of secret an ML-DSA-65 key derives from,
  which never crosses a network. It is not the key-generation seed ξ of FIPS
  204, which HKDF derives from it.
- An *ML-DSA-65 key* is the ML-DSA-65 public key a principal signs with, 1,952
  bytes.
- An *ML-DSA-65 identifier* is the `did:peer:3` that names an ML-DSA-65 key (see
  "Identifiers").
- An *ML-DSA-65 principal* is one whose identifier is an ML-DSA-65 identifier.
- An *Ed25519 principal* is one whose identifier is an Ed25519 `did:key`, the
  only kind of principal that existed before ML-DSA-65 keys. Its identifier
  stays its identifier: spaces it owns, delegations naming it, and labels naming
  it keep working.
- A *binding* is an Ed25519 principal's signed statement handing its authority
  to one ML-DSA-65 key.
- *Cut-over* is the moment a verifier stops accepting Ed25519 alone as
  authority. It happens when every client signs with ML-DSA-65 keys, not on a
  fixed date.

Bindings exist only to keep today's Ed25519 identifiers working. A later runtime
that breaks compatibility with this one can drop them, and with them every
Ed25519 principal.

## The signature algorithm

Every new signature is an ML-DSA-65 signature as FIPS 204 specifies it, in its
pure form, which signs the message itself rather than a digest of it:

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
  DID of the principal the signature is made as. An ML-DSA-65 key's signature
  made as one principal therefore does not verify as another principal bound to
  the same ML-DSA-65 key. A signature of the compiled row runtime has the empty
  context instead.

Ed25519 signatures stay in two places until cut-over: a bare signature by an
Ed25519 principal, and the binding statement an Ed25519 principal signs.

### The Ed25519 rule

RFC 8032 lets a verifier check either of two equations, and libraries differ in
which they check, so a signer holding a key could make a signature that one
verifier accepts and another refuses. Every Common Fabric verifier therefore
checks every Ed25519 signature, a bare one or a binding statement's, by one
rule, which is what ed25519-dalek's `verify_strict` checks:

1. The public key A and the commitment R, the signature's first 32 bytes, are
   each the canonical encoding of a point (the y coordinate below p, and no sign
   bit set on a zero x), and neither is one of the eight points of small order.
2. The scalar S, the signature's last 32 bytes read little-endian, is below the
   group order L.
3. `[S]B = R + [k]A`, where `k` is SHA-512 of R, A and the message, read
   little-endian, modulo L. This is the equation without the cofactor, which
   OpenSSL, BoringSSL and Go check. `@noble/curves` checks the equation with the
   cofactor, so a verifier built on it checks this equation itself
   (`base/identity/src/principals/ed25519-strict.ts`).

A verifier whose library checks the equation without the cofactor but not the
order of A and R adds that check by comparing their bytes with the canonical
encodings of the eight small-order points:

    0100000000000000000000000000000000000000000000000000000000000000
    c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a
    0000000000000000000000000000000000000000000000000000000000000080
    26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05
    ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f
    26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85
    0000000000000000000000000000000000000000000000000000000000000000
    c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa

The vectors hold a signature whose R is the identity point, which only the order
check refuses, and one whose R carries a torsion component, which only the
equation with the cofactor accepts.

## Deriving keys from a seed

An ML-DSA-65 key and everything else an identity derives come from its ML-DSA-65
seed with HKDF-SHA-256 (RFC 5869), an empty salt, and an output of 32 bytes.
Info strings are ASCII:

| Derived value                | Info string                            |
| ---------------------------- | -------------------------------------- |
| key-generation seed ξ        | `commonfabric/identity/mldsa65`        |
| child seed for the name N    | `commonfabric/identity/derive/` then N |
| named secret for the label L | `commonfabric/identity/secret/` then L |

A name or label is appended in UTF-8.

A child seed replaces deriving a child key from a hash of an Ed25519 signature,
and a named secret replaces deriving a symmetric key the same way: both need
only a seed, and neither depends on the signer being deterministic. Both derive
from the identity's ML-DSA-65 seed; an Ed25519 principal that holds no ML-DSA-65
seed yet derives named secrets from its Ed25519 seed until it does.

Deriving a child Ed25519 key as the SHA-256 hash of the parent's Ed25519
signature over a name stays available, under its own name, only to compute the
Ed25519 identifiers it gave before: legacy spaces' addresses and the replica
service's space identifiers. No production code signs with a key derived that
way, and no new identifier is made that way; only a test that reproduces how a
legacy space was created signs with one.

### Where an ML-DSA-65 seed comes from

An ML-DSA-65 seed is made on a device that uses it, and never crosses a network.
Its person may copy it by hand to another of their devices. In particular, the
ML-DSA-65 key an Ed25519 principal binds never derives from that principal's
Ed25519 seed. That seed, the 32 bytes of its Ed25519 private key, has crossed
networks protected only by classical key exchange: pairing sent it to new
devices, device links carried it in a URL, and key files reached servers over
SSH. Anyone who recorded that traffic and later breaks X25519 would learn it,
and with it any ML-DSA-65 key derived from it, and could sign the binding as
well.

Each Ed25519 principal therefore gets an ML-DSA-65 seed of its own, without
enrolling again:

- A passkey's person gets the passkey's PRF output for a second input, the UTF-8
  string `commonfabric/identity/mldsa65-seed`, which WebAuthn evaluates in the
  same assertion as the first.
- A key file's principal gets 32 fresh random bytes, kept as a second block of
  the same key file (see "Key files and stored keys").
- A recovery phrase's person gets 32 fresh random bytes, shown to them as a
  second 24-word phrase to keep with the first.

An ML-DSA-65 principal's seed is made the same ways.

Pairing hands a new device an Ed25519 key alone, and a client that pairs refuses
an answer holding an ML-DSA-65 seed. Pairing that gives the device a key of its
own, and a delegation to it, is to replace this.

## Identifiers

An ML-DSA-65 principal's identifier is the `did:peer:3` of the `did:peer:2`
whose one element is its ML-DSA-65 key, for authentication, as the [Peer DID
Method Specification](https://identity.foundation/peer-did-method-spec/) defines
methods 2 and 3:

    did:peer:2.Vz<base58btc(varint(0x1211) || K)>
    did:peer:3z<base58btc(0x12 || 0x20 || SHA-256(".Vz…"))>

where K is the ML-DSA-65 key, `0x1211` is the multicodec code `mldsa-65-pub`
(its varint is the two bytes `91 24`), and the hash is over the UTF-8 encoding
of the `did:peer:2` with its `did:peer:2` prefix removed, so starting at `.V`.
`0x12 0x20` makes the digest a SHA-256 multihash. Every ML-DSA-65 identifier is
57 characters long and matches `^did:peer:3zQm[1-9A-HJ-NP-Za-km-z]{44}$`; a
verifier also checks that the base58btc text decodes to the multihash and
encodes back to the same text. An Ed25519 identifier is the `did:key` it always
was: `^did:key:z6Mk[1-9A-HJ-NP-Za-km-z]{44}$`, 56 characters, naming a canonical
point outside the small-order subgroup.

Nothing resolves an ML-DSA-65 identifier, and nothing needs to: the `did:peer:2`
form is never sent, and every signature travels with the ML-DSA-65 key the
identifier names, from which a verifier recomputes the identifier. That recomputation
base58-encodes 1,954 bytes, and the usual encoder, which divides the whole
number by 58 once per digit, takes milliseconds to do it: more than the
ML-DSA-65 verification beside it. A verifier therefore uses an encoder whose
time does not grow with the square of the input, such as one that splits the
number by powers of 58^9 (`base/identity/src/principals/base58.ts`). An
identifier is a stable pseudonym, recognized wherever its principal acts; the
method's advice to use one identifier per relationship, against linking, does
not apply.

## Principal signatures

A principal signature is the bytes that prove a principal signed a payload P.
Its form depends on the principal, and its length tells the forms apart:

| Principal | Form                                              | Bytes |
| --------- | ------------------------------------------------- | ----- |
| ML-DSA-65 key   | K, then the ML-DSA-65 signature over P            | 5,261 |
| Ed25519   | the Ed25519 signature over P                      | 64    |
| Ed25519   | K, the ML-DSA-65 signature, the binding's Ed25519 | 5,325 |

Each ML-DSA-65 signature here has the principal's DID as its context.

A verifier checks every Ed25519 signature, a bare one included, by the Ed25519
rule.

A verifier accepts an ML-DSA-65 principal's signature when K's identifier is the
principal's and the ML-DSA-65 signature verifies.

A verifier accepts the 5,325-byte form for an Ed25519 principal L when the
ML-DSA-65 signature verifies under K, and the last 64 bytes are L's Ed25519
signature over the binding statement naming L and the identifier of K. Whether
that binding then counts is decided by the rules under "Bindings".

`base/identity/src/principals/principal-signature.ts` implements this, and
returns what a signature proves (`mldsa65`, `ed25519`, or `bound` with the
ML-DSA-65 key) for its caller to weigh.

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
differs. The runtime signs and verifies no statement that opens with
`commonfabric/identity/`, whether or not a `Sig_structure` is around it, so a
runtime key never signs a binding statement.

The runtime's identity crate still makes and verifies the principal signature of
this document, as `try_sign_hybrid` and `verify_hybrid_signature`, for a service
that verifies that form. The request to the pattern index is signed that way.

## Bindings

The binding statement in which the Ed25519 principal L hands its authority to
the ML-DSA-65 key whose identifier is S is the UTF-8 encoding of

    commonfabric/identity/binding\n<L>\n<S>

where `\n` is a line feed. L signs it with its Ed25519 key.

A binding travels inside every 5,325-byte principal signature, so a verifier
needs no separate registration step to learn one. A verifier that keeps state
records the first binding it accepts for each L: the ML-DSA-65 identifier, and
when it first saw the binding. Then:

- Before cut-over, a verifier accepts a binding it has not seen before, unless
  it already recorded a different binding for L (see "A second binding").
- After cut-over, a verifier accepts a binding only if it recorded that same
  binding before cut-over. A binding first seen after cut-over proves nothing,
  since by then anyone may be able to forge L's Ed25519 signature.
- After cut-over, a verifier accepts no 64-byte Ed25519 signature as authority,
  whether L bound an ML-DSA-65 key or not. A stored Ed25519 signature counts
  only where the verifier recorded verifying it before cut-over.

After cut-over, a 5,325-byte signature is valid only against a binding that the
verifier itself, or a verifier it defers to, recorded before cut-over. A
verifier that keeps no record of bindings therefore has two choices after
cut-over: pass the decision to a verifier that keeps one. Otherwise refuse
every bound signature. It never accepts a binding on first sight after cut-over.

To keep short the time in which someone able to forge Ed25519 could bind an L
first, every verifier that keeps state records bindings before any client signs
in the bound form, and every client signs in the bound form from the day it
takes step 2 of the rollout, so that each of its principals' bindings reaches
every such verifier it talks to as early as possible.

### Which record decides

Before cut-over, Ed25519 is taken to be unforgeable, and every Ed25519 principal
that will ever bind does so before cut-over. A binding recorded before cut-over
therefore comes from L's owner, and two different bindings for L mean that L's
own clients made two ML-DSA-65 keys, by intent or by accident.

The record that decides is the one kept by the memory service holding L's Home
space, the space whose DID is L. A service principal's deciding record is named
with the service. Every other verifier that keeps records defers to the deciding
record, or copies from it, before cut-over.

Only a holder of L's original root secret makes an ML-DSA-65 key for L and binds
it: the passkey, the recovery phrase, or the original key file. A device that
received a copy of L's root key through pairing never binds; it pairs again, for
a key of its own and a delegation from L. Before a client makes an ML-DSA-65 key
for L, it asks the deciding record whether L is bound, and if L is, it obtains
that ML-DSA-65 key (from its passkey, phrase or key file) instead of making
another.

A phrase's or key file's ML-DSA-65 seed is made once, on one device, and copied
to another only by hand. No protocol sends one: ML-DSA-65 signs, and cannot
establish the shared secret that would encrypt it.

### A second binding

A verifier that already recorded a binding for L refuses a different one, and
its refusal names the ML-DSA-65 identifier it recorded, so that the client can
obtain that ML-DSA-65 key or pair again. It logs the refusal. Nothing else
changes: L's recorded binding keeps counting.

### Replacing a binding

Before cut-over, L's owner may replace L's binding, when an ML-DSA-65 seed is
lost or was made by mistake. L signs, with its Ed25519 key, the replacement
statement: the UTF-8 encoding of

    commonfabric/identity/binding-replacement\n<L>\n<old S>\n<new S>

naming the ML-DSA-65 key it replaces and the one that replaces it, and sends it
to the deciding record. The deciding record accepts it only if the old ML-DSA-65
key is the one it holds for L, so two replacements made at once cannot overwrite
each other unnoticed. Nothing replaces a binding automatically. The binding in
force at cut-over is final, and a signature a verifier recorded verifying under
an ML-DSA-65 key since replaced stays recorded.

The deciding record also refuses a binding or a replacement whose new ML-DSA-65
key was ever bound to L before. L's ML-DSA-65 keys therefore never recur, so the
old ML-DSA-65 key a replacement statement names is current at most once, and a
statement sent again later is refused. An owner who wants to leave an ML-DSA-65
key makes a new one rather than returning to an earlier one.

No message a Common Fabric component signs may begin with
`commonfabric/identity/` unless it is one of these statements.

### A principal that never binds

An Ed25519 principal with no binding recorded before cut-over cannot act after
it; its person starts again as an ML-DSA-65 principal.

Handing L's authority to a later ML-DSA-65 key, once L is bound, is a statement
signed by the bound ML-DSA-65 key. Its format is not yet specified.

## Rollout

Every repository moves in the same three steps, and none takes a step before
every verifier on its path has taken the one before:

1. Verifiers accept ML-DSA-65 identifiers and all three forms of principal
   signature. Signers change nothing.
2. Before any client takes this step, every verifier that keeps state records
   the bindings it accepts, defers to the deciding record as "Which record
   decides" says, and accepts replacement statements. Then every Ed25519
   principal gets an ML-DSA-65 seed as "Where an ML-DSA-65 seed comes from"
   says, and signers sign with ML-DSA-65 keys: an Ed25519 principal in the bound
   form, and an ML-DSA-65 principal as itself. New principals and new spaces are
   ML-DSA-65 principals.
3. Cut-over: verifiers stop accepting bare Ed25519 signatures, and accept a
   binding only if they recorded it before cut-over.

In labs, `DEFAULT_ED25519_PRINCIPAL_SIGNING` in `base/identity/src/identity.ts`
is what step 2 changes for signing, and `VerificationPolicy` is what step 3
changes for verifying.

## Where signatures travel

### UCAN delegations

A delegation whose issuer signs with an ML-DSA-65 key carries the varsig v1
header `34 01 91 24 71`: the varsig prefix, version 1, the code `mldsa-65-pub`,
and the DAG-CBOR payload encoding. Varsig names EdDSA by the code of an Ed25519
public key, and multicodec has no code of its own for ML-DSA signatures, so this
header names ML-DSA-65 by the code of its public key the same way. Pure ML-DSA
signs the message itself, so no hash follows. The envelope's signature is the
principal signature of the issuer. A delegation signed by an Ed25519 key alone
keeps the header `34 01 ed 01 ed 01 13 71` and its 64-byte signature.

### First-party HTTP requests

A request signed with an ML-DSA-65 key carries `proof-kind: mldsa65` in its
`CF-Request-Auth` header and in the signed proof text, and the principal
signature, unpadded base64url, in `CF-Request-Proof`. That header is 7,015
characters for an ML-DSA-65 principal and 7,100 for a bound Ed25519 principal,
so every proxy on the path must admit a request header line of at least 8 KiB.
The value `ed25519` keeps its meaning.

### Routed memory records (Mode A)

A routed record is its payload followed by the signer's principal signature,
with no length field: the signer's identifier, which the verifier knows before
it checks the record, fixes the signature's length.

- An ML-DSA-65 signer's signature is the last 5,261 bytes.
- An Ed25519 signer's signature is the last 5,325 bytes when the record is
  longer than 4,096 bytes, and the last 64 bytes otherwise. A record with a
  64-byte signature is at most 4,096 bytes and one with a 5,325-byte signature
  is longer, so the rule has one reading.

A record is at most 8,192 bytes, so a payload signed in the bound form is at
most 2,867 bytes and one signed by an ML-DSA-65 key at most 2,931. A statement's
limit of 1,024 bytes applies to its payload alone. A control frame, and a link
WebSocket message, may be up to 32,768 bytes, enough for a forwarded proof of
three signed records behind their 16-bit lengths.

### Everything else

Every other place a signature travels, a memory session's invocation and the
owner's release of a value among them, carries the principal signature as opaque
bytes of whatever length it has, and verifies it with the rules above.

## What is signed

A principal signs what opens an exchange or outlasts one: a memory connection's
authentication (`connection.auth`) or a session's opening, a delegation, a
statement such as an owner's release of a value by intent, a first-party HTTP
request, and a routed record. It never signs an individual commit: a server
attributes each commit to the session that wrote it, and that session's opening,
or the authentication of the connection it was opened on, is what was signed.
Verifiable history, when it comes, will come from signed checkpoints over many
commits, not from a signature on each.

## Key files and stored keys

A key file holds one or two PEM blocks:

- A `PRIVATE KEY` block is an Ed25519 PKCS#8 key, as `cf id new` writes and as
  servers load from their environment. Its 32 private-key bytes are the Ed25519
  seed of an Ed25519 principal, which keeps its meaning.
- A `COMMONFABRIC ML-DSA-65 SEED` block holds a 32-byte ML-DSA-65 seed in padded
  base64. Alone, it is an ML-DSA-65 principal's seed. After a `PRIVATE KEY`
  block, it is the seed of the ML-DSA-65 key that Ed25519 principal binds.

A reader refuses a file holding two blocks of one label, or any PEM block it
cannot read, rather than read the rest as another identity. An older reader that
takes the first block alone still reads an Ed25519 principal's file as that
principal. Giving an existing Ed25519 key file its ML-DSA-65 seed is appending a
block of 32 fresh random bytes, made where the file is used.

A reader also accepts a body preceded by the multibase prefix `M`, which some
existing Ed25519 key files carry; a writer never adds it.

In labs, an identity travels to a worker, and is kept in a browser's IndexedDB,
as its key pair. An ML-DSA-65 principal has the key pair `MLDSA65`, whose
private key is its ML-DSA-65 seed. An Ed25519 principal that binds an ML-DSA-65
key has the key pair `Ed25519+MLDSA65`, whose private key is its Ed25519 seed
followed by its ML-DSA-65 seed, so a worker can sign in the bound form and
derive named secrets. A browser therefore keeps both seeds as bytes, since
ML-DSA has no non-extractable WebCrypto form; an Ed25519 principal that binds no
ML-DSA-65 key keeps its non-extractable WebCrypto key where it has one.

## Test vectors

[`hybrid-identity.json`](../../base/identity/test/vectors/hybrid-identity.json)
holds, as lowercase hexadecimal: for two identities, the ML-DSA-65 seed, the
key-generation seed ξ and public key derived from it, the `did:peer:2` and
`did:peer:3` forms, a child seed and a named secret, and an Ed25519 seed and its
`did:key`; a binding statement and a binding replacement statement, each with
its signature; principal signatures that do and do not verify, each with what it
proves, all made deterministically; and the varsig header and HTTP proof kind.
`generate-hybrid-identity.ts` beside it writes the file again from fixed inputs.
Go's `crypto/mldsa` reproduces every key and signature in it.
