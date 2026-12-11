# Compiled row runtime reference machine

The [server targets](../specs/compiled-row-runtime/01-targets-and-measurement.md#server-targets)
budget roughly 1 ms for a sync that reaches stable media. The owner selects one
host after measuring both the sync call and the SQLite commit path on its
benchmark volume.

| Candidate | Configuration | Use |
| --- | --- | --- |
| Dedicated Linux server | Direct-attached Micron 7450 PRO NVMe with power-loss protection. Use a local ext4 or XFS filesystem with barriers enabled. Record the drive model and firmware, kernel, mount options, and any controller cache. | First candidate for the durable target. |
| Apple M5 Max developer Mac | Internal SSD and APFS on external power. Record the macOS build, volume, and system load. | Local development and a second hardware measurement. |

The candidate drive's specification describes its power-loss protection.
[Micron 7450 technical product specification](https://www.micron.com/content/dam/micron/global/public/documents/products/technical-marketing-brief/7450-nvme-ssd-tech-prod-spec.pdf)

## Measure the sync call

Use [the sync probe](../../runtime/runner/bench/server-controls/sync-check.ts) on
each candidate. The probe writes a fresh 4 KiB record before each timed call and
checks all records after reopening the file. It reports the machine, sample
count, syscall latency, and number of returned sync calls as JSON. Point it at
the same filesystem that will hold the benchmark databases.

```sh
CF_SYNC_CHECK_DIR=/path/to/benchmark-volume deno run -A \
  runtime/runner/bench/server-controls/sync-check.ts --samples=300
```

- On macOS the probe calls `fcntl(fd, F_FULLFSYNC)`. For SQLite, enable
  `PRAGMA synchronous=FULL` and `PRAGMA fullfsync=ON` on each writer connection.
  `F_FULLFSYNC` requests a device-cache flush after the filesystem sync.
  [Darwin fcntl(2)](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fcntl.2.html)
- On Linux the probe uses `fdatasync` for the pre-existing test file. Use
  `fsync` when the protocol requires flushing file metadata, and sync the
  containing directory when publishing a newly created or renamed file.
  For SQLite, inspect its VFS calls on the actual filesystem in WAL mode
  with `synchronous=FULL`.
  [Linux fsync(2)](https://man7.org/linux/man-pages/man2/fsync.2.html)

Run when the machine is otherwise idle. Keep the probe JSON beside the SQLite
commit benchmark output for owner review. An ordinary Memory v2 commit uses
`synchronous=NORMAL` in WAL mode. The probe measures the hardware's sync path
independently of the runtime's commit posture.

## Verify stable-media behavior

For T-TGT-5, capture the flush from the database's write path through the
device. On Linux, trace the candidate SQLite workload's `fsync` and
`fdatasync`, and capture the matching block flush or force-unit-access
requests and their completions on the NVMe namespace. Record the mapping from
the mounted volume to that namespace and confirm the device's cache and
power-loss protection configuration. Correlate each successful SQLite
durability boundary with the device trace. For macOS this requires a
device-level trace of `F_FULLFSYNC` or the dedicated power-loss test below.

On a disposable hardware fixture, a power-loss test can verify recovery
directly. Start with an existing SQLite database on the target volume. Write
uniquely numbered, checksummed transactions using the benchmark's sync
configuration. An independently powered controller records each acknowledged
sequence and cuts the fixture's storage power during the following commit.
After recovery, run SQLite's integrity check and verify every acknowledged
transaction and checksum. Repeat at multiple cut points and retain the
controller log and recovered state. Use a fixture dedicated to the test.

The local probe checks syscall success and readback and emits
`powerLossVerified: false`. The device trace or recovery evidence and the
owner's hardware selection complete the reference-machine check.
