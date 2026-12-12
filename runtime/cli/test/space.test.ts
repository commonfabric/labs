// `cf space` end to end through the real CLI process: the rehearsal loop an
// operator actually runs (clone → attempt → verify → reset → verify) plus the
// two things a script depends on — a nonzero exit when content moved, and a
// refusal to write into the live store.
//
// The library's semantics are covered in runtime/state-inspector/test/; this
// suite guards the command surface and its exit codes.

import { expect } from "@std/expect";
import { Database } from "@db/sqlite";
import { clonePaths } from "@commonfabric/state-inspector";
import { argv, cf, exists, stripAnsi } from "./utils.ts";
import { REAP_SPACE, reapSpaceStore } from "./space-reap-store.ts";
import { dirname, fromFileUrl, join, toFileUrl } from "@std/path";
import { applyCommit, close, open } from "@commonfabric/memory/v2/engine";
import {
  cellDatabaseFilePrefix,
  resolveMemoryEngineStoreRootUrl,
  resolveSpaceStoreUrl,
} from "@commonfabric/memory/v2/storage-path";
import { FabricBytes } from "@commonfabric/data-model/fabric-primitives";
import { type DIDKey, Identity, issueDelegation } from "@commonfabric/identity";
import { encodeDagCbor } from "@commonfabric/identity/dag-cbor";
import { delegationRecordId } from "@commonfabric/runner";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * `CliResult` streams are line arrays; join before substring assertions.
 *
 * The escapes go too: the CLI colors help and error output whenever the
 * environment asks for color, so an assertion on raw text passes or fails by
 * where the developer ran it.
 */
const text = (lines: string[]): string => stripAnsi(lines.join("\n"));

/** The directory `cf` runs in under test: the CLI package. */
const cliDir = join(import.meta.dirname!, "..");

/** The staging directories a clone left in `tmp`, the temporary directory a
 *  test gives the command so that no other process's clones are counted. */
async function stagingDirs(tmp: string): Promise<string[]> {
  const found: string[] = [];
  for await (const entry of Deno.readDir(tmp)) {
    if (entry.name.startsWith("cf-space-clone-")) found.push(entry.name);
  }
  return found;
}

const SPACE = "did:key:z6MkCliCloneTest";
const SESSION = "session:did:key:zSpaceAAAA:11111111-2222-3333";
const MODULE_IDENTITY = "pf1v3J_M5Nep7cq-Uh8EYG0ZQaE217FfDfcjbwGdjVI";

const link = (id: string) => ({ "/": { "link@1": { id, path: [] } } });

/** A source snapshot with one piece, one authored cell, one generated cell. */
function seedSnapshot(path: string): void {
  const db = new Database(path, { create: true });
  db.exec(`
CREATE TABLE "commit" (
  seq INTEGER NOT NULL PRIMARY KEY, branch TEXT NOT NULL DEFAULT '',
  session_id TEXT NOT NULL, local_seq INTEGER NOT NULL,
  invocation_ref TEXT, authorization_ref TEXT,
  original JSON NOT NULL, resolution JSON NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE revision (
  branch TEXT NOT NULL DEFAULT '', id TEXT NOT NULL,
  scope_key TEXT NOT NULL DEFAULT 'space', seq INTEGER NOT NULL,
  op_index INTEGER NOT NULL, op TEXT NOT NULL, data JSON, commit_seq INTEGER NOT NULL,
  PRIMARY KEY (branch, id, scope_key, seq, op_index)
);`);
  appendDocs(db, [
    ["of:piece", {
      value: { $NAME: "Board" },
      argument: link("of:input"),
      internal: [
        { partialCause: "entries", link: link("of:named") },
        { partialCause: { $generated: 0 }, link: link("of:generated") },
      ],
      patternIdentity: { identity: MODULE_IDENTITY, symbol: "default" },
      schema: { type: "object", properties: {}, $defs: {} },
    }],
    ["of:input", { value: { title: "a topic" } }],
    ["of:named", { value: "named-v1", result: link("of:piece") }],
    ["of:generated", { value: "generated-v1", result: link("of:piece") }],
  ]);
  db.close();
}

function appendDocs(db: Database, docs: [string, unknown][]): void {
  const base = db.prepare(`SELECT coalesce(max(seq), 0) s FROM "commit"`)
    .get<{ s: number }>()!.s;
  const commit = db.prepare(
    `INSERT INTO "commit" (seq, session_id, local_seq, original, resolution)
     VALUES (?, ?, ?, '{}', '{}')`,
  );
  const rev = db.prepare(
    `INSERT INTO revision (id, scope_key, seq, op_index, op, data, commit_seq)
     VALUES (?, 'space', ?, 0, 'set', ?, ?)`,
  );
  docs.forEach(([id, doc], i) => {
    const seq = base + i + 1;
    commit.run(seq, SESSION, seq);
    rev.run(id, seq, JSON.stringify(doc), seq);
  });
}

/** The working copy's path, derived the way the server resolves it — never
 *  spelled out here, which is what let an earlier version of this suite pass
 *  against a store no server would read. */
const workingCopy = (dir: string): string => clonePaths(dir, SPACE).workingPath;

/** Apply writes to the clone's working copy, as a rehearsal attempt would. */
function writeToWorkingCopy(dir: string, docs: [string, unknown][]): void {
  const db = new Database(workingCopy(dir));
  appendDocs(db, docs);
  db.close();
}

/** The words a POSIX shell makes of `line`, one per line of output. */
async function shellWords(line: string): Promise<string[]> {
  const { stdout } = await new Deno.Command("sh", {
    args: ["-c", `printf '%s\\n' ${line}`],
    stdout: "piped",
  }).output();
  return new TextDecoder().decode(stdout).split("\n").slice(0, -1);
}

async function withFixture(
  run: (t: { snapshot: string; clone: string; root: string }) => Promise<void>,
): Promise<void> {
  const root = await Deno.makeTempDir({ prefix: "cf-space-test-" });
  try {
    const snapshotDir = `${root}/snapshot`;
    await Deno.mkdir(snapshotDir);
    const snapshot = `${snapshotDir}/${SPACE}.sqlite`;
    seedSnapshot(snapshot);
    await run({ snapshot, clone: `${root}/clone`, root });
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}

describe("cf space compact", () => {
  /** A store the engine wrote: one computed instance with a set and twelve
   * patches, one authored document, both on the default branch. */
  async function engineStore(path: string): Promise<void> {
    const engine = await open({ url: toFileUrl(path), snapshotInterval: 10 });
    let local = 1;
    const apply = (operations: unknown[]) =>
      applyCommit(engine, {
        sessionId: "s:a",
        commit: {
          localSeq: local++,
          reads: { confirmed: [], pending: [] },
          operations,
        },
      } as never);
    apply([{ op: "set", id: "computed:x", value: { value: { n: 0 } } }]);
    for (let index = 1; index <= 12; index++) {
      apply([{
        op: "patch",
        id: "computed:x",
        patches: [{ op: "replace", path: "/value/n", value: index }],
      }]);
    }
    apply([{ op: "set", id: "of:y", value: { value: { title: "kept" } } }]);
    close(engine);
  }

  it("plans a compaction without writing, and refuses options it cannot read", async () => {
    const root = await Deno.makeTempDir({ prefix: "cf-space-compact-" });
    try {
      const store = `${root}/space.sqlite`;
      await engineStore(store);
      const before = (await Deno.stat(store)).mtime?.getTime();

      const planned = await cf(
        argv`space compact ${store} --documents computed: --dry-run --json`,
      );
      expect(planned.code).toBe(0);
      const report = JSON.parse(planned.stdout.join("\n"));
      expect(report.instances).toEqual({
        matched: 1,
        truncated: 1,
        materialized: 1,
        headOpChanges: 1,
      });
      expect(report.schema).toEqual([]);
      expect(report.revisions.rowsDeleted).toBe(12);
      expect(report.largest[0].id).toBe("computed:x");
      expect((await Deno.stat(store)).mtime?.getTime()).toBe(before);

      const nothing = await cf(argv`space compact ${store} --dry-run`);
      expect(nothing.code).not.toBe(0);
      expect(text(nothing.stderr)).toContain("--documents");

      const iso = await cf(
        argv`space compact ${store} --documents computed: --dry-run --before 2026-10-09T10:30:00Z`,
      );
      expect(iso.code).not.toBe(0);
      expect(text(iso.stderr)).toContain("YYYY-MM-DD HH:MM:SS");
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("compacts a copy, verifies the result against the backup, and refuses what it must", async () => {
    const root = await Deno.makeTempDir({ prefix: "cf-space-compact-run-" });
    try {
      const backup = `${root}/space.pre-compaction.sqlite`;
      const work = `${root}/space.work.sqlite`;
      const result = `${root}/space.compacted.sqlite`;
      await engineStore(backup);
      await Deno.copyFile(backup, work);

      // The plain run prints the plan, then its own summary.
      const plain = `${root}/plain.sqlite`;
      await Deno.copyFile(backup, plain);
      const printed = await cf(
        argv`space compact ${plain} --documents computed: --out ${root}/plain.compacted.sqlite`,
      );
      expect(printed.code).toBe(0);
      const output = text(printed.stdout);
      expect(output).toContain("instances  1 matched, 1 lose rows");
      expect(output).toContain(
        "instances  1 compacted, 1 boundaries materialized",
      );
      expect(output).toContain("result     ");

      const ran = await cf(
        argv`space compact ${work} --documents computed: --out ${result} --json`,
      );
      expect(ran.code).toBe(0);
      const run = JSON.parse(ran.stdout.join("\n"));
      expect(run.instancesCompacted).toBe(1);
      expect(run.materialized).toBe(1);
      expect(run.rowsDeleted).toBe(12);
      expect(run.acl).toEqual({ status: "absent" });
      expect(run.out).toBe(result);
      expect((await Deno.stat(result)).size).toBeGreaterThan(0);
      // The source was rewritten in place; the backup was not touched.
      const resultDb = new Database(result, { readonly: true });
      expect(
        resultDb.prepare(
          `SELECT count(*) AS n FROM revision WHERE id = 'computed:x'`,
        )
          .get<{ n: number }>()!.n,
      ).toBe(1);
      resultDb.close();
      const backupDb = new Database(backup, { readonly: true });
      expect(
        backupDb.prepare(
          `SELECT count(*) AS n FROM revision WHERE id = 'computed:x'`,
        )
          .get<{ n: number }>()!.n,
      ).toBe(13);
      backupDb.close();

      const verified = await cf(
        argv`space compact ${result} --verify --against ${backup}`,
      );
      expect(verified.code).toBe(0);
      expect(text(verified.stdout)).toContain("OK —");
      const sampled = await cf(
        argv`space compact ${result} --verify --against ${backup} --verify-sample 1 --json`,
      );
      expect(sampled.code).toBe(0);
      expect(JSON.parse(sampled.stdout.join("\n")).ok).toBe(true);

      // A result that is not a compaction of the backup fails the
      // verification as a result, with the report on stdout.
      const notCompacted = await cf(
        argv`space compact ${backup} --verify --against ${backup}`,
      );
      expect(notCompacted.code).toBe(1);
      expect(text(notCompacted.stdout)).toContain(
        "FAIL compaction commit recorded",
      );

      const noAgainst = await cf(argv`space compact ${result} --verify`);
      expect(noAgainst.code).not.toBe(0);
      expect(text(noAgainst.stderr)).toContain("--against");

      // The result is never overwritten, and a served store is never compacted.
      const again = await cf(
        argv`space compact ${work} --documents computed: --out ${result}`,
      );
      expect(again.code).not.toBe(0);
      expect(text(again.stderr)).toContain("never overwritten");
      const served = await cf(
        argv`space compact ${work} --documents computed: --out ${root}/other.sqlite`,
        { env: { DB_PATH: `${root}/live.sqlite` } },
      );
      expect(served.code).not.toBe(0);
      expect(text(served.stderr)).toContain("a local server serves");
      // The result path is held to the same rail as the store.
      const liveDir = `${root}/live`;
      await Deno.mkdir(liveDir);
      const outServed = await cf(
        argv`space compact ${work} --documents computed: --out ${liveDir}/result.sqlite`,
        { env: { DB_PATH: `${liveDir}/space.sqlite` } },
      );
      expect(outServed.code).not.toBe(0);
      expect(text(outServed.stderr)).toContain("write the result to");
      expect(await exists(`${liveDir}/result.sqlite`)).toBe(false);
      // A dangling symlink into the served directory is an entry at the
      // result path, and refused as one.
      await Deno.symlink(`${liveDir}/new.sqlite`, `${root}/link.sqlite`);
      const dangling = await cf(
        argv`space compact ${work} --documents computed: --out ${root}/link.sqlite`,
        { env: { DB_PATH: `${liveDir}/space.sqlite` } },
      );
      expect(dangling.code).not.toBe(0);
      expect(text(dangling.stderr)).toContain("exists");
      expect(await exists(`${liveDir}/new.sqlite`)).toBe(false);
      // A result named by a bare file name lands in the working directory,
      // and a store named by one is found there, its default result beside it.
      const bare = `cf-space-compact-test-${crypto.randomUUID()}.sqlite`;
      const relativeOut = await cf(
        argv`space compact ${work} --documents computed: --out ${bare}`,
      );
      const bareStore = `cf-space-compact-test-${crypto.randomUUID()}.sqlite`;
      await Deno.copyFile(backup, `${cliDir}/${bareStore}`);
      const relativeStore = await cf(
        argv`space compact ${bareStore} --documents computed:`,
      );
      try {
        expect(relativeOut.code).toBe(0);
        expect((await Deno.stat(`${cliDir}/${bare}`)).size).toBeGreaterThan(0);
        expect(relativeStore.code).toBe(0);
        expect(
          (await Deno.stat(`${cliDir}/${bareStore}.compacted.sqlite`)).size,
        ).toBeGreaterThan(0);
      } finally {
        for (
          const leftover of [bare, bareStore, `${bareStore}.compacted.sqlite`]
        ) {
          await Deno.remove(`${cliDir}/${leftover}`).catch(() => {});
        }
      }
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});

describe("cf space compact on a legacy store", () => {
  /** The schema from before the per-scope and current-op migrations: no
   * scope_key on revision, snapshot or head, no op on head, and no branch
   * or op_* tables at all. The inspector's opener shims the columns; the
   * planner reads absent tables as empty. */
  function legacyStore(path: string): void {
    const db = new Database(path, { create: true });
    db.exec(`
CREATE TABLE "commit" (
  seq INTEGER NOT NULL PRIMARY KEY, branch TEXT NOT NULL DEFAULT '',
  session_id TEXT NOT NULL, local_seq INTEGER NOT NULL,
  original JSON NOT NULL, resolution JSON NOT NULL,
  created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE revision (
  branch TEXT NOT NULL DEFAULT '', id TEXT NOT NULL, seq INTEGER NOT NULL,
  op_index INTEGER NOT NULL, op TEXT NOT NULL, data JSON, commit_seq INTEGER NOT NULL,
  PRIMARY KEY (branch, id, seq, op_index)
);
CREATE TABLE head (
  branch TEXT NOT NULL, id TEXT NOT NULL, seq INTEGER NOT NULL,
  op_index INTEGER NOT NULL, PRIMARY KEY (branch, id)
);
CREATE TABLE snapshot (
  branch TEXT NOT NULL DEFAULT '', id TEXT NOT NULL, seq INTEGER NOT NULL,
  value JSON NOT NULL, PRIMARY KEY (branch, id, seq)
);
INSERT INTO "commit" (seq, session_id, local_seq, original, resolution) VALUES
  (1, 's', 1, '{}', '{}'), (2, 's', 2, '{}', '{}'), (3, 's', 3, '{}', '{}');
INSERT INTO revision (id, seq, op_index, op, data, commit_seq) VALUES
  ('computed:x', 1, 0, 'set', '{"value":{"n":0}}', 1),
  ('computed:x', 2, 0, 'patch', '[{"op":"replace","path":"/value/n","value":1}]', 2),
  ('computed:x', 3, 0, 'patch', '[{"op":"replace","path":"/value/n","value":2}]', 3);
INSERT INTO head (branch, id, seq, op_index) VALUES ('', 'computed:x', 3, 0);
`);
    db.close();
  }

  it("plans against a store from before the scope_key migration", async () => {
    const root = await Deno.makeTempDir({ prefix: "cf-space-compact-legacy-" });
    try {
      const store = `${root}/legacy.sqlite`;
      legacyStore(store);
      const planned = await cf(
        argv`space compact ${store} --documents computed: --dry-run --json`,
      );
      expect(planned.code).toBe(0);
      const report = JSON.parse(planned.stdout.join("\n"));
      expect(report.instances).toEqual({
        matched: 1,
        truncated: 1,
        materialized: 1,
        headOpChanges: 1,
      });
      expect(report.revisions.rowsDeleted).toBe(2);
      expect(report.preconditions.opTableRows).toBe(0);
      // What the store lacks is named, not passed: the write path refuses
      // such a store, and the report says so.
      expect(report.preconditions.missingTables).toEqual([
        "branch",
        "op_field_epoch",
        "op_submission",
        "op_integrated",
        "op_checkpoint",
      ]);
      const plain = await cf(
        argv`space compact ${store} --documents computed: --dry-run`,
      );
      expect(plain.code).toBe(0);
      expect(plain.stdout.join("\n")).toContain("ABSENT");
      expect(plain.stdout.join("\n")).toContain("REFUSED");
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});

describe("cf space reap", () => {
  // A DID, found by search, whose cell-database prefix is the same as the
  // reaped space's.
  const space = REAP_SPACE;
  const sharing = "did:key:z6MkCliReapShared0000nvja";

  it("reaps a deleted space's store and reports the checked result, and refuses a space that is not deleted", async () => {
    const root = await Deno.makeTempDir({ prefix: "cf-space-reap-" });
    try {
      const store = `${root}/space.sqlite`;
      const result = `${root}/space.reaped.sqlite`;
      await reapSpaceStore(store, true);

      const planned = await cf(argv`space reap ${store} --dry-run --json`);
      expect(planned.code).toBe(0);
      expect(JSON.parse(planned.stdout.join("\n")).deletionSeq).toBe(3);

      // The live directory, as the install finds it, with another space's
      // store there whose cell databases share the prefix.
      const liveDir = `${root}/live`;
      await Deno.mkdir(liveDir);
      await Deno.writeTextFile(`${liveDir}/${space}.sqlite`, "");
      const cell = `${cellDatabaseFilePrefix(space)}0.sqlite`;
      await Deno.writeTextFile(`${liveDir}/${cell}`, "");
      const named = await cf(
        argv`space reap ${store} --dry-run --live ${liveDir}/${space}.sqlite`,
      );
      expect(named.code).toBe(0);
      expect(text(named.stdout)).toContain(`cell files ${cell}`);
      await Deno.writeTextFile(`${liveDir}/${sharing}.sqlite`, "");
      const shared = await cf(
        argv`space reap ${store} --dry-run --live ${liveDir}/${space}.sqlite --json`,
      );
      expect(shared.code).toBe(0);
      expect(JSON.parse(shared.stdout.join("\n"))).toMatchObject({
        cellDatabases: [],
        sharedWith: [sharing],
      });
      const sharedText = await cf(
        argv`space reap ${store} --dry-run --live ${liveDir}/${space}.sqlite`,
      );
      expect(sharedText.code).toBe(0);
      expect(text(sharedText.stdout)).toContain(
        `cell files none moved: the prefix ${
          cellDatabaseFilePrefix(space)
        } is shared with the store of ${sharing}, so which files are whose cannot be told by name`,
      );
      expect(text(sharedText.stdout)).not.toContain(`cell files ${cell}`);

      const ran = await cf(argv`space reap ${store} --out ${result}`);
      expect(ran.code).toBe(0);
      expect(text(ran.stdout)).toContain(`result     ${result} (`);
      expect(text(ran.stdout)).not.toContain("FAIL");

      // The JSON names the result where it was put, not the file the run
      // staged it in, which is gone.
      const jsonResult = `${root}/space.reaped-json.sqlite`;
      const ranJson = await cf(
        argv`space reap ${store} --out ${jsonResult} --json`,
      );
      expect(ranJson.code).toBe(0);
      const report = JSON.parse(ranJson.stdout.join("\n"));
      expect(report.out).toBe(jsonResult);
      expect(report.verification).toMatchObject({
        ok: true,
        result: jsonResult,
      });
      expect(report.staged).toBeUndefined();
      expect((await Deno.stat(jsonResult)).isFile).toBe(true);
      expect(
        (await Array.fromAsync(Deno.readDir(root)))
          .filter(({ name }) => name.includes(".staging-")),
      ).toEqual([]);

      const live = `${root}/live.sqlite`;
      await reapSpaceStore(live, false);
      const refused = await cf(argv`space reap ${live} --dry-run`);
      expect(refused.code).not.toBe(0);
      expect(text(refused.stderr)).toContain("holds no deletion tombstone");
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });

  it("refuses, on a dry run, a store from before a migration the server runs, naming it", async () => {
    // The plan reads a column such a store lacks, so the refusal a run
    // would give comes first.
    const root = await Deno.makeTempDir({ prefix: "cf-space-reap-legacy-" });
    try {
      const store = `${root}/space.sqlite`;
      await reapSpaceStore(store, true);
      const db = new Database(store);
      db.exec(`CREATE TABLE scheduler_observation (x INTEGER)`);
      db.close();

      const refused = await cf(argv`space reap ${store} --dry-run`);
      expect(refused.code).not.toBe(0);
      expect(text(refused.stderr)).toContain(
        "predates a migration the server runs on opening it",
      );
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});

describe("cf space", () => {
  it("runs the rehearsal loop: clone, attempt, verify, reset", async () => {
    await withFixture(async ({ snapshot, clone }) => {
      const cloned = await cf(
        argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`,
      );
      expect(cloned.code).toBe(0);
      // The working copy lands where the memory server resolves a space store,
      // so MEMORY_DIR can serve the clone under the same DID.
      expect(text(cloned.stdout)).toContain(workingCopy(clone));
      expect(text(cloned.stdout)).toContain("1 generated cells excluded");

      const clean = await cf(argv`space verify ${clone}`);
      expect(clean.code).toBe(0);
      expect(text(clean.stdout)).toContain("content    unchanged");

      // A rehearsal attempt that damages authored content.
      writeToWorkingCopy(clone, [["of:input", {
        value: { title: "CLOBBERED" },
      }]]);

      const damaged = await cf(argv`space verify ${clone}`);
      expect(damaged.code).toBe(1);
      expect(text(damaged.stdout)).toContain("content    CHANGED");

      const reset = await cf(argv`space reset ${clone}`);
      expect(reset.code).toBe(0);
      expect(text(reset.stdout)).toContain("matches baseline");

      const recovered = await cf(argv`space verify ${clone}`);
      expect(recovered.code).toBe(0);
    });
  });

  it("prints commands that keep a target path one shell word", async () => {
    // A person pastes these lines into a shell, so a `$` or a `'` in the
    // target must reach the command as written rather than be expanded.
    await withFixture(async ({ snapshot, root }) => {
      const target = `${root}/it's$HOME`;
      const cloned = await cf(
        argv`space clone ${SPACE} --from ${snapshot} --to ${target}`,
      );
      expect(cloned.code).toBe(0);
      const real = await Deno.realPath(target);
      const lines = text(cloned.stdout).split("\n").map((line) => line.trim());
      const after = (prefix: string): string =>
        lines.find((line) => line.startsWith(prefix))!.slice(prefix.length);
      expect(await shellWords(after("cf space verify "))).toEqual([real]);
      expect(await shellWords(after("cf space reset  "))).toEqual([real]);
      const memoryDir = after("HOST=127.0.0.1 MEMORY_DIR=").split(
        " TOOLSHED_RELEASED_AT=",
      )[0];
      expect(await shellWords(memoryDir)).toEqual([
        toFileUrl(`${real}/`).href,
      ]);
    });
  });

  it("names what a reset removed, apart from the space it restored", async () => {
    // A pass that follows a link into another space leaves that space's store
    // beside the working copy, and cell-derived databases sit there too. Both
    // are the attempt's; `--json` keeps a store's DID and a cell database's file
    // name in separate fields, so a script reading the DIDs reads only spaces.
    await withFixture(async ({ snapshot, clone }) => {
      expect(
        (await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`))
          .code,
      ).toBe(0);
      const engineDir = workingCopy(clone).replace(/\/[^/]*$/, "");
      const other = "did:key:z6MkCliOtherSpace";
      new Database(`${engineDir}/${other}.sqlite`).close();
      await Deno.writeTextFile(`${engineDir}/cell-abc123.sqlite`, "");

      const reset = await cf(argv`space reset ${clone} --json`);
      expect(reset.code).toBe(0);
      const report = JSON.parse(reset.stdout.join("\n"));
      expect(report.removedStores).toEqual([other]);
      expect(report.removedCellDatabases).toEqual(["cell-abc123.sqlite"]);
      expect(await exists(`${engineDir}/${other}.sqlite`)).toBe(false);
      expect(await exists(`${engineDir}/cell-abc123.sqlite`)).toBe(false);
    });
  });

  it("says when a clone predates fingerprint-scheme recording", async () => {
    // A version-1 clone never recorded how its baseline was fingerprinted, so
    // its verdict rests on an assumption the report has to state.
    await withFixture(async ({ snapshot, clone }) => {
      expect(
        (await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`))
          .code,
      ).toBe(0);
      const manifestPath = `${clone}/clone.json`;
      const manifest = JSON.parse(await Deno.readTextFile(manifestPath));
      delete manifest.fingerprint.scheme;
      await Deno.writeTextFile(
        manifestPath,
        JSON.stringify({ ...manifest, version: 1 }),
      );

      const verified = await cf(argv`space verify ${clone}`);
      expect(verified.code).toBe(0);
      expect(text(verified.stdout)).toContain(
        "predates fingerprint-scheme recording",
      );
    });
  });

  it("passes verification when only generated cells were rewritten", async () => {
    // A clean pattern update rotates generated cells and adds commits. If that
    // failed verification, every legitimate migration would look like data loss.
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);
      writeToWorkingCopy(clone, [
        ["of:generated", { value: "generated-v2", result: link("of:piece") }],
      ]);

      const result = await cf(argv`space verify ${clone}`);
      expect(result.code).toBe(0);
      expect(text(result.stdout)).toContain("content    unchanged");
      // ...and the growth is still reported, not hidden.
      expect(text(result.stdout)).toContain("commits    4 → 5");
    });
  });

  it("refuses to write a clone into the live store directory", async () => {
    await withFixture(async ({ snapshot, root }) => {
      const live = `${root}/live-memory`;
      await Deno.mkdir(live);
      // MEMORY_DIR is how the CLI learns what the local server is serving.
      const result = await cf(
        argv`space clone ${SPACE} --from ${snapshot} --to ${live}/clone`,
        { env: { MEMORY_DIR: toFileUrl(`${live}/`).href } },
      );
      expect(result.code).not.toBe(0);
      expect(text(result.stderr)).toContain(
        "overlaps the live store directory",
      );
      expect(await exists(`${live}/clone`)).toBe(false);
    });
  });

  it("reports a fingerprint that ignores generated-cell churn", async () => {
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);
      const working = workingCopy(clone);

      const before = await cf(argv`space fingerprint ${working}`);
      expect(before.code).toBe(0);
      expect(text(before.stdout)).toContain("3 entities fingerprinted");

      writeToWorkingCopy(clone, [
        ["of:generated", { value: "generated-v2", result: link("of:piece") }],
      ]);
      const after = await cf(argv`space fingerprint ${working}`);
      expect(after.stdout[0]).toBe(before.stdout[0]);

      // --include-generated deliberately inverts that.
      const loose = await cf(
        argv`space fingerprint ${working} --include-generated`,
      );
      expect(loose.stdout[0]).not.toBe(before.stdout[0]);
    });
  });

  it("--expect-migration passes a rewrite and still fails a removal", async () => {
    // The flag decides verify's EXIT CODE, which is the only machine-readable
    // signal a rehearsal script has. Without it a successful migration exits
    // nonzero and the script stops on success; with it, a removal must still
    // fail or the gate is worthless.
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);

      // What a migration looks like: derived values rewritten, nothing dropped.
      writeToWorkingCopy(clone, [
        ["of:named", { value: "rewritten", result: link("of:piece") }],
      ]);
      const strict = await cf(argv`space verify ${clone}`);
      expect(strict.code).toBe(1); // any change fails the strict default
      const relaxed = await cf(argv`space verify ${clone} --expect-migration`);
      expect(relaxed.code).toBe(0); // ...but is the expected migration outcome
      expect(text(relaxed.stdout)).toContain("removed    0");

      // A removal must fail even with the flag, or the gate protects nothing.
      const db = new Database(workingCopy(clone));
      db.exec(`DELETE FROM revision WHERE id = 'of:named'`);
      db.close();
      const removed = await cf(argv`space verify ${clone} --expect-migration`);
      expect(removed.code).toBe(1);
      expect(text(removed.stdout)).toContain("ENTITIES REMOVED");
    });
  });

  it("requires --from and --to, and says what they are for", async () => {
    await withFixture(async ({ snapshot, clone }) => {
      const noFrom = await cf(argv`space clone ${SPACE} --to ${clone}`);
      expect(noFrom.code).not.toBe(0);
      expect(text(noFrom.stderr)).toContain("--from is required");
      // The message points at the sanctioned way to obtain a production
      // snapshot, since the dump endpoint is deliberately off there.
      expect(text(noFrom.stderr)).toContain("VACUUM INTO");

      const noTo = await cf(argv`space clone ${SPACE} --from ${snapshot}`);
      expect(noTo.code).not.toBe(0);
      expect(text(noTo.stderr)).toContain("--to is required");
    });
  });

  it("downloads an https snapshot and does not leave it behind", async () => {
    // `--from <url>` is the S3 hop the July rehearsal used to share one
    // snapshot across operators. A real snapshot is gigabytes, so the staging
    // copy must not survive the command.
    await withFixture(async ({ snapshot, clone, root }) => {
      const tmp = join(root, "tmp");
      await Deno.mkdir(tmp);

      const body = await Deno.readFile(snapshot);
      const server = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        () => new Response(body),
      );
      const url = `http://127.0.0.1:${server.addr.port}/snapshot.sqlite`;
      try {
        const result = await cf(
          argv`space clone ${SPACE} --from ${url} --to ${clone}`,
          { env: { TMPDIR: tmp } },
        );
        expect(result.code).toBe(0);
        expect(text(result.stdout)).toContain("1 generated cells excluded");
        // The clone is real and verifies against its own manifest.
        expect((await cf(argv`space verify ${clone}`)).code).toBe(0);
      } finally {
        await server.shutdown();
      }

      expect(await stagingDirs(tmp)).toEqual([]);
    });
  });

  it("cleans up staging when the download dies mid-stream", async () => {
    // The failure a status check cannot catch: headers say 200, then the
    // connection drops. At the gigabyte scale `--from <url>` exists for, the
    // partial file stranded in the system temp directory is however much
    // arrived — so cleanup has to live where the failure does, not with a
    // caller that never received a directory to clean.
    await withFixture(async ({ snapshot, clone, root }) => {
      const tmp = join(root, "tmp");
      await Deno.mkdir(tmp);

      const body = await Deno.readFile(snapshot);
      const server = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        () =>
          // Promise a full-length body and deliver a prefix, so the truncation
          // surfaces on the CLIENT as a short read. Erroring the stream instead
          // would work too, but the server-side abort prints a stack trace into
          // every run of this suite.
          new Response(
            new ReadableStream({
              start(controller) {
                controller.enqueue(body.slice(0, 512));
                controller.close();
              },
            }),
            { headers: { "content-length": String(body.length) } },
          ),
      );
      const url = `http://127.0.0.1:${server.addr.port}/snapshot.sqlite`;
      try {
        const result = await cf(
          argv`space clone ${SPACE} --from ${url} --to ${clone}`,
          { env: { TMPDIR: tmp } },
        );
        expect(result.code).not.toBe(0);
      } finally {
        await server.shutdown();
      }

      expect(await stagingDirs(tmp)).toEqual([]);
    });
  });

  it("refuses a redirect that downgrades to plaintext http", async () => {
    // Validating only the URL an operator typed proves nothing about where the
    // bytes came from: `fetch` follows redirects itself and reports only the
    // final response, so a permitted origin that 302s elsewhere would carry the
    // whole space over the redirected transport, having passed the check.
    await withFixture(async ({ clone }) => {
      const server = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        () =>
          new Response(null, {
            status: 302,
            headers: { location: "http://example.com/snapshot.sqlite" },
          }),
      );
      const url = `http://127.0.0.1:${server.addr.port}/snapshot.sqlite`;
      try {
        const result = await cf(
          argv`space clone ${SPACE} --from ${url} --to ${clone}`,
        );
        expect(result.code).not.toBe(0);
        expect(text(result.stderr)).toContain("refusing to download");
      } finally {
        await server.shutdown();
      }
    });
  });

  it("follows a permitted redirect and clones what it lands on", async () => {
    // The other half: refusing the downgrade must not refuse redirects as
    // such, or `--from <s3-url>` — the whole reason the flag takes a URL —
    // stops working the first time a bucket redirects.
    await withFixture(async ({ snapshot, clone }) => {
      const body = await Deno.readFile(snapshot);
      const target = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        () => new Response(body),
      );
      const redirector = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        () =>
          new Response(null, {
            status: 302,
            // Relative, so this also pins that a bare `Location` resolves
            // against the URL it came from rather than being taken verbatim.
            headers: {
              location: `http://127.0.0.1:${target.addr.port}/s.sqlite`,
            },
          }),
      );
      try {
        const result = await cf(
          argv`space clone ${SPACE}
            --from http://127.0.0.1:${redirector.addr.port}/go --to ${clone}`,
        );
        expect(result.code).toBe(0);
        expect((await cf(argv`space verify ${clone}`)).code).toBe(0);
      } finally {
        await redirector.shutdown();
        await target.shutdown();
      }
    });
  });

  it("refuses to pull a whole-space snapshot over plaintext http", async () => {
    // A snapshot is the entire contents of a space — the same confidentiality
    // judgment that keeps the dump endpoint off in production. Loopback is
    // exempt (it never leaves the machine) and the tests above rely on that.
    await withFixture(async ({ clone }) => {
      const result = await cf(
        argv`space clone ${SPACE} --from http://example.com/s.sqlite --to ${clone}`,
      );
      expect(result.code).not.toBe(0);
      expect(text(result.stderr)).toContain("refusing to download");
    });
  });

  it("accepts https and fails on the network, not on the transport check", async () => {
    // The guard must let the transport it exists to require actually through.
    // Nothing listens on this port, so the request fails at connect — the point
    // is that it got as far as connecting.
    await withFixture(async ({ clone }) => {
      const result = await cf(
        argv`space clone ${SPACE} --from https://127.0.0.1:9/s.sqlite --to ${clone}`,
      );
      expect(result.code).not.toBe(0);
      expect(text(result.stderr)).not.toContain("refusing to download");
    });
  });

  it("gives up on a redirect loop instead of following it forever", async () => {
    await withFixture(async ({ clone }) => {
      let hops = 0;
      const server = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        (request) => {
          hops++;
          return new Response(null, {
            status: 302,
            headers: { location: new URL(request.url).pathname + "x" },
          });
        },
      );
      try {
        const result = await cf(
          argv`space clone ${SPACE}
            --from http://127.0.0.1:${server.addr.port}/go --to ${clone}`,
        );
        expect(result.code).not.toBe(0);
        expect(text(result.stderr)).toContain("redirects");
        // Bounded, and bounded by the hop limit rather than by exhaustion.
        expect(hops).toBeLessThanOrEqual(6);
      } finally {
        await server.shutdown();
      }
    });
  });

  it("warns that an ambiguous id could hide a change to it", async () => {
    // An id one manifest calls generated and another calls named is counted as
    // generated and excluded, so a change to it never reaches the verdict.
    // Nothing gates on this, which makes saying it the whole protection.
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);
      const manifestPath = `${clone}/clone.json`;
      const manifest = JSON.parse(await Deno.readTextFile(manifestPath));
      manifest.fingerprint.ambiguous = 1;
      await Deno.writeTextFile(manifestPath, JSON.stringify(manifest));

      const result = await cf(argv`space verify ${clone}`);
      expect(result.code).toBe(0);
      expect(text(result.stdout)).toContain("would not show");
    });
  });

  it("says so when a clone cannot report what its BASELINE excluded", async () => {
    // An entity excluded from the baseline is absent from the "before" side, so
    // if it is still excluded now the diff cannot compare it at all and a change
    // to it is silent. That blind spot belongs to the baseline and never shows
    // up in a working-copy count — and on a clone predating the recording its
    // size is unknown, which is a weaker claim than zero and must not render as
    // zero.
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);

      const manifestPath = `${clone}/clone.json`;
      const manifest = JSON.parse(await Deno.readTextFile(manifestPath));
      expect(manifest.fingerprint.unhashable).toBe(0);
      delete manifest.fingerprint.unhashable;
      delete manifest.fingerprint.ambiguous;
      await Deno.writeTextFile(manifestPath, JSON.stringify(manifest));

      const result = await cf(argv`space verify ${clone}`);
      expect(result.code).toBe(0);
      expect(text(result.stdout)).toContain("predates uncertainty recording");
    });
  });

  it("reports uncertainty the BASELINE carried, not just the working copy", async () => {
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);

      // Stand in for a baseline that excluded entities: the working copy is
      // untouched, so nothing on the "after" side would mention them.
      const manifestPath = `${clone}/clone.json`;
      const manifest = JSON.parse(await Deno.readTextFile(manifestPath));
      manifest.fingerprint.unhashable = 2;
      await Deno.writeTextFile(manifestPath, JSON.stringify(manifest));

      const result = await cf(argv`space verify ${clone}`);
      expect(result.code).toBe(0);
      const out = text(result.stdout);
      expect(out).toContain("content    unchanged");
      expect(out).toContain("in the BASELINE");
      expect(out).toContain("2 entities could not be hashed");
    });
  });

  it("emits machine-readable JSON for clone, verify and fingerprint", async () => {
    await withFixture(async ({ snapshot, clone }) => {
      const cloned = await cf(
        argv`space clone ${SPACE} --from ${snapshot} --to ${clone} --json`,
      );
      expect(cloned.code).toBe(0);
      const { manifest, paths } = JSON.parse(text(cloned.stdout));
      expect(manifest.space).toBe(SPACE);
      expect(manifest.version).toBe(2);
      expect(typeof manifest.fingerprint.scheme).toBe("number");
      // The reported path is absolute, so the printed serve line is a usable
      // file:// URL even when --to was relative.
      expect(paths.workingPath.startsWith("/")).toBe(true);

      const verified = JSON.parse(
        text((await cf(argv`space verify ${clone} --json`)).stdout),
      );
      expect(verified.ok).toBe(true);
      expect(verified.fingerprint.match).toBe(true);

      const fp = JSON.parse(
        text(
          (await cf(argv`space fingerprint ${paths.workingPath} --json`))
            .stdout,
        ),
      );
      expect(fp.hash).toBe(manifest.fingerprint.hash);
      expect(fp.ambiguous).toEqual([]);
    });
  });

  it("lists per-entity hashes and flags entities it could not hash", async () => {
    // A ~5,000-deep value parses but overflows the canonical hasher. The
    // listing must name it rather than let it vanish from the roll-up.
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);
      const working = workingCopy(clone);
      let deep: unknown = null;
      for (let i = 0; i < 5000; i++) deep = { a: deep };
      writeToWorkingCopy(clone, [["of:pathological", { value: deep }]]);

      const result = await cf(argv`space fingerprint ${working} --per-entity`);
      expect(result.code).toBe(0);
      const output = text(result.stdout);
      expect(output).toContain("could not be");
      expect(output).toContain("of:pathological");
      // --per-entity lists the ordinary entities alongside their kind.
      expect(output).toContain("of:input");
    });
  });

  it("exits nonzero when a reset cannot restore the baseline", async () => {
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);
      // Corrupt the baseline itself: reset will "succeed" mechanically but the
      // clone no longer matches its manifest, which must not report success.
      const pristine = clonePaths(clone, SPACE).pristinePath;
      const db = new Database(pristine);
      appendDocs(db, [["of:input", { value: { title: "ROTTED BASELINE" } }]]);
      db.close();

      const result = await cf(argv`space reset ${clone}`);
      expect(result.code).toBe(1);
    });
  });

  it("refuses a target inside DB_PATH's directory too", async () => {
    // Single-file mode: the live store is a file, so its DIRECTORY is what a
    // clone must stay out of.
    await withFixture(async ({ snapshot, root }) => {
      const live = `${root}/single-file`;
      await Deno.mkdir(live);
      const result = await cf(
        argv`space clone ${SPACE} --from ${snapshot} --to ${live}/clone`,
        { env: { DB_PATH: `${live}/store.sqlite` } },
      );
      expect(result.code).not.toBe(0);
      expect(text(result.stderr)).toContain(
        "overlaps the live store directory",
      );
    });
  });

  it("tolerates a malformed MEMORY_DIR instead of crashing", async () => {
    // MEMORY_DIR comes from the environment and may be junk; that must not
    // stop an operator from making a clone somewhere harmless.
    await withFixture(async ({ snapshot, clone }) => {
      const result = await cf(
        argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`,
        { env: { MEMORY_DIR: "file://[not-a-url" } },
      );
      expect(result.code).toBe(0);
    });
  });

  it("reports an HTTP failure on --from instead of a partial clone", async () => {
    await withFixture(async ({ clone }) => {
      const server = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen: () => {} },
        () => new Response("nope", { status: 404 }),
      );
      const url = `http://127.0.0.1:${server.addr.port}/missing.sqlite`;
      try {
        const result = await cf(
          argv`space clone ${SPACE} --from ${url} --to ${clone}`,
        );
        expect(result.code).not.toBe(0);
        expect(text(result.stderr)).toContain("HTTP 404");
      } finally {
        await server.shutdown();
      }
      expect(await exists(clone)).toBe(false);
    });
  });

  it("keeps usage help off stdout when --json was requested", async () => {
    // stdout is reserved for the JSON payload, so a failing command must not
    // print usage help into it and corrupt a caller's parse.
    //
    // This must be a VALIDATION error: cliffy prints usage help to stdout for
    // those and not for ordinary thrown errors, so testing with a plain error
    // would pass even with the guard deleted.
    await withFixture(async () => {
      const withoutJson = await cf(argv`space clone ${SPACE} --to /tmp/unused`);
      expect(withoutJson.code).not.toBe(0);
      expect(text(withoutJson.stdout)).toContain("Usage:"); // help on stdout...

      const withJson = await cf(
        argv`space clone ${SPACE} --to /tmp/unused --json`,
      );
      expect(withJson.code).not.toBe(0);
      expect(text(withJson.stdout).trim()).toBe(""); // ...suppressed here
      expect(text(withJson.stderr)).toContain("--from is required");
    });
  });

  it("flags an id that one manifest generates and another names", async () => {
    // Rotation-prone wins so the fingerprint stays stable, but that choice can
    // hide a real content change, so it must never be silent.
    await withFixture(async ({ snapshot, clone }) => {
      await cf(argv`space clone ${SPACE} --from ${snapshot} --to ${clone}`);
      const working = workingCopy(clone);
      writeToWorkingCopy(clone, [
        ["of:second-piece", {
          value: { $NAME: "Other" },
          argument: link("of:input"),
          // Names the cell the first piece calls compiler-generated.
          internal: [{ partialCause: "entries", link: link("of:generated") }],
          patternIdentity: { identity: MODULE_IDENTITY, symbol: "default" },
          schema: { type: "object", properties: {}, $defs: {} },
        }],
      ]);

      const result = await cf(argv`space fingerprint ${working}`);
      expect(result.code).toBe(0);
      expect(text(result.stdout)).toContain("generated in one");
    });
  });

  it("rejects a directory that is not a clone", async () => {
    await withFixture(async ({ root }) => {
      const result = await cf(argv`space verify ${root}`);
      expect(result.code).not.toBe(0);
      expect(text(result.stderr)).toContain("is not a clone directory");
    });
  });
});

describe("cf space record-roots", () => {
  /** Writes `operations` to `space`'s store in `store` as one commit. */
  async function commitTo(
    store: string,
    space: DIDKey,
    commit: Record<string, unknown>,
  ): Promise<void> {
    // The layout a memory server given `store` as MEMORY_DIR writes.
    const url = resolveSpaceStoreUrl(
      resolveMemoryEngineStoreRootUrl(toFileUrl(`${store}/`)),
      space,
    );
    await Deno.mkdir(dirname(fromFileUrl(url)), { recursive: true });
    const engine = await open({ url });
    try {
      applyCommit(engine, {
        sessionId: "s:a",
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          ...commit,
        },
      } as never);
    } finally {
      close(engine);
    }
  }

  it("records a profile's root from a record another server holds, across runs that exchange files", async () => {
    const root = await Deno.makeTempDir({ prefix: "cf-space-record-roots-" });
    try {
      const profiles = `${root}/profiles`;
      const homes = `${root}/homes`;
      await Deno.mkdir(profiles);
      await Deno.mkdir(homes);
      // A profile created before its genesis could name its root, on one
      // server, and its creator's record of the root, on another.
      const key = await Identity.generate();
      const creator = await Identity.generate();
      const space = key.did();
      await commitTo(profiles, space, {
        spaceKind: "profile",
        operations: [{
          op: "set",
          id: `of:${space}`,
          value: { value: { [space]: "OWNER" } },
        }],
      });
      const delegation = await issueDelegation(key, {
        aud: creator.did(),
        sub: space,
        cmd: "/memory",
        pol: [],
      });
      // A second profile whose key issued two roots, so neither is its own.
      const twiceKey = await Identity.generate();
      const twice = twiceKey.did();
      await commitTo(profiles, twice, {
        spaceKind: "profile",
        operations: [{
          op: "set",
          id: `of:${twice}`,
          value: { value: { [twice]: "OWNER" } },
        }],
      });
      const rootOf = (key: Identity) =>
        issueDelegation(key, {
          aud: creator.did(),
          sub: key.did(),
          cmd: "/memory",
          pol: [],
        });
      const twiceRoots = [await rootOf(twiceKey), await rootOf(twiceKey)];
      await commitTo(homes, creator.did(), {
        operations: [{
          op: "set",
          id: delegationRecordId(space),
          value: {
            value: { delegations: [new FabricBytes(delegation.bytes)] },
          },
        }, {
          op: "set",
          id: delegationRecordId(twice),
          value: {
            value: {
              delegations: twiceRoots.map(({ bytes }) =>
                new FabricBytes(bytes)
              ),
            },
          },
        }],
      });

      const first = await cf(
        argv`space record-roots ${profiles} --out ${root}/1 --before-cut-over`,
      );
      expect(first.code).toBe(0);
      expect(text(first.stdout)).toContain(`missing    ${space}`);
      expect(text(first.stdout)).toContain(`missing    ${twice}`);
      expect(text(first.stdout)).toContain("found      0 root delegation(s)");
      const second = await cf(
        argv`space record-roots ${homes} --in ${root}/1 --out ${root}/2 --before-cut-over --json`,
      );
      expect(second.code).toBe(0);
      expect(JSON.parse(second.stdout.join("\n"))).toMatchObject({
        recorded: [],
        found: 3,
      });
      // A run whose result could not be written records nothing.
      for (
        const [out, reason] of [
          [`${root}/1`, "--out never overwrites"],
          [`${root}/nowhere/3`, "is not in a directory that exists"],
        ]
      ) {
        const unwritable = await cf(
          argv`space record-roots ${profiles} --in ${root}/2 --out ${out} --before-cut-over`,
        );
        expect(unwritable.code).not.toBe(0);
        expect(text(unwritable.stderr)).toContain(reason);
      }
      // A run not told the deployment is before cut-over records nothing.
      const unstated = await cf(
        argv`space record-roots ${profiles} --in ${root}/2 --json`,
      );
      expect(unstated.code).not.toBe(0);
      expect(text(unstated.stderr)).toContain("--before-cut-over");
      const third = await cf(
        argv`space record-roots ${profiles} --in ${root}/2 --before-cut-over`,
      );
      expect(third.code).toBe(0);
      expect(text(third.stdout)).toContain(
        `recorded   ${space} ${delegation.cid}`,
      );
      expect(text(third.stdout)).toContain(`ambiguous  ${twice}`);
      expect(text(third.stdout)).not.toContain("missing ");

      // A file no run wrote is refused.
      await Deno.writeTextFile(`${root}/bogus`, "not a file --out wrote");
      const refused = await cf(
        argv`space record-roots ${homes} --in ${root}/bogus --before-cut-over`,
      );
      expect(refused.code).not.toBe(0);
      expect(text(refused.stderr)).toContain("is not a file --out wrote");
      // So is a DAG-CBOR file of another shape.
      await Deno.writeFile(`${root}/shape`, encodeDagCbor({ roots: 1 }));
      const misshapen = await cf(
        argv`space record-roots ${homes} --in ${root}/shape --before-cut-over`,
      );
      expect(misshapen.code).not.toBe(0);
      expect(text(misshapen.stderr)).toContain("is not a file --out wrote");
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});
