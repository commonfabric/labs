/** Finds the commit that made a benchmark slower, by timing versions between. */

/** Times versions. */
export interface Timer {
  /**
   * How much of the slowdown a version has, for each measure that grew too much:
   * 0 is as fast as the accepted version, and 1 is as slow as the slow one.
   * Throws when the version cannot be timed.
   */
  slowness(commit: string): Promise<number[]>;

  /** Tells whether there is time for a version. */
  hasTime(commit: string): boolean;
}

/** Tells whether a version is nearer to the slow version than to the fast one. */
const isSlow = (slowness: number) => slowness > 0.5;

/** The commits that can hold the cause of a slowdown. */
export interface Cause {
  /** The newest commit known to be fast. */
  after: string;

  /** The commits after it, up to the oldest known to be slow, oldest first. */
  commits: string[];

  /**
   * Why the cause is not known to be one commit, when the search stopped early
   * or its result was not confirmed.
   */
  unresolved?: string;
}

/** What a search starts from. */
export interface Range {
  /** The accepted version, which is fast. */
  accepted: string;

  /** The commits after the accepted version, oldest first. The last is slow. */
  commits: string[];

  /** The version of the last passing night, which is timed first. */
  passed?: string;
}

/** Why a commit is not confirmed as the cause. */
interface Doubt {
  reason: string;

  /** Whether the second timings disagree with the search. */
  differs: boolean;
}

/**
 * Times `commit` and the version before it, `parent`, once more. Returns why
 * they do not confirm that `commit` is the cause, or `undefined` if they do.
 * The cause makes a fast version slow, and adds at least half of the slowdown.
 * When several small slowdowns add up, no commit does.
 */
async function doubt(
  parent: string,
  commit: string,
  { slowness, hasTime }: Timer,
): Promise<Doubt | undefined> {
  const found = `The search ended at ${commit.slice(0, 12)}, but `;
  const timings: number[][] = [];
  for (const version of [parent, commit]) {
    if (!hasTime(version)) {
      return {
        reason: found + "no time was left to confirm it.",
        differs: false,
      };
    }
    try {
      timings.push(await slowness(version));
    } catch (error) {
      console.error(error);
      return {
        reason: found + `${version.slice(0, 12)} could not be timed again.`,
        differs: false,
      };
    }
  }
  const [before, after] = timings;
  const percent = (values: number[]) =>
    values.map((value) => `${Math.round(value * 100)}%`).join(" and ");
  console.log(
    `Timed again, ${parent} has ${percent(before)} of the slowdown, and ` +
      `${commit} has ${percent(after)}.`,
  );
  const isCause = !before.some(isSlow) &&
    after.some((value, i) => isSlow(value) && value - before[i] >= 0.5);
  if (!isCause) {
    return {
      reason: found + "a second timing did not show that it caused most of " +
        "the slowdown.",
      differs: true,
    };
  }
}

/**
 * Halves the range until one commit is left, with the timings of `search`. The
 * timings of `check`, which are taken anew, must then confirm this commit. If they
 * disagree, the cause is the whole range. If they cannot be taken, the cause is
 * the commit, and `unresolved` says that it is not confirmed.
 */
export async function findCause(
  { accepted, commits, passed }: Range,
  search: Timer,
  check: Timer,
): Promise<Cause> {
  if (!commits.length) {
    throw new Error("No commits follow the accepted version");
  }
  // `commits[fast]` is fast and `commits[slow]` is slow. The accepted version
  // is at index -1.
  let fast = -1, slow = commits.length - 1;
  let next = passed === undefined ? -1 : commits.indexOf(passed);
  let unresolved: string | undefined;
  while (slow - fast > 1) {
    if (next <= fast || next >= slow) next = Math.floor((fast + slow) / 2);
    if (!search.hasTime(commits[next])) {
      unresolved = "The time for the search ran out.";
      break;
    }
    try {
      if ((await search.slowness(commits[next])).some(isSlow)) slow = next;
      else fast = next;
    } catch (error) {
      console.error(error);
      unresolved = `Version ${commits[next].slice(0, 12)} could not be timed.`;
      break;
    }
  }
  const after = fast < 0 ? accepted : commits[fast];
  if (unresolved === undefined) {
    const doubts = await doubt(after, commits[slow], check);
    unresolved = doubts?.reason;
    if (doubts?.differs) return { after: accepted, commits, unresolved };
  }
  return {
    after,
    commits: commits.slice(fast + 1, slow + 1),
    ...(unresolved === undefined ? {} : { unresolved }),
  };
}
