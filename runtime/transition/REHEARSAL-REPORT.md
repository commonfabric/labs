# Offline Topics rehearsal

On December 13, 2026 the transition tool scanned the full November 28 Topics
board and submitted real filings and replies to an ephemeral signed
`commonfabric-row-server` on loopback. The source was the SQLite checkpoint in
`topics-board-20261128T0418Z`. No product deployment opened.

## Source

The checkpoint contained 9,157,214,208 bytes. Its SHA-256 was
`1f2ee4efd1e36f771b8b8d0243b626b15d34dcab6f92bc71e4785e6784d6187c`. The archive,
temporary input and inner SQLite copy had the same digest. SQLite opened only
the private copy with `mode=ro&immutable=1`.

| Inventory                                     |     Count |
| --------------------------------------------- | --------: |
| Current scoped heads                          |   862,477 |
| Distinct IDs                                  |   676,844 |
| Revisions                                     | 1,224,644 |
| Historical revisions excluded                 |   362,167 |
| Session heads excluded                        |   184,249 |
| Heads without a carry map                     |   659,037 |
| Result views used to locate durable arguments |     3,774 |
| Topic arguments                               |     3,774 |
| Linked comments                               |    11,643 |
| Inline comments                               |         0 |
| Mapped documents with unsupported labels      |         0 |

The matching result has pattern identity
`SISv4ZO87DQGl1RQRKhWIlGnlmErbiMg1Edf4Aib810` and canonical schema hash
`fid1:7nQS62niQR82GCsiwyiACOEWWIxSR0HcZcL8MUxqmkE`. Its argument holds the Topic
and an ordered list of whole-document comment references. The result itself
stays behind. None of the selected durable documents had a CFC envelope. Q24
therefore assigns each to space access.

## Membership and isolation

The archived ACL names five owners and grants WRITE to everyone. The board
checkpoint alone provides no verified deciding Home bindings for the owners. The
ordinary cutover path would skip this space without a carried owner. This run
establishes data compatibility under test membership only.

The [runner](rehearsal.ts) copied the selected current documents through the
Fabric codec into a separate scratch board. A generated owner and reader had
signed bindings in temporary Home databases. The test callback checked and
approved only the two test roles, their temporary counterparts and directory
readers. No archived principal received a grant. The CLI requires interactive
confirmation.

The tool created the board and the separate carried-spaces directory through
signed genesis requests. It saved the bundled Topics application and called its
ordinary verbs. Each of the three instances in the same social space holds
complete discussions. Their source groups contained 1,311, 1,231 and 1,232
Topics and 4,088, 4,096 and 3,459 replies respectively. The evaluator
materializes at most 4,096 rows per unwindowed result before applying CRAB
pagination. A single instance could commit the board but refused the comment
view for both authorized readers.

## Results

The unbounded rehearsal completed in 366.47 seconds, including hashing, scratch
preparation, a cached release build, signed writes and verification.

| Kind     | Selected | Committed | Space-governed | Explicit | Skipped | Refused |
| -------- | -------: | --------: | -------------: | -------: | ------: | ------: |
| Topics   |    3,774 |     3,774 |          3,774 |        0 |       0 |       0 |
| Comments |   11,643 |    11,636 |         11,636 |        0 |       7 |       0 |

Five replies were retracted. Two lacked a compatible author name. No selected
document was dropped for a missing map or an absent label. The 659,037 heads
without a map belong to the wider scan.

| Verification session |            Matches | Differences | Unchecked |
| -------------------- | -----------------: | ----------: | --------: |
| Temporary owner      |      61,640 fields |           0 |         0 |
| Temporary reader     |      61,640 fields |           0 |         0 |
| Outsider             | 15,410 hidden rows |           0 |         0 |

The two authorized sessions compared three projected fields and the issuer for
each row. Checks included reconstructed long bodies and minted parent
references. The board received four grants, including two temporary roles. The
tool revoked both temporary roles and left the board. The directory received two
reader grants and retained the transition owner.

The runner removed the scratch deployment and databases. A recursive comparison
of archive paths, file sizes, modification times and change times found no
changes and no SQLite sidecars. This run covers the bundled row applications and
generated membership. Production Home decisions and the full product UI bundles
remain unverified.
