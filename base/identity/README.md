# common-identity

This package is the TypeScript implementation of Common Fabric identities: the
ML-DSA-65 keys a principal signs with, the identifiers that name them, the
principal signatures made and checked as those identifiers, key files, and UCAN
delegations between principals.

> [!CAUTION]
> This software contains unaudited cryptography.

## How it works

Every identity is an ML-DSA-65 principal whose key derives from a 32-byte seed,
named by the `did:peer:3` of the ML-DSA-65 key its seed derives.
[`docs/specs/hybrid-identity.md`](../../docs/specs/hybrid-identity.md) specifies
the identifiers, the signature format, the key files, and the test vectors in
[`test/vectors/`](test/vectors/). `runtime/core/identity/` is the Rust
implementation, and it reads the same vectors.

The package has these entry points:

- `@commonfabric/identity/principal` holds key derivation, identifiers,
  `SigningKey`, and the functions that verify both signature forms. It needs no
  data model, and the runtime's client signs and verifies with it.
- `@commonfabric/identity/cose` holds the `COSE_Sign1` forms the runtime signs
  statements in.
- `@commonfabric/identity/peer` holds the identifier format alone, without key
  material.
- `@commonfabric/identity/did` holds the DID vocabulary the whole repository
  shares.
- `@commonfabric/identity/dag-cbor` holds the deterministic DAG-CBOR subset that
  UCAN delegations are encoded in.
- `@commonfabric/identity` holds `Identity`, a principal that carries its key
  pair as a `FabricKeyPair` and reads and writes key files, and the functions
  that issue and verify UCAN delegations.

## Key derivation

Keys, child identities, and named secrets derive from the seed with HKDF-SHA-256
under fixed info strings, listed in the specification. No signing key is derived
from a signature.

## Usage

```js
import { Identity } from "@commonfabric/identity";

const identity = Identity.fromKeyFile(await Deno.readFile("identity.key"));
const payload = new TextEncoder().encode("payload");
const { ok: signature } = await identity.sign(payload);
identity.verifier.verify({ payload, signature });
```
