# Compiled row runtime reference machine

The owner selected this Apple M5 Max MacBook Pro as the reference machine for
the [server targets](../specs/compiled-row-runtime/01-targets-and-measurement.md#server-targets).

| Component | Configuration |
| --- | --- |
| MacBook Pro | Mac17,11, model Z1V3001C1LL/A |
| CPU and memory | Apple M5 Max, 18 cores (6 Super and 12 Performance), 128 GiB |
| Operating system | macOS 27.2.1 (26B8132), Darwin 27.2.0, arm64 |
| Internal SSD | 2 TB Apple SSD AP2048Z, firmware 241.40.4 |
| Benchmark volume | APFS Data, mounted at `/System/Volumes/Data` (`disk3s5` at measurement), APFS physical store `disk0s2` |

## Sync probe

On December 11, 2026, the [sync probe](../../runtime/runner/bench/server-controls/sync-check.ts)
recorded 300 successful `fcntl(fd, F_FULLFSYNC)` calls. The median was
**3.786 ms** and the p95 was **4.101 ms**. The probe ran on AC power with Deno
2.9.8 and system load averages of 17.89, 24.58, and 41.10. The measured median
is above the server budget of roughly 1 ms for a sync.

Run the probe from the repository root. Point it at a writable directory on
the APFS Data volume that will hold the benchmark databases.

```sh
CF_SYNC_CHECK_DIR="$PWD" deno run -A \
  runtime/runner/bench/server-controls/sync-check.ts --samples=300
```

The probe writes a fresh 4 KiB record with a sequence number before each timed
call. It checks the syscall return value, closes and reopens the file, then
checks its length and every sequence number. Darwin documents `F_FULLFSYNC`
as requesting a device-cache flush after the filesystem sync.
[Darwin fcntl(2)](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/fcntl.2.html)

## Stable-media verification

T-TGT-5 remains open for the SQLite write path. The successful syscall
returns and readback establish the probe's behavior on APFS. Reopening may
read through the OS cache. The probe records `powerLossVerified: false`.

For the SQLite durability benchmark, use WAL with `PRAGMA synchronous=FULL`
and `PRAGMA fullfsync=ON` on each writer connection. Ordinary Memory v2
commits use WAL with `synchronous=NORMAL`. To close T-TGT-5 with a device
trace, record each SQLite durability boundary on the benchmark volume,
identify the backing device, and correlate the successful
`F_FULLFSYNC` returns with flush requests and completions at the device.

Power-loss recovery provides another verification path. On a disposable
fixture with the reference storage configuration, write uniquely numbered,
checksummed SQLite transactions. Have an independently powered controller
record each acknowledged sequence and cut storage power during the following
commit. After recovery, run SQLite's integrity check and verify every
acknowledged transaction and checksum. Repeat at multiple cut points and
retain the controller log and recovered state.
