// `cf space` — the commands that act on a space.
//
// The noun is what the verb acts on, rather than what it ranges over.
// `create` makes a new space on a running server; `recreate-root` rebuilds a
// space's root pattern against one; `clone`, `verify`, `reset` and `fingerprint` work
// on the same space as a store on disk. Both are the space, reached at
// different moments in its life, which is what puts them under one noun.
//
// The rehearsal-clone workflow those four serve is in
// docs/plans/space-clone-rehearsal.md: make a writable copy of a real space,
// run a migration against it, judge the result, reset, repeat.
//
// `verify` and `reset` take a clone directory rather than a space, because a
// rehearsal copy is identified by where it was written. The noun does not
// resolve that: their argument names the copy, not the space it is a copy of.
//
// Why `inspect` stays a separate noun when it also acts on a store: that split
// is contract, not noun. `inspect` is read-only — it explains, it never
// reproduces or replays — and that boundary is what makes it trustworthy. A
// clone exists precisely to be written to. One object, two nouns, kept apart
// by what each promises about it rather than by what each addresses.
//
// Acquiring the snapshot stays manual for production, by design: the dump
// endpoint is hard-off there (see memory-dump-policy.ts) and a whole-space dump
// is a confidentiality decision, not an ergonomics one. `--from` therefore takes
// a file an operator already has (typically `VACUUM INTO` server-side, then
// scp), or an https URL (the S3 hop the July rehearsal used to share one
// snapshot across operators).

import { Command, ValidationError } from "@cliffy/command";
import { basename, dirname, resolve, toFileUrl } from "@std/path";
import {
  configuredStorePath,
  resolveMemoryEngineStoreRootUrl,
} from "@commonfabric/memory/v2/storage-path";
import {
  CompactionRefused,
  compactStore,
  formatCompactionReport,
  formatCompactionRun,
  planCompaction,
  storeSchemaRefusals,
} from "@commonfabric/memory/v2/compact";
import {
  discardReap,
  formatReapPlan,
  formatReapRun,
  liveCellDatabases,
  planReap,
  publishReap,
  ReapRefused,
  type ReapRun,
  refuseUnmigratedStore,
  stageReap,
} from "@commonfabric/memory/v2/reap";
import type { CellScope } from "@commonfabric/memory/v2";
import { backfillRootDelegations } from "@commonfabric/memory/v2/root-delegation-backfill";
import {
  type DagCborValue,
  decodeDagCbor,
  encodeDagCbor,
  isDagCborMap,
} from "@commonfabric/identity/dag-cbor";
import { isDID } from "@commonfabric/identity/did";
import { delegationRecordId } from "@commonfabric/runner";
import {
  clonePaths,
  contentFingerprint,
  createClone,
  formatCompactionVerification,
  openSpace,
  resetClone,
  resolveSpace,
  verifyClone,
  verifyCompaction,
  verifyReap,
  type VerifyResult,
} from "@commonfabric/state-inspector";

import { buildSpaceInviteCommand } from "./space-invites.ts";
import { hasJsonArgument } from "../lib/json-output.ts";
import { shellQuote } from "../lib/shell-quote.ts";
import {
  buildCreateSpaceCommand,
  buildDeleteSpaceCommand,
  buildRecreateRootCommand,
} from "./piece.ts";

function out(json: boolean, data: unknown, render: () => void): void {
  if (json) console.log(JSON.stringify(data, null, 2));
  else render();
}

/**
 * Store directories a clone must never be written into: whatever the
 * environment says a local server is serving. Explicit paths, not a guess about
 * what looks like production.
 */
function liveStoreDirs(): string[] {
  const dirs: string[] = [];
  const memoryDir = Deno.env.get("MEMORY_DIR");
  if (memoryDir) dirs.push(configuredStorePath(memoryDir));
  const dbPath = Deno.env.get("DB_PATH");
  if (dbPath) dirs.push(dbPath.replace(/\/[^/]*$/, ""));
  // The toolshed's default when neither is set is `./cache/memory/` relative to
  // its working directory; a clone landing there would be served unintentionally.
  dirs.push(`${Deno.cwd()}/cache/memory`);
  return dirs;
}

/**
 * Refuse a store path inside a directory a local server serves: the same rail
 * `cf space clone` applies to its destination, for the one `cf space` command
 * that rewrites a store's rows. A laptop mistake, not a host one; on the host
 * the rule is that the owning instance is stopped first.
 */
function assertNotLiveStore(path: string, role: "store" | "result"): void {
  // The result must not exist yet — not as a file, not as a symlink whose
  // target does not exist either, which `VACUUM INTO` would write through —
  // so it is placed by its directory, resolved through symlinks as the
  // server would. The store is resolved by itself.
  let real: string;
  if (role === "result") {
    let present = false;
    try {
      Deno.lstatSync(path);
      present = true;
    } catch {
      // Nothing there, which is what a result path must be.
    }
    if (present) {
      throw new ValidationError(
        `${path} exists; the result is never overwritten.`,
      );
    }
  }
  try {
    real = role === "store"
      ? Deno.realPathSync(path)
      : `${Deno.realPathSync(dirname(path))}/${basename(path)}`;
  } catch {
    throw new ValidationError(
      role === "store"
        ? `no store at ${path}`
        : `the directory of ${path} does not exist`,
    );
  }
  for (const dir of liveStoreDirs()) {
    let liveDir: string;
    try {
      liveDir = Deno.realPathSync(dir);
    } catch {
      continue;
    }
    if (real === liveDir || real.startsWith(`${liveDir}/`)) {
      throw new ValidationError(
        `refusing to ${
          role === "store" ? "compact" : "write the result to"
        } ${path}: it is inside ${dir}, which a local server serves. ` +
          `Compact a copy of the backup, never a served file, and write the ` +
          `result beside it.`,
      );
    }
  }
}

/**
 * Reject a snapshot URL that would put a whole space on the wire in the clear.
 *
 * A snapshot is the entire contents of a space — the same confidentiality
 * judgment that keeps the dump endpoint hard-off in production — so plaintext
 * transport is refused rather than merely discouraged in the help text.
 * Loopback is the exception: it never leaves the machine, and the tests serve
 * fixtures over it.
 */
function assertConfidentialTransport(url: string): void {
  const parsed = new URL(url);
  if (parsed.protocol === "https:") return;
  const loopback = parsed.hostname === "127.0.0.1" ||
    parsed.hostname === "::1" || parsed.hostname === "localhost";
  if (parsed.protocol === "http:" && loopback) return;
  throw new ValidationError(
    `refusing to download a snapshot over ${parsed.protocol}//: a whole-space ` +
      `snapshot is the entire contents of the space. Use https, or copy the ` +
      `file down yourself and pass a path.`,
  );
}

/**
 * How many redirects to follow. A cycle guard, not a retry budget: each hop is
 * a different URL, and a server that keeps redirecting is misconfigured rather
 * than slow.
 */
const MAX_REDIRECTS = 5;

/**
 * `fetch`, checking the transport of EVERY hop.
 *
 * `fetch` follows redirects itself and reports only the final response, so
 * validating the URL an operator typed proves nothing about where the bytes
 * came from: an https URL that 302s to plaintext http would put the whole space
 * on the wire in the clear, having passed the check. Following by hand is the
 * only way the refusal can cover the request that actually carries the body.
 */
async function fetchFollowingRedirects(url: string): Promise<Response> {
  let current = url;
  for (let hop = 0;; hop++) {
    assertConfidentialTransport(current);
    const response = await fetch(current, { redirect: "manual" });
    const location = response.headers.get("location");
    const redirected = response.status >= 300 && response.status < 400 &&
      location !== null;
    if (!redirected) return response;
    await response.body?.cancel();
    if (hop === MAX_REDIRECTS) {
      throw new Error(
        `could not download ${url}: more than ${MAX_REDIRECTS} redirects.`,
      );
    }
    // Resolve against the current URL: a `Location` may be relative.
    current = new URL(location, current).toString();
  }
}

/**
 * Download a remote snapshot to a temp file so `--from` can take a URL.
 *
 * Returns the staging directory alongside the path so the caller can remove it:
 * a real snapshot is gigabytes, and leaving one per invocation in the system
 * temp directory would be a quiet disk leak.
 *
 * Cleanup on the failure paths belongs HERE, not with the caller: once this
 * function throws it has never returned the directory, so no caller can be
 * holding a handle to remove. A stream that dies mid-download — the likeliest
 * failure at gigabyte scale, and the one a non-2xx check cannot catch — would
 * otherwise strand a partial file the size of however much arrived.
 */
async function fetchSnapshot(
  url: string,
): Promise<{ path: string; stagingDir: string }> {
  const response = await fetchFollowingRedirects(url);
  if (!response.ok || response.body === null) {
    await response.body?.cancel();
    throw new Error(`could not download ${url}: HTTP ${response.status}`);
  }
  const stagingDir = await Deno.makeTempDir({ prefix: "cf-space-clone-" });
  const path = `${stagingDir}/snapshot.sqlite`;
  try {
    const file = await Deno.open(path, { write: true, create: true });
    // `pipeTo` closes the destination on success and aborts it on failure, so
    // the handle needs no separate disposal — and must not be given one, since
    // closing an already-closed file is itself an error.
    await response.body.pipeTo(file.writable);
  } catch (error) {
    await Deno.remove(stagingDir, { recursive: true }).catch(() => {});
    throw error;
  }
  return { path, stagingDir };
}

const bytes = (n: number): string =>
  n >= 1e9 ? `${(n / 1e9).toFixed(2)} GB` : `${(n / 1e6).toFixed(1)} MB`;

/**
 * The line that says how much of the store the fingerprint could not speak for.
 *
 * Printed only when there is something to say, but never suppressed when there
 * is: a verdict computed over an unknown fraction of a space reads exactly like
 * one computed over all of it, and this is the only place that difference
 * becomes visible to an operator.
 */
function uncertaintyNote(
  unhashable: number | null | undefined,
  ambiguous: number | null | undefined,
  indent: string,
): string {
  const notes: string[] = [];
  if (unhashable) {
    notes.push(
      `${unhashable} entit${
        unhashable === 1 ? "y" : "ies"
      } could not be hashed and ` +
        `${unhashable === 1 ? "is" : "are"} absent from this verdict`,
    );
  }
  if (ambiguous) {
    notes.push(
      `${ambiguous} id(s) generated in one manifest and named in another, ` +
        `counted as generated — a change to ${
          ambiguous === 1 ? "it" : "them"
        } would not show`,
    );
  }
  return notes.map((n) => `${indent}⚠ ${n}\n`).join("");
}

/**
 * The uncertainty lines for a verify, covering BOTH sides of the comparison.
 *
 * Reporting only the working copy's counts would hide the case the diff is
 * least able to see. An entity excluded from the BASELINE is absent from the
 * "before" side, so if it is still excluded now the diff cannot compare it at
 * all and a change to it is silent — that blind spot belongs to the baseline
 * and does not show up in a working-copy count. An older clone that never
 * recorded the numbers is the same situation with the size unknown, which is a
 * weaker claim than zero and must not render as zero.
 */
function verifyUncertaintyNote(u: VerifyResult["uncertainty"]): string {
  // A clone that recorded no scheme may have had its baseline fingerprinted
  // another way, which would move the hash with no change to the content.
  const scheme = u.scheme.manifest === null
    ? `⚠ this clone predates fingerprint-scheme recording, so whether its ` +
      `BASELINE was fingerprinted the way this tool fingerprints is unknown; ` +
      `re-clone for a verdict that can say\n`
    : "";
  return exclusionNote(u) + scheme;
}

/** The unhashable and ambiguous half of {@link verifyUncertaintyNote}. */
function exclusionNote(u: VerifyResult["uncertainty"]): string {
  const working = uncertaintyNote(
    u.unhashable.working,
    u.ambiguous.working,
    "",
  );
  const { unhashable, ambiguous } = u;
  if (unhashable.manifest === null || ambiguous.manifest === null) {
    return working +
      `⚠ this clone predates uncertainty recording, so how much its BASELINE ` +
      `excluded is unknown; re-clone for a verdict that can say\n`;
  }
  const baseline = uncertaintyNote(unhashable.manifest, ambiguous.manifest, "");
  if (baseline === "") return working;
  return working +
    baseline.replace(
      /^⚠ /gm,
      "⚠ in the BASELINE: ",
    );
}

/** `--scope` as a scope kind, or a validation error naming the three. */
function parseScope(value: string | undefined): CellScope | undefined {
  if (value === undefined) return undefined;
  if (value === "space" || value === "user" || value === "session") {
    return value;
  }
  throw new ValidationError(
    `--scope takes space, user or session, not ${value}`,
  );
}

/** A duration such as `24h`, `7d`, `30m`, `90s` or `500ms`, in milliseconds. */
function parseDuration(value: string): number {
  const match = /^(\d+)(ms|s|m|h|d)$/.exec(value);
  if (match === null) {
    throw new ValidationError(
      `--keep-payloads takes a number and a unit (ms, s, m, h, d), not ${value}`,
    );
  }
  const unit = {
    ms: 1,
    s: 1000,
    m: 60_000,
    h: 3_600_000,
    d: 86_400_000,
  }[match[2]]!;
  return Number(match[1]) * unit;
}

/**
 * Reaps `store` into `options.out`, or `<store>.reaped.sqlite` beside it,
 * checks the result against the store, and reports both. A result that fails
 * its check is discarded, and the run leaves `Deno.exitCode` at 1. A test
 * passes the check as `verify`.
 */
export async function runReap(
  store: string,
  options: { out?: string; json?: boolean },
  verify: typeof verifyReap = verifyReap,
): Promise<void> {
  const result = options.out ?? `${store}.reaped.sqlite`;
  assertNotLiveStore(store, "store");
  assertNotLiveStore(result, "result");
  // The result is written to a file of the run's own and put at the
  // result path only once it has passed its check, so a result that fails
  // is never at the path, and nothing else there is removed.
  let staged;
  try {
    staged = await stageReap({ store, out: result });
  } catch (error) {
    if (error instanceof ReapRefused) {
      throw new ValidationError(error.message);
    }
    throw error;
  }
  let verification;
  let run: ReapRun | undefined;
  try {
    verification = verify({ result: staged.staged, against: store });
    if (verification.ok) run = publishReap(staged);
  } catch (error) {
    // `publishReap()` has removed what it staged; a check that threw has
    // not.
    discardReap(staged.staged);
    if (error instanceof ReapRefused) {
      throw new ValidationError(error.message);
    }
    throw error;
  }
  if (run === undefined) discardReap(staged.staged);
  const { staged: _staged, ...planned } = staged;
  // The check read the staged file, which is gone by now: the result it
  // speaks for is the one at the result path.
  const checked = { ...verification, result: staged.out };
  out(!!options.json, { ...(run ?? planned), verification: checked }, () => {
    console.log(
      run === undefined ? formatReapPlan(planned) : formatReapRun(run),
    );
    console.log("");
    console.log(formatCompactionVerification(verification));
  });
  if (run === undefined) Deno.exitCode = 1;
}

export const space = new Command()
  .name("space")
  .description(
    "Commands that act on a space: its root and home patterns, access " +
      "invitations, rehearsal clones of its store, and its deletion.",
  )
  .default("help")
  .error((error, command) => {
    if (hasJsonArgument(command.getMainCommand().getRawArgs())) throw error;
  })
  .globalOption("--json", "Output machine-readable JSON.")
  /* space clone */
  .command(
    "clone <space:string>",
    "Build a writable rehearsal clone of a space store from a snapshot.",
  )
  // `--from`/`--to` are required in substance but NOT declared `required`:
  // cliffy appends required options to the usage line, which would break the
  // repo invariant that a command's usage ends with its positional arguments
  // (see main-command.serial.test.ts). Validating here also gives a more
  // actionable message than cliffy's generic one.
  .option(
    "--from <source:string>",
    "Snapshot to clone: a .sqlite path, or an https URL to download.",
  )
  .option("--to <dir:string>", "Destination clone directory.")
  .action(async (options, spaceDid) => {
    if (!options.from) {
      throw new ValidationError(
        "--from is required: a .sqlite snapshot path, or an https URL. " +
          "For production, take one server-side with `VACUUM INTO` and copy " +
          "it down — the dump endpoint is deliberately off there.",
      );
    }
    if (!options.to) {
      throw new ValidationError(
        "--to is required: the directory to build the clone in. It must be " +
          "outside any store a local server is serving.",
      );
    }
    const remote = /^https?:\/\//.test(options.from)
      ? await fetchSnapshot(options.from)
      : undefined;

    let manifest;
    try {
      manifest = await createClone({
        source: remote?.path ?? options.from,
        space: spaceDid,
        targetDir: options.to,
        forbiddenDirs: liveStoreDirs(),
      });
    } finally {
      if (remote) {
        await Deno.remove(remote.stagingDir, { recursive: true }).catch(
          () => {},
        );
      }
    }

    // Report the RESOLVED directory, not the raw argument: the serve line below
    // has to be a valid absolute `file://` URL, and a relative `--to` would
    // otherwise print one that silently does not work when pasted.
    const targetDir = await Deno.realPath(options.to);
    const paths = clonePaths(targetDir, spaceDid);

    out(!!options.json, { manifest, paths }, () => {
      console.log(
        `cloned ${spaceDid}\n` +
          `  snapshot   ${
            bytes(manifest.snapshotBytes)
          }  ${manifest.snapshotHash}\n` +
          `  counts     ${manifest.counts.commits} commits, ` +
          `${manifest.counts.revisions} revisions, ` +
          `${manifest.counts.entities} entities\n` +
          `  content    ${manifest.fingerprint.hash}\n` +
          `             ${manifest.fingerprint.entities} entities fingerprinted, ` +
          `${manifest.fingerprint.excludedGenerated} generated cells excluded\n` +
          uncertaintyNote(
            manifest.fingerprint.unhashable,
            manifest.fingerprint.ambiguous,
            "             ",
          ) +
          `  working    ${paths.workingPath}\n\n` +
          // HOST is pinned to loopback: the toolshed defaults to 0.0.0.0, and a
          // clone keeps the source space's DID, so a clone bound to every
          // interface is a second store answering to production's identity on
          // the network. The port offset separates it from a local production
          // server; only the host binding keeps it off the network entirely.
          // The release time states the checkout as released now: a piece
          // following a `system:` origin records the release it adopted, and
          // takes an answer stating no time as an earlier one, which it does
          // not adopt while its running pattern loads.
          `serve it (NOT the live store — note the host and port):\n` +
          `  HOST=127.0.0.1 MEMORY_DIR=${
            shellQuote(toFileUrl(`${targetDir}/`).href)
          } ` +
          `TOOLSHED_RELEASED_AT="$(date -u '+%Y-%m-%dT%H:%M:%SZ')" ` +
          `./scripts/start-local-dev.sh --port-offset 10\n\n` +
          `then, per attempt (stop the server before resetting — a reset ` +
          `cannot reach a process that already holds the store open):\n` +
          `  cf space verify ${shellQuote(targetDir)}\n` +
          `  cf space reset  ${shellQuote(targetDir)}`,
      );
    });
  })
  /* space verify */
  .command(
    "verify <dir:string>",
    "Check a clone against its manifest: baseline intact, content unchanged.",
  )
  .option(
    "--expect-migration",
    "A migration was just run, so content is EXPECTED to differ: exit nonzero " +
      "only on a corrupted baseline or removed entities. Without it, any change " +
      "at all fails — which is right for checking an untouched clone, and wrong " +
      "as a rehearsal gate.",
  )
  .action(async (options, dir) => {
    const result = await verifyClone(dir);
    out(!!options.json, result, () => {
      const { counts, fingerprint, diff } = result;
      const kinds = (m: Record<string, number>) =>
        Object.entries(m).sort((a, b) => b[1] - a[1])
          .map(([k, n]) => `${n} ${k}`).join(", ") || "none";
      console.log(
        `baseline   ${result.baselineIntact ? "intact" : "CORRUPTED"}\n` +
          `removed    ${diff.removed}${
            diff.removed > 0 ? `  ← ${kinds(diff.removedByKind)}` : ""
          }\n` +
          `changed    ${diff.changed}${
            diff.changed > 0 ? `  (${kinds(diff.changedByKind)})` : ""
          }\n` +
          `added      ${diff.added}\n` +
          (diff.reclassifiedGenerated > 0
            ? `generated  ${diff.reclassifiedGenerated} reclassified — in ` +
              `both stores, excluded here, not removed\n`
            : "") +
          `content    ${fingerprint.match ? "unchanged" : "CHANGED"}\n` +
          `commits    ${counts.manifest.commits} → ${counts.working.commits}\n` +
          `revisions  ${counts.manifest.revisions} → ${counts.working.revisions}\n` +
          verifyUncertaintyNote(result.uncertainty) +
          `\n` +
          (!result.baselineIntact
            ? "BASELINE CORRUPTED — the pristine snapshot no longer matches the " +
              "manifest; do not reset to it."
            : diff.removed > 0
            ? "ENTITIES REMOVED — durable content was destroyed. This is the " +
              "unambiguous failure; investigate before doing anything else."
            : fingerprint.match
            ? "OK — nothing moved."
            : "CHANGED, nothing removed. After a schema migration this is the " +
              "EXPECTED result: every piece's result value is rewritten, so the " +
              "fingerprint cannot match. Confirm the changes are confined to " +
              "pieces and their derived cells, then check authored content " +
              "(titles, bodies, comments) separately — the fingerprint alone " +
              "cannot tell you it survived."),
      );
    });
    // Which verdict applies depends on whether a migration was expected, and
    // only the caller knows that — a hash cannot tell a rewritten result from a
    // clobbered one. Default strict (catches an accidental clobber);
    // --expect-migration gates on removal instead, so a rehearsal script does
    // not treat every successful migration as a failure.
    //
    // A failed verification is a RESULT, not a usage error: the report above is
    // what a script or an operator reads, so exit without cliffy's usage help.
    const passed = options.expectMigration
      ? result.okAfterMigration
      : result.ok;
    if (!passed) Deno.exit(1);
  })
  /* space reset */
  .command(
    "reset <dir:string>",
    "Restore the working copy from the pristine snapshot, discarding the attempt.",
  )
  .action(async (options, dir) => {
    const { manifest: before, removedStores, removedCellDatabases } =
      await resetClone(dir);
    const after = await verifyClone(dir);
    out(
      !!options.json,
      { manifest: before, removedStores, removedCellDatabases, verify: after },
      () => {
        console.log(
          `reset ${before.space} to its baseline (${before.createdAt})\n` +
            `  commits back to ${after.counts.working.commits}\n` +
            `  content  ${
              after.fingerprint.match ? "matches baseline" : "STILL DIFFERS"
            }` +
            (removedStores.length === 0
              ? ""
              : `\n  removed  ${removedStores.length} store(s) the attempt created for other spaces:\n` +
                removedStores.map((space) => `           ${space}`).join(
                  "\n",
                )) +
            (removedCellDatabases.length === 0
              ? ""
              : `\n  removed  ${removedCellDatabases.length} cell database(s) the attempt created`),
        );
      },
    );
    if (!after.ok) Deno.exit(1);
  })
  /* space fingerprint */
  .command(
    "fingerprint <space:string>",
    "Content fingerprint of a store — the durable-content half of `verify`, " +
      "runnable against any space (a clone, a snapshot, or a local store).",
  )
  .option(
    "--include-generated",
    "Include compiler-generated internal cells. They rotate on every pattern " +
      "update by design, so this answers 'what moved at all?', not 'did " +
      "content survive?'.",
  )
  .option("--per-entity", "List every entity hash, not just the roll-up.")
  .action(async (options, token) => {
    const db = openSpace(await resolveSpace(token));
    try {
      const report = contentFingerprint(db, {
        includeGenerated: options.includeGenerated,
      });
      out(!!options.json, report, () => {
        console.log(
          `${report.hash}\n` +
            `${report.entities} entities fingerprinted, ` +
            `${report.excludedGenerated} generated cells excluded`,
        );
        if (report.ambiguous.length > 0) {
          console.log(
            `\nnote: ${report.ambiguous.length} id(s) are generated in one ` +
              `manifest and named in another; counted as generated.`,
          );
        }
        if (report.unhashable.length > 0) {
          console.log(
            `\nnote: ${report.unhashable.length} entit(ies) could not be ` +
              `hashed and are absent from the roll-up:`,
          );
          for (const u of report.unhashable.slice(0, 10)) {
            console.log(`  ${u.id}: ${u.reason}`);
          }
        }
        if (options.perEntity) {
          for (const e of report.perEntity) {
            console.log(
              `${e.hash ?? "(no value)"}\t${e.kind}\t${e.id}\t(${e.scope})`,
            );
          }
        }
      });
    } finally {
      db.close();
    }
  })
  /* space compact */
  .command(
    "compact <store:string>",
    "Compact a space store's history: materialize each selected instance's " +
      "base at the cut, delete the rows behind it, hollow old commit payloads, " +
      "and write the result with VACUUM INTO. The one `cf space` command that " +
      "rewrites a store's rows. --dry-run reports without writing; --verify " +
      "checks a result against the backup it came from " +
      "(docs/plans/compact-space.md).",
  )
  .option(
    "--documents <prefix:string>",
    "Instances whose id starts with the prefix (of:, computed:, cid:). " +
      "Repeatable. The ACL document is never selected.",
    { collect: true },
  )
  .option(
    "--scope <scope:string>",
    "Restrict the selection to one scope kind: space, user or session.",
  )
  .option(
    "--before-seq <seq:integer>",
    "Rows below this seq are candidates; the oldest kept row becomes the base.",
  )
  .option(
    "--before <timestamp:string>",
    "The same, as a UTC timestamp in the store's own format " +
      "(YYYY-MM-DD HH:MM:SS, no other spelling), resolved to the newest " +
      "commit created before it.",
  )
  .option(
    "--keep-last <n:integer>",
    "Keep the newest n rows of every instance.",
  )
  .option(
    "--keep-payloads <duration:string>",
    "Commits created within this window of the newest client commit keep " +
      "their payload: a number and a unit, such as 24h, 7d or 30m. Outside " +
      "it a payload is hollowed unless its seq is 1, an op_* row references " +
      "it, or it is a compaction commit.",
    { default: "24h" },
  )
  .option("--dry-run", "Compute and report; write nothing.")
  .option(
    "--out <path:string>",
    "Where VACUUM INTO writes the result; <store>.compacted.sqlite beside " +
      "the source by default. Never overwritten.",
  )
  .option(
    "--verify",
    "Verify <store>, a compacted result, against the backup named by " +
      "--against: integrity, heads, rows, every document through the " +
      "inspector's replay, the fingerprint, the hollowed payloads, the " +
      "genesis receipt. Exits nonzero when a check fails.",
  )
  .option(
    "--against <backup:string>",
    "With --verify: the store the result was compacted from.",
  )
  .option(
    "--verify-sample <n:integer>",
    "With --verify: reconstruct every n-th document and check every n-th " +
      "hollowed payload only, and skip the fingerprint: a quick pass during " +
      "rehearsal, and a weaker claim.",
  )
  .action(async (options, store) => {
    if (options.verify) {
      if (!options.against) {
        throw new ValidationError(
          "--verify needs --against <backup>: the store the result was compacted from.",
        );
      }
      for (const path of [store, options.against]) {
        try {
          Deno.statSync(path);
        } catch {
          throw new ValidationError(`no store at ${path}`);
        }
      }
      const verification = verifyCompaction({
        result: store,
        against: options.against,
        ...(options.verifySample === undefined
          ? {}
          : { sample: options.verifySample }),
      });
      out(!!options.json, verification, () => {
        console.log(formatCompactionVerification(verification));
      });
      // A failed verification is a RESULT, not a usage error, as with
      // `cf space verify`: the report is what the operator reads.
      if (!verification.ok) Deno.exit(1);
      return;
    }
    const prefixes = options.documents ?? [];
    if (prefixes.length === 0) {
      throw new ValidationError(
        "--documents <prefix> names what to compact (of:, computed:, cid:); " +
          "there is no implicit everything.",
      );
    }
    const scope = parseScope(options.scope);
    const keepPayloadsMs = parseDuration(options.keepPayloads);
    try {
      Deno.statSync(store);
    } catch {
      throw new ValidationError(`no store at ${store}`);
    }
    const selection = { prefixes, ...(scope === undefined ? {} : { scope }) };
    const cut = {
      ...(options.beforeSeq === undefined
        ? {}
        : { beforeSeq: options.beforeSeq }),
      ...(options.before === undefined ? {} : { before: options.before }),
      ...(options.keepLast === undefined ? {} : { keepLast: options.keepLast }),
    };
    if (options.dryRun) {
      // The inspector's read-only opener, which also shims `scope_key` onto
      // a store from before that column existed, so the planner's reads of
      // it hold on every store the server ever wrote.
      const space = openSpace(store);
      try {
        let report;
        try {
          report = planCompaction(space.db, { selection, cut, keepPayloadsMs });
        } catch (error) {
          // The planner refuses an option it cannot read as intended, by
          // name; that is a usage error here.
          if (error instanceof TypeError) {
            throw new ValidationError(error.message);
          }
          throw error;
        }
        // The schema preflight a run makes, so the dry run says whether the
        // store is one a run would write at all.
        const schema = await storeSchemaRefusals(space.db);
        const schemaLine = schema.length === 0
          ? "schema     current; a run would open this store without migrating it"
          : `schema     REFUSED: ${schema.join("; ")}`;
        out(!!options.json, { ...report, schema }, () => {
          console.log(formatCompactionReport(report));
          console.log(schemaLine);
        });
      } finally {
        space.close();
      }
      return;
    }
    assertNotLiveStore(store, "store");
    assertNotLiveStore(options.out ?? `${store}.compacted.sqlite`, "result");
    try {
      let planned = false;
      const run = await compactStore({
        store,
        ...(options.out === undefined ? {} : { out: options.out }),
        selection,
        cut,
        keepPayloadsMs,
        onProgress: (progress) => {
          // The plan is printed before the first write, as the dry run
          // prints it; progress goes to stderr so --json stays one document.
          if (progress.phase === "planned" && !options.json) {
            console.log(formatCompactionReport(progress.report));
            console.log("");
            planned = true;
          } else if (
            progress.phase === "instance" &&
            (progress.completed % 10_000 === 0 ||
              progress.completed === progress.of)
          ) {
            console.error(
              `  compacted ${progress.completed} of ${progress.of} instances`,
            );
          } else if (progress.phase === "hollowing") {
            console.error(
              `  hollowed through seq ${progress.completed} of ${progress.of}`,
            );
          } else if (progress.phase === "vacuum") {
            console.error(`  writing ${progress.out}`);
          }
        },
      });
      out(!!options.json, run, () => {
        if (planned) console.log("");
        console.log(formatCompactionRun(run));
      });
    } catch (error) {
      if (error instanceof CompactionRefused || error instanceof TypeError) {
        throw new ValidationError(error.message);
      }
      throw error;
    }
  })
  /* space reap */
  .command(
    "reap <store:string>",
    "Reap a deleted space's store: keep the deletion commit and what it " +
      "needs to stand, remove everything else, and write the result fresh " +
      "with VACUUM INTO, checked against the store before it is reported. " +
      "The store, a copy of the space's backup, is only read. --dry-run " +
      "reports without writing (docs/specs/random-space-identities.md, " +
      '"Reaping a deleted space").',
  )
  .option("--dry-run", "Report what would be kept and removed; write nothing.")
  .option(
    "--live <path:string>",
    "With --dry-run, the space's live store: name the cell databases beside " +
      "it the install moves, which are none when another store there shares " +
      "their prefix.",
    { depends: ["dry-run"] },
  )
  .option(
    "--out <path:string>",
    "Where the result is written; <store>.reaped.sqlite beside the source " +
      "by default. Never overwritten.",
  )
  .action(async (options, store) => {
    try {
      Deno.statSync(store);
    } catch {
      throw new ValidationError(`no store at ${store}`);
    }
    if (options.dryRun) {
      const space = openSpace(store);
      try {
        let plan;
        let cells;
        try {
          // The plan reads columns a store from before a migration lacks,
          // so the refusal a run would give comes first.
          await refuseUnmigratedStore(space.db);
          plan = planReap(space.db);
          cells = options.live === undefined
            ? undefined
            : liveCellDatabases(plan, options.live);
        } catch (error) {
          if (error instanceof ReapRefused) {
            throw new ValidationError(error.message);
          }
          throw error;
        }
        // The install moves the cell databases by their prefix, which would
        // take another space's along with the deleted one's when that space's
        // prefix is the same, so then it moves none.
        const moved = cells === undefined || cells.sharedWith.length > 0
          ? []
          : cells.files;
        out(
          !!options.json,
          cells === undefined
            ? plan
            : { ...plan, cellDatabases: moved, sharedWith: cells.sharedWith },
          () => {
            console.log(formatReapPlan(plan));
            if (cells !== undefined && cells.sharedWith.length > 0) {
              console.log(
                `cell files none moved: the prefix ` +
                  `${plan.cellDatabaseFilePrefix} is shared with the store of ` +
                  `${cells.sharedWith.join(", ")}, so which files are whose ` +
                  "cannot be told by name",
              );
            } else if (cells !== undefined) {
              console.log(
                `cell files ${moved.length === 0 ? "none" : moved.join(" ")}`,
              );
            }
            console.log(
              "schema     current; a run would read this store as it is",
            );
          },
        );
      } finally {
        space.close();
      }
      return;
    }
    return runReap(store, options);
  })
  /* space record-roots */
  .command(
    "record-roots <store...:string>",
    "Record the root delegation of every space in the memory stores (each a " +
      "directory of space stores, as MEMORY_DIR names one) that owns itself " +
      "and records none yet, from the delegation records the stores hold. A " +
      "memory server may run on the stores meanwhile. A space whose record " +
      "is on another server is recorded across runs exchanging --out and " +
      '--in files (docs/specs/profile-delegation.md, "The root delegation ' +
      'is recorded").',
  )
  .option(
    "--in <path:string>",
    "A file another run wrote with --out: its root delegations are recorded " +
      "where their spaces are held here, and the records of its missing " +
      "spaces are looked for. May be given more than once.",
    { collect: true },
  )
  .option(
    "--out <path:string>",
    "Write the root delegations found and the spaces still missing one, as a " +
      "DAG-CBOR map of `roots` (their bytes) and `missing` (their DIDs), for " +
      "a run on another server. Never overwritten.",
  )
  .option(
    "--before-cut-over",
    "State that the deployment has not passed the post-quantum identity " +
      "cut-over, after which a root delegation, signed with an Ed25519 key " +
      "alone, no longer counts. Without it the command records nothing.",
  )
  .option("--json", "Print the result as JSON.")
  .action(async (options, ...stores) => {
    if (options.beforeCutOver !== true) {
      throw new ValidationError(
        "record-roots records root delegations only before cut-over: " +
          "give --before-cut-over to state that the deployment has not passed it",
      );
    }
    // Checked before anything is recorded, so that a run whose result cannot
    // be written records nothing it could not report.
    const unwritable = options.out === undefined
      ? undefined
      : newFileProblem(options.out);
    if (unwritable !== undefined) throw new ValidationError(unwritable);
    const inputs = (options.in ?? []).map((path) => {
      const bytes = Deno.readFileSync(path);
      let value: DagCborValue;
      try {
        value = decodeDagCbor(bytes);
      } catch {
        throw new ValidationError(`${path} is not a file --out wrote`);
      }
      const roots = isDagCborMap(value) ? value.roots : undefined;
      const missing = isDagCborMap(value) ? value.missing : undefined;
      if (
        !Array.isArray(roots) || !Array.isArray(missing) ||
        !roots.every((bytes) => bytes instanceof Uint8Array) ||
        !missing.every(isDID)
      ) {
        throw new ValidationError(`${path} is not a file --out wrote`);
      }
      return { roots, missing };
    });
    const result = await backfillRootDelegations({
      stores: stores.map((store) =>
        resolveMemoryEngineStoreRootUrl(
          toFileUrl(`${Deno.realPathSync(store)}/`),
          { singleFileMode: false },
        )
      ),
      recordId: delegationRecordId,
      beforeCutOver: true,
      roots: inputs.flatMap(({ roots }) => roots),
      lookFor: inputs.flatMap(({ missing }) => missing),
    });
    if (options.out !== undefined) {
      Deno.writeFileSync(
        options.out,
        encodeDagCbor({ roots: result.found, missing: result.missing }),
        { createNew: true },
      );
    }
    out(!!options.json, {
      recorded: result.recorded,
      missing: result.missing,
      ambiguous: result.ambiguous,
      found: result.found.length,
    }, () => {
      for (const { space, cid } of result.recorded) {
        console.log(`recorded   ${space} ${cid}`);
      }
      for (const space of result.missing) console.log(`missing    ${space}`);
      for (const space of result.ambiguous) {
        console.log(`ambiguous  ${space}`);
      }
      console.log(`found      ${result.found.length} root delegation(s)`);
    });
  })
  /* space create */
  .command("create", buildCreateSpaceCommand("space create"))
  /* space delete */
  .command("delete", buildDeleteSpaceCommand("space delete"))
  /* space recreate-root */
  .command(
    "recreate-root",
    buildRecreateRootCommand("space recreate-root"),
  )
  .command("invite", buildSpaceInviteCommand());

/**
 * Why a new file cannot be written at `path`, which `cf space record-roots
 * --out` names, or `undefined` when one can.
 */
function newFileProblem(path: string): string | undefined {
  try {
    Deno.lstatSync(path);
    return `${path} exists, and --out never overwrites`;
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  try {
    if (Deno.statSync(dirname(resolve(path))).isDirectory) return undefined;
  } catch (error) {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  return `${path} is not in a directory that exists`;
}
