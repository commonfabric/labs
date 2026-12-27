/** Finds the commit that made a benchmark slower, by timing versions between. */

/** Tells whether a version is slow, or throws when it cannot be timed. */
export type Probe = (commit: string) => Promise<boolean>;

/** The commits that can hold the cause of a slowdown. */
export interface Cause {
  /** The newest commit known to be fast. */
  after: string;

  /** The commits after it, up to the oldest known to be slow, oldest first. */
  commits: string[];

  /** Why more than one commit is left, when the search stopped early. */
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
 * Halves the range until one commit is left. Before each version is timed,
 * `hasTime` tells whether there is time for it.
 */
export async function findCause(
  { accepted, commits, passed }: Range,
  isSlow: Probe,
  hasTime: (commit: string) => boolean,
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
    if (!hasTime(commits[next])) {
      unresolved = "The time for the search ran out.";
      break;
    }
    try {
      if (await isSlow(commits[next])) slow = next;
      else fast = next;
    } catch (error) {
      console.error(error);
      unresolved = `Version ${commits[next].slice(0, 12)} could not be timed.`;
      break;
    }
  }
  return {
    after: fast < 0 ? accepted : commits[fast],
    commits: commits.slice(fast + 1, slow + 1),
    ...(unresolved === undefined ? {} : { unresolved }),
  };
}
