/** Finds the commit that made a benchmark slower, by timing versions between. */

/** Times versions. */
export interface Timer {
  /** Tells whether a version is slow, or throws when it cannot be timed. */
  isSlow(commit: string): Promise<boolean>;

  /** Tells whether there is time for a version. */
  hasTime(commit: string): boolean;
}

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

/**
 * Times `commit` and the version before it, `parent`, once more. Returns why
 * they do not confirm that `commit` is the cause, or `undefined` if they do.
 */
async function doubt(
  parent: string,
  commit: string,
  { isSlow, hasTime }: Timer,
): Promise<string | undefined> {
  const found = `The search ended at ${commit.slice(0, 12)}, but `;
  for (const version of [parent, commit]) {
    const name = version.slice(0, 12);
    if (!hasTime(version)) {
      return found + "no time was left to confirm it.";
    }
    try {
      const slow = await isSlow(version);
      if (slow !== (version === commit)) {
        return found + `${name} was ${slow ? "slow" : "fast"} ` +
          "when it was timed again.";
      }
    } catch (error) {
      console.error(error);
      return found + `${name} could not be timed again.`;
    }
  }
}

/**
 * Halves the range until one commit is left, with the timings of `search`. The
 * timings of `check`, which are taken anew, must then confirm that this commit
 * is slow and the version before it is fast. If they do not, the cause is the
 * whole range.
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
      if (await search.isSlow(commits[next])) slow = next;
      else fast = next;
    } catch (error) {
      console.error(error);
      unresolved = `Version ${commits[next].slice(0, 12)} could not be timed.`;
      break;
    }
  }
  const after = fast < 0 ? accepted : commits[fast];
  if (unresolved === undefined) {
    unresolved = await doubt(after, commits[slow], check);
    if (unresolved !== undefined) {
      return { after: accepted, commits, unresolved };
    }
  }
  return {
    after,
    commits: commits.slice(fast + 1, slow + 1),
    ...(unresolved === undefined ? {} : { unresolved }),
  };
}
