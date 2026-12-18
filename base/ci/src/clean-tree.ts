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
 * The tracked files a lane changed, from the checkout's state before its
 * batches and after them: those whose status entry appeared, went or
 * changed, or, where the statuses agree and what the files hold does not,
 * every file the status names. Empty when the lane changed nothing.
 */
export function changedSince(
  before: CheckoutState,
  after: CheckoutState,
): string[] {
  if (before.status === after.status && before.diff === after.diff) return [];
  const was = new Set(statusEntries(before.status));
  const is = new Set(statusEntries(after.status));
  const moved = [...was.symmetricDifference(is)];
  const paths = (moved.length > 0 ? moved : [...is]).flatMap(pathsOf);
  return [...new Set(paths)].sort();
}
