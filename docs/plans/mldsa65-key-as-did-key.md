# A signer's ML-DSA-65 key travels as a `did:key`

## Why

The compiled row runtime
([pull request 10529](https://github.com/commonfabric/labs/pull/10529)) names
every principal and every space by the identifier of an ML-DSA-65 key, a
`did:peer:3` that holds a hash of the key. It sends the key itself inside every
signature: a principal signature is the 1,952-byte key followed by the ML-DSA-65
signature, as [`hybrid-identity.md`](../specs/hybrid-identity.md) and that
runtime's identity module (IDENT-1) say. A signature field then holds a key and
a signature, and a signer sends its key again to a verifier that already holds
it.

This plan sends the key as a key. A statement whose verifier does not yet hold
the signer's key names the signer by the key's `did:key`, and every signature is
the ML-DSA-65 signature alone. Every other mention of a principal or a space
stays its identifier.

## Status

Not started.

The plan covers the compiled row runtime alone. Today's runtime signs with
Ed25519 keys until it is removed, and no identity or data is carried from it, so
the signatures it sends (UCAN delegations, signed HTTP requests, routed memory
records) keep their form and go with it.

The form changes without a reader for both forms while this work lands before
the switch to the new runtime (M12.3 of its plan). After the switch, statements
in the earlier form are stored, and a profile's control statement can never be
signed again, because the profile's key is discarded once it has signed
(IDENT-11). A deployment made before this work lands is made again.

The code and the specification modules this plan names by path, other than
`base/identity` and `hybrid-identity.md`, are on the branch `compiled-row/v2`
until pull request 10529 merges. The work goes to that branch, or to `main` once
it has merged.

## The rule

- A principal's identifier, and a space's, is what `hybrid-identity.md` says it
  is: the `did:peer:3` of its ML-DSA-65 key, 57 characters. "Open" has the one
  proposal to change it.
- The `did:key` of an ML-DSA-65 key K is the form the
  [`did:key` draft](https://w3c-ccg.github.io/did-key-spec/) gives that key:

      did:key:u<base64url(0x91 0x24 || K)>

  The base64url is unpadded, and `91 24` is the varint of the multicodec code
  `0x1211`. The text has 2,615 characters and starts with `did:key:ukS`.
- A reader decodes a `did:key` once. It refuses one with another prefix, length
  or tag, and one whose text is not the base64url encoding of the bytes it
  decodes to, which includes a last character with unused bits set. A key then
  has one `did:key`.
- A reader derives the identifier from the decoded key, as `hybrid-identity.md`
  says. Hashing the `did:key`'s own text gives a different value, because the
  identifier is a hash of the key's base58btc text.
- A `did:key` names a key that signs. It names no principal and no space. An
  address, a label, a member entry, a delegation's delegate and scope, a space's
  first owner, a configuration, and a record of who acted each hold an
  identifier, and a reader refuses a `did:key` there. A reader that compares a
  signer with one of these compares the identifier of the signer's key.
- A signature is the ML-DSA-65 signature, 3,309 bytes. Its context stays the
  identifier of the key that made it. FIPS 204 limits a context to 255 bytes,
  which a `did:key` exceeds.
- A statement names its signer by `did:key` when its verifier may not hold the
  key, and always when it is stored or passed on to another verifier. Where the
  signed bytes name the signer, they hold the `did:key` as it is sent.
- A verifier that holds a signer's key from an earlier message of the same
  session or connection verifies later signatures with that key, and those
  messages carry the signature alone.

## Where it stands

Every carrier below except `challenge` holds a 5,261-byte principal signature.
The third column is how the key reaches the verifier under this plan.

| Carrier                                                               | How it names its signer                                                    | Under this plan                                                           |
| --------------------------------------------------------------------- | -------------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| The server description (CONN-3)                                       | `identity`, an identifier                                                  | `identity` is the `did:key`                                               |
| `challenge`                                                           | The server's identity, an identifier; not signed                           | The identity is the `did:key`                                             |
| `open` (CONN-8)                                                       | `signing_key`, an identifier                                               | `signing_key` is the `did:key`                                            |
| `welcome`                                                             | The client holds the server's identity                                     | Signature alone, verified with the key from `challenge`                   |
| `renew`                                                               | The session holds the signer                                               | Signature alone                                                           |
| Evidence of a gesture (CLIENT-65, SPACE-25)                           | The session holds the signer                                               | Signature alone                                                           |
| A delegation, a `reads-for` delegation, a control statement (IDENT-5) | The issuer, an identifier                                                  | The issuer is the `did:key`                                               |
| A revocation (IDENT-18)                                               | The issuer. A device that represents the issuer may sign, and is not named | The statement gains its signer's `did:key` beside the issuer              |
| A space's genesis (SPACE-2)                                           | The space, as a digest                                                     | The statement gains its signer's `did:key`, whose identifier is the space |
| A release statement, and the three like it (FOLLOW-3, FOLLOW-6)       | The publisher and a chain. The chain's last delegate signs                 | The statement gains its signer's `did:key` beside the publisher           |
| An upgrade record                                                     | The server, an identifier                                                  | The statement gains its signer's `did:key` beside the server              |
| A plan endorsement, its revocation, and a succession claim (LABEL-97) | The issuer or the signer, as a digest                                      | The statement gains its signer's `did:key`                                |
| The handshake between two servers                                     | Each server's configuration holds the other's identifier                   | Each side's first frame carries its `did:key`                             |
| A lease, a fence confirmation, a spend receipt between servers        | The authority's identifier, which the reader holds                         | Signature alone where the handshake gave the key, otherwise a `did:key`   |
| A viewer's proof that a server passes on, and an operator's command   | The viewer or the operator, as a digest                                    | The proof gains its signer's `did:key`                                    |

- **The libraries.** `runtime/core/identity` in Rust, and
  `runtime/row-client/src/identity/principal.ts` and `base/identity` in
  TypeScript, each make and verify the 5,261-byte form. Each verification
  derives the identifier from the key again.
- **Fixed lengths.** `PRINCIPAL_SIGNATURE_LEN` in `runtime/core/identity`,
  `PROOF_BYTES` in `runtime/core/protocol/src/session.rs`, `SuccessionSignature`
  in `runtime/core/ir/src/plan/mod.rs`, and `PRINCIPAL_SIGNATURE_LENGTH`,
  `proofBytes` and `proofLength` in `runtime/row-client/src` each state 5,261
  bytes. Fields that name a signer are read as exactly 57 bytes or as a 32-byte
  digest.
- **Sizes.** A signer's `did:key` and signature are 5,924 bytes, 606 more than
  an identifier and a principal signature. An `open` with four delegations holds
  five of them, 29,620 bytes. The rule that sets
  `MIN_FOUR_DELEGATION_OPEN_BYTES` gives 65,536 bytes for either form. A `renew`
  and a gesture's evidence are each 1,952 bytes smaller.
- **Test vectors.** `hybrid-identity.json`, `delegations.json`, `reads-for.json`
  and `releases.json` hold signatures in the 5,261-byte form.

## The steps

Steps 2 to 5 land together, or one after another on a branch no deployment runs,
so no deployment holds statements in two forms.

1. **The specifications.** `hybrid-identity.md` gains the `did:key` of an
   ML-DSA-65 key, and its "Principal signatures" makes an ML-DSA-65 signature
   the signature alone. In the new runtime's modules, IDENT-1, IDENT-5, CONN-3,
   CONN-8, CONN-9, SPACE-2 and FOLLOW-3 say which field carries the `did:key`,
   and the modules of the other carriers above follow. Section 4.9.5 of the
   Contextual Flow Control specification, which
   [specs pull request 129](https://github.com/commonfabric/specs/pull/129)
   proposes, says that a `did:key` names nothing and that a principal is
   established by its key followed by a signature. It says instead that a
   principal is established by its key and a signature under that key, however
   the two are sent. That a `did:key` names no principal stays. That change goes
   through the specification first, as
   [`cfc-spec-correspondence.md`](../development/cfc-spec-correspondence.md)
   says.
2. **The libraries.** The `did:key` of a key, the key a `did:key` decodes to,
   the identifier of a key, and verification of a 3,309-byte signature with a
   key already decoded, in `runtime/core/identity` and in `base/identity`. A
   signing key and an identifier are separate types with separate parsers.
   `base/identity` is to be the one TypeScript library (IDENT-1), so this step
   follows the removal of the row client's copy, or is made in both. The vectors
   gain, for each key, its `did:key` and bare signatures, and cases that are
   refused: a wrong tag, a wrong length, padding, unused bits set, another
   alphabet, a key that is not the named signer's, and a `did:key` where an
   identifier belongs.
3. **Sessions and `create`.** The server description, `challenge`, `open`,
   `welcome`, `renew`, evidence of a gesture, and the genesis a `create`
   carries. The server verifies a genesis when it handles the `create`, and
   keeps its facts and a hash of them but not its signature, so no later reader
   needs the key. A client compares the identifier of the server's key with the
   deployment it expects before it signs `open`. A session keeps its signer's
   key for as long as it is open.
4. **Statements that are stored.** Delegations, revocations, release statements,
   upgrade records, endorsements and successions. A chain holds when the
   identifier of each link's issuer is the delegate of the link before, and the
   identifier of the session's signing key is the last delegate. A signer that a
   statement names beside its issuer or publisher is accepted only as the chain
   allows.
5. **Between servers.** The handshake, leases, fences, spend receipts, and the
   proofs a server passes on for a viewer.
6. **The key leaves the signature.** The 5,261-byte form and the fixed lengths
   above are removed. In `hybrid-identity.md` and `base/identity` this goes with
   the removal of Ed25519 principals, which rewrites the same sections at the
   cutover.
7. **Other repositories.** cfs, the Weaver and pattern-index verify ML-DSA-65
   signatures against `hybrid-identity.md` and its vectors, and change with
   them. cfs and the Weaver start empty at the switch. pattern-index keeps what
   it holds, so it takes the new form before it stores an ML-DSA-65 signature.

## Open

- **The identifier's form.**
  [Pull request 10594](https://github.com/commonfabric/labs/pull/10594) proposes
  `did:cf:1z<base58btc(SHA-256(K))>` in place of the `did:peer:3`, with an empty
  signature context. It leaves how a signer's key travels as it is here. It
  would spare a verifier the base58btc encoding of a whole key, which takes
  about 0.17 ms in TypeScript (the baseline measured in
  [pull request 10593](https://github.com/commonfabric/labs/pull/10593)) and
  which this plan limits to once for each `did:key` a verifier decodes. It would
  change every identifier: the grammar of an address (ADDR-2), the fixed 57-byte
  fields, section 4.9.5 of the Contextual Flow Control specification, and the
  checks cfs, the Weaver and pattern-index make. With an empty context, each
  protocol has to tell its statements apart by what it signs, and the context no
  longer names the principal a signature is made as (T-IDENT-13). If it is
  adopted, it lands with step 2, since both change the same bytes and the same
  vectors.
- **The key's form in binary records.** The new runtime's messages and
  statements are binary. The 1,952 key bytes in a fixed field would be 663 bytes
  shorter than the `did:key`'s text, and would need no base64url decoder. The
  text gives one form for JSON and binary carriers.
- **Where a key is stored.** A stored statement repeats its signer's key. A
  store with many statements by one signer could keep the key once and the
  identifier in each statement.
- **Requests signed outside a session.** The new runtime has none: a request
  outside the socket carries the session's token (CONN-13). cfs and the Weaver
  sign requests to cfs. Whether those name their signer in this form is decided
  in those repositories.
