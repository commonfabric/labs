/**
 * Whether a lane's batches left the checkout's tracked files as they found
 * them.
 *
 * A test run reads the checkout and writes nothing into it. A test that
 * writes into a tracked file, or a program that rewrites a lockfile it was
 * not told to hold, makes the next person's `git add -A` commit the churn,
 * and no test of its own fails for it. So a lane looks at the checkout
 * before it opens its capabilities and again once its batches have ended
 * and its capabilities have closed, and fails, naming each file, when the
 * two differ. It compares with what it found rather than with the commit,
 * so a checkout that was changed before the lane began is no failure of
 * the lane's. Untracked files are not asked about: a lane writes build
 * output and caches the repository's ignore rules need not name.
 *
 * Nothing can ask a lane to run this, so it records nothing
 * (`docs/specs/test-records.md`): its verdict is the lane's.
 */

/** What git says of a checkout's tracked files at one moment. */
export interface CheckoutState {
  /** What `CHECKOUT_STATUS` prints. */
  status: string;

  /** What `CHECKOUT_DIFF` prints. */
  diff: string;
}

/** Which tracked files differ from the commit, and how. */
export const CHECKOUT_STATUS = [
  "status",
  "--porcelain=v1",
  "-z",
  "--untracked-files=no",
] as const;

/** What the tracked files that differ from the commit hold. */
export const CHECKOUT_DIFF = ["diff", "HEAD", "--binary"] as const;

/**
 * The entries of what `CHECKOUT_STATUS` printed, each its two status
 * letters, a space and a path, with a rename's or a copy's source path,
 * which follows as an entry of its own, joined to it.
 */
export function statusEntries(status: string): string[] {
  const fields = status.split("\0").filter((field) => field !== "");
  const entries: string[] = [];
  for (let at = 0; at < fields.length; at++) {
    const field = fields[at]!;
    const moved = /^[RC]|^.[RC]/.test(field) && at + 1 < fields.length;
    entries.push(moved ? `${field}\0${fields[++at]}` : field);
  }
  return entries;
}

/** The paths an entry of `statusEntries` names, a moved file's both. */
function pathsOf(entry: string): string[] {
  return entry.slice(3).split("\0");
}

/**
 * What `CHECKOUT_DIFF` printed, file by file: each file's part, keyed by its
 * header line, `diff --git a/<path> b/<path>`.
 */
function diffParts(diff: string): Map<string, string> {
  const parts = new Map<string, string>();
  for (const part of diff.split(/^(?=diff --git )/m)) {
    if (part.startsWith("diff --git ")) parts.set(part.split("\n")[0]!, part);
  }
  return parts;
}

/**
 * The tracked files a lane changed, from the checkout's state before its
 * batches and after them: those whose status entry appeared, went or
 * changed, and those whose part of the diff changed. Empty when the lane
 * changed nothing. A part of the diff whose header names no file of either
 * status names every file the status names after the lane.
 */
export function changedSince(
  before: CheckoutState,
  after: CheckoutState,
): string[] {
  if (before.status === after.status && before.diff === after.diff) return [];
  const was = statusEntries(before.status);
  const is = statusEntries(after.status);
  const paths = new Set(
    [...new Set(was).symmetricDifference(new Set(is))].flatMap(pathsOf),
  );
  const named = [...was, ...is].flatMap(pathsOf);
  const then = diffParts(before.diff);
  const now = diffParts(after.diff);
  for (const header of new Set([...then.keys(), ...now.keys()])) {
    if (then.get(header) === now.get(header)) continue;
    const owners = named.filter((path) => header.endsWith(` b/${path}`));
    for (const path of owners.length > 0 ? owners : is.flatMap(pathsOf)) {
      paths.add(path);
    }
  }
  // What the files hold moved, in a diff that has no part per file.
  if (paths.size === 0) {
    for (const path of is.flatMap(pathsOf)) paths.add(path);
  }
  return [...paths].sort();
}
