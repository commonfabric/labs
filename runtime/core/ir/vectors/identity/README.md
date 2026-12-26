# Compiled-row identities

DATA-17 through DATA-22 define the cause categories and the boundary for space
secrets. The HMAC-SHA-256 recipe uses a 32-byte space secret. The text form of
every identity is `cfrow1:` followed by exactly 64 lowercase hexadecimal digits.
Parsing recognizes the form only. A caller still has to resolve the identity
under the viewer's authority to obtain a reference.

The HMAC message starts with the ASCII bytes `cf-row-identity/v1` and one NUL,
and the identity is its full 32-byte result.

A row, instance, captured verb handle, or occurrence that a handler creates uses
version 2. Its message starts with `cf-row-identity/v2` and one NUL. Then comes
the time of the event in whole seconds, as an unsigned 40-bit big-endian
integer, and then the cause. A time before 1970 counts as zero, and a time past
the largest 40-bit integer as that integer. The identity is those five bytes of
time, followed by the first 27 bytes of the HMAC result.

Each cause starts with a discriminant byte.

| Byte | Cause                   | Fields in order                       |
| ---- | ----------------------- | ------------------------------------- |
| 0    | Row, instance or handle | Ingress, site, ordinal at that site   |
| 1    | State row               | Owner identity, site, partition       |
| 2    | Occurrence              | Collection identity, ingress, ordinal |
| 3    | Derived element         | Site, derivation                      |

Identities and site IDs are fixed 32-byte fields. Ingress and ordinal are
unsigned 64-bit big-endian integers. Space, user, and session partition tags are
0, 1, and 2. User and session tags are followed by the partition key as an
unsigned 64-bit big-endian code-unit count and those UTF-16 code units in
big-endian order.

Derivation tags are 0 for input identity, 1 for a join's left and optional right
identity, 2 for a group key, 3 for a distinct key, and 4 for an input identity
followed by its sub-key. In a join, a byte of 0 records no right match and a
byte of 1 precedes the right identity.

Key tags 0 through 6 encode absence, Boolean, signed integer, binary64, string,
identity, and tuple. A Boolean is one byte with value 0 or 1. An integer is
signed 64-bit big-endian. Binary64 uses big-endian bits, canonicalizes all NaNs
to `7ff8000000000000`, and gives both zeros the positive-zero encoding to match
the total order in CORE-91. A string uses the partition-key encoding. A tuple
uses an unsigned 64-bit big-endian element count followed by each tagged
element. Tag 7 is a decimal, encoded as its signed 64-bit coefficient and
unsigned 32-bit scale, both big-endian. Trailing decimal zeros are removed while
the scale is positive. Zero has scale zero. Tag 8 is a principal in the
partition-key encoding. Tag 9 is bytes, with a 64-bit big-endian byte count
followed by the bytes. Tags 10 and 11 are time and date respectively, each a
signed 64-bit big-endian integer. Absence (tag 0) is the only empty stored key
and has an empty payload. Repeated absence at the same group site yields the
same identity. Tag 12 is reserved.

Applications use the Created cause with their own permanent site. Per-row and
nested state use the State cause with the opaque identity of the owner. Tuple
keys may nest. Each level has its own count.

The vector files record one synthetic key, exact input messages and expected
identifiers calculated independently using Python's HMAC implementation.
`v1.json` covers version 1 and `event.json` covers version 2. Rust checks those
bytes and digests in the native and WebAssembly builds. Runtime provisioning of
space secrets, durable ingress assignment, and allocation ordinals are separate
from this codec.
