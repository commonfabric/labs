/**
 * Exercises the SQLite WAL sync path on a candidate volume and writes
 * a verifiable commit marker for a separately supervised power-loss test.
 */

import { Database } from "@db/sqlite";
import { join } from "@std/path";

function prepare(database: Database) {
  const fullfsync = Deno.build.os === "darwin";
  database.exec(`
    PRAGMA journal_mode = WAL;
    PRAGMA synchronous = FULL;
    PRAGMA wal_autocheckpoint = 0;
    PRAGMA fullfsync = ${fullfsync ? "ON" : "OFF"};
    CREATE TABLE sync_probe (sequence INTEGER PRIMARY KEY, marker TEXT NOT NULL);
    INSERT INTO sync_probe VALUES (0, 'warmup');
  `);
  const journal = database.prepare("PRAGMA journal_mode").get();
  const sync = database.prepare("PRAGMA synchronous").get();
  const full = database.prepare("PRAGMA fullfsync").get();
  const checkpoint = database.prepare("PRAGMA wal_autocheckpoint").get();
  if (
    journal?.journal_mode !== "wal" || sync?.synchronous !== 2 ||
    full?.fullfsync !== Number(fullfsync) ||
    checkpoint?.wal_autocheckpoint !== 0
  ) {
    throw new Error(
      "SQLite did not enter the requested WAL sync configuration",
    );
  }
  return {
    journalMode: "wal",
    synchronous: "FULL",
    fullfsync,
    walAutocheckpoint: 0,
    sqliteVersion: database.prepare("SELECT sqlite_version() AS version").get()
      ?.version,
    os: Deno.build.os,
    arch: Deno.build.arch,
  };
}

function readBack(database: Database, markers: readonly string[]) {
  const statement = database.prepare(
    "SELECT marker FROM sync_probe WHERE sequence = ?",
  );
  try {
    for (const [index, marker] of markers.entries()) {
      if (statement.get(index + 1)?.marker !== marker) {
        throw new Error(`Readback failed for commit ${index + 1}`);
      }
    }
  } finally {
    statement.finalize();
  }
}

async function writeProbe(parent: string, samples: number, arm: boolean) {
  const dir = await Deno.makeTempDir({ dir: parent, prefix: "crr-sync-" });
  try {
    const path = join(await Deno.realPath(dir), "probe.sqlite");
    const markers = Array.from({ length: samples }, () => crypto.randomUUID());
    const database = new Database(path);
    try {
      const configuration = prepare(database);
      const insert = database.prepare("INSERT INTO sync_probe VALUES (?, ?)");
      try {
        const commit = database.transaction(
          (sequence: number, marker: string) => {
            insert.run(sequence, marker);
          },
        );
        const sampleMs = markers.map((marker, index) => {
          const start = performance.now();
          commit.immediate(index + 1, marker);
          return performance.now() - start;
        });
        if (arm) {
          // The supervisor records this acknowledgement on a separate machine.
          // Keep the WAL open until it cuts power or releases stdin.
          console.log(JSON.stringify({
            state: "committed-awaiting-supervisor",
            path,
            marker: markers[0],
            configuration,
          }));
          await Deno.stdin.read(new Uint8Array(1));
        } else {
          const reader = new Database(path, { readonly: true });
          try {
            readBack(reader, markers);
          } finally {
            reader.close();
          }
          console.log(JSON.stringify({
            state: "readback-passed",
            stableMedia: "unverified",
            directory: parent,
            configuration,
            sampleMs,
          }));
        }
      } finally {
        insert.finalize();
      }
    } finally {
      database.close();
    }
  } finally {
    if (!arm) await Deno.remove(dir, { recursive: true });
  }
}

if (import.meta.main) {
  const [mode, path, argument, ...extra] = Deno.args;
  if (path && mode === "probe" && extra.length === 0) {
    const samples = Number(argument ?? 1);
    if (!Number.isSafeInteger(samples) || samples < 1) {
      throw new Error("Sample count must be a positive integer");
    }
    await writeProbe(path, samples, false);
  } else if (path && mode === "arm" && argument === undefined) {
    await writeProbe(path, 1, true);
  } else if (path && mode === "verify" && argument && extra.length === 0) {
    const database = new Database(path, { readonly: true });
    try {
      readBack(database, [argument]);
      const check = database.prepare("PRAGMA integrity_check").get();
      if (check?.integrity_check !== "ok") {
        throw new Error("SQLite integrity check failed");
      }
      console.log(JSON.stringify({
        state: "marker-and-integrity-verified",
        path,
        marker: argument,
      }));
    } finally {
      database.close();
    }
  } else {
    throw new Error(
      "Usage: compiled-row-sync-probe.ts probe DIRECTORY [SAMPLES] | " +
        "arm DIRECTORY | verify DATABASE MARKER",
    );
  }
}
