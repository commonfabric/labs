/**
 * Holds which flaky tests an agent has marked as fixed, so that the dashboard
 * does not ask for a fix that has already landed. A test stays held back from
 * pull requests until its flake share has fallen, long after it was fixed, and
 * a mark changes nothing about that. It changes only what the dashboard says
 * of the test: the test is tentatively fixed until it fails with the fix, and
 * the mark is forgotten once the test is no longer held back.
 *
 * A mark names the commit of `main` that fixed the test. A failure counts
 * against the mark when the commit it was seen at contains that one, so a
 * failure on a branch that has not picked the fix up does not. The failures
 * are those the manifest carries of continuous-integration runs: the test's
 * newest disagreements, and its newest failures on `main`.
 *
 * Following the dashboard's values (README.md): a mark names tests and a
 * commit, never who made it.
 */

import { z } from "zod";

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  type Disagreement,
  type Manifest,
  parseTestFailure,
  type TestFailure,
  type TestIdentity,
  testIdentityKey,
} from "@commonfabric/test-support/records";
import type { CiDataset } from "./config.ts";
import { CacheFile, datasetCacheFile } from "./history-files.ts";
import {
  github,
  GITHUB_REQUEST_CONCURRENCY,
  GitHubStatusError,
  inParallel,
} from "./lib.ts";
import { flakyTests } from "./test-selection-manifest.ts";

/**
 * Whether a marked test still passes: `tentative` while no failure counts
 * against the mark, `failed` once one has, and `unchecked` while the dashboard
 * has not been able to tell which side of the fix a failure is on.
 */
export type FixStatus = "tentative" | "failed" | "unchecked";

/** What the dashboard knows of the fix one test is marked with. */
export interface FixState {
  /** The commit of `main` that fixed the test. */
  commit: string;

  /** When it was marked, in ISO 8601. */
  markedAt: string;

  status: FixStatus;

  /** The failure that counts against the mark, where `status` is `failed`. */
  failure?: TestFailure;
}

/** The state of each marked test held back as flaky, by identity key. */
export type FixStates = ReadonlyMap<string, FixState>;

/**
 * Returns whether a commit contains a fix, or `undefined` when GitHub does not
 * hold both. Throws when GitHub cannot say.
 */
export type Contains = (
  commit: string,
  fix: string,
) => Promise<boolean | undefined>;

const failureSchema = z.unknown().transform((value, ctx) => {
  const failure = parseTestFailure(value);
  if (failure !== undefined) return failure;
  ctx.addIssue({ code: "custom", message: "not a failure" });
  return z.NEVER;
});

/** One mark, as the file holds it. */
const markSchema = z.looseObject({
  test: z.looseObject({
    k: z.string(),
    s: z.string(),
    n: z.string(),
    v: z.string().optional(),
  }),
  commit: z.string(),
  markedAt: z.iso.datetime(),

  /** When the manifest that held the test back as it was marked was made. */
  manifestAt: z.string(),

  /** The first failure found to count against the mark. */
  failure: failureSchema.optional(),
});

type Mark = z.infer<typeof markSchema>;

const fileSchema = z.looseObject({ marks: z.array(markSchema) });

/** How GitHub compares one commit with another. */
const comparisonSchema = z.object({
  status: z.enum(["ahead", "behind", "diverged", "identical"]),
});

/** Asks GitHub whether `commit` of `repo` contains `fix`. */
export async function containsOnGitHub(
  repo: string,
  commit: string,
  fix: string,
): Promise<boolean | undefined> {
  // The second page of a comparison carries its status without its files.
  const path = `/repos/${repo}/compare/${encodeURIComponent(fix)}...${
    encodeURIComponent(commit)
  }?per_page=1&page=2`;
  try {
    const { status } = comparisonSchema.parse(
      await github(path, undefined, { ignoreStatuses: [404] }),
    );
    return status === "ahead" || status === "identical";
  } catch (error) {
    if (error instanceof GitHubStatusError && error.status === 404) {
      return undefined;
    }
    throw error;
  }
}

/**
 * The tests of one repository marked as fixed, and what has become of each
 * since.
 */
export class FlakyFixes {
  #dataset: CiDataset;
  #path: string | undefined;
  #file: CacheFile<z.infer<typeof fileSchema>> | undefined;
  #contains: Contains;
  #now: () => number;

  /** Whether a commit contains a fix, which never changes, by the pair. */
  #answers = new Map<string, Promise<boolean | undefined>>();

  /**
   * Constructs an instance which keeps the marks of `dataset`'s tests in
   * `file`, which defaults to the dataset's cache file, and asks `contains`,
   * which defaults to GitHub, which commits of the dataset's repository
   * contain which.
   */
  constructor(
    dataset: CiDataset,
    options: { file?: string; contains?: Contains; now?: () => number } = {},
  ) {
    this.#dataset = dataset;
    this.#path = options.file;
    this.#contains = options.contains ??
      ((commit, fix) => containsOnGitHub(dataset.repo, commit, fix));
    this.#now = options.now ?? Date.now;
  }

  /**
   * Returns the state of each marked test that `manifest` holds back as flaky.
   * Forgets the marks of the rest, where the manifest is newer than the one
   * they were made against and is not empty. Remembers a failure that counts
   * against a mark, which holds from then on whether or not a later manifest
   * still carries it.
   */
  async states(manifest: Manifest): Promise<FixStates> {
    const marks = await this.#read();
    if (marks.length === 0) return new Map();
    // A workstation's run can hold edits that its commit does not, so what
    // fails there says nothing about the commit.
    const held = new Map(
      flakyTests(manifest).map(({ withheld, entry }) => [
        testIdentityKey(withheld.test),
        [...(entry?.mainFailures ?? []), ...(entry?.disagreements ?? [])]
          .filter(({ failed }) => failed.place !== "local"),
      ]),
    );
    const marked = marks.flatMap((mark) => {
      const failures = held.get(testIdentityKey(mark.test));
      return failures === undefined ? [] : [{ mark, failures }];
    });
    const answers = await this.#ask(
      marked.flatMap(({ mark, failures }) =>
        mark.failure === undefined
          ? failures.map((seen) => ({ commit: seen.commit, fix: mark.commit }))
          : []
      ),
    );
    const states = new Map<string, FixState>();
    const failed = new Map<string, TestFailure>();
    for (const { mark, failures } of marked) {
      const state = stateOf(mark, failures, answers);
      states.set(testIdentityKey(mark.test), state);
      if (mark.failure === undefined && state.failure !== undefined) {
        failed.set(markId(mark), state.failure);
      }
    }
    const forgotten = new Set(
      marks.filter((mark) =>
        manifest.entries.length > 0 &&
        Date.parse(mark.manifestAt) < Date.parse(manifest.generatedAt) &&
        !held.has(testIdentityKey(mark.test))
      ).map(markId),
    );
    if (failed.size > 0 || forgotten.size > 0) {
      await this.#change((current) =>
        current.filter((mark) => !forgotten.has(markId(mark))).map((mark) => {
          const failure = failed.get(markId(mark));
          return failure === undefined ? mark : { ...mark, failure };
        })
      );
    }
    return states;
  }

  /**
   * Marks each of `tests`, which `manifest` holds back, as fixed by `commit`,
   * in place of any mark it has.
   */
  async mark(
    tests: readonly TestIdentity[],
    commit: string,
    manifest: Manifest,
  ): Promise<void> {
    const markedAt = new Date(this.#now()).toISOString();
    const keys = new Set(tests.map(testIdentityKey));
    await this.#change((marks) => [
      ...without(marks, keys),
      ...new Map(
        tests.map((test) => [
          testIdentityKey(test),
          {
            test: { ...test },
            commit,
            markedAt,
            manifestAt: manifest.generatedAt,
          },
        ]),
      ).values(),
    ]);
  }

  /** Withdraws the mark of each of `tests` that has one. */
  async withdraw(tests: readonly TestIdentity[]): Promise<void> {
    const keys = new Set(tests.map(testIdentityKey));
    await this.#change((marks) => without(marks, keys));
  }

  /** Returns whether `commit` is on `main`. Throws when GitHub cannot say. */
  async isOnMain(commit: string): Promise<boolean> {
    return await this.#contains("main", commit) === true;
  }

  /**
   * Helper for `states()`, which returns the answers to `questions`, by what
   * distinguishes each. Once GitHub fails to answer one, the rest are left
   * unanswered.
   */
  async #ask(
    questions: readonly Question[],
  ): Promise<Answers> {
    const answers = new Map<string, boolean | undefined>();
    const wanted = new Map(questions.map((asked) => [pairOf(asked), asked]));
    try {
      await inParallel(
        GITHUB_REQUEST_CONCURRENCY,
        [...wanted].map(([pair, { commit, fix }]) => async () => {
          let answer = this.#answers.get(pair);
          if (answer === undefined) {
            answer = this.#contains(commit, fix);
            this.#answers.set(pair, answer);
          }
          try {
            answers.set(pair, await answer);
          } catch (error) {
            this.#answers.delete(pair);
            throw error;
          }
        }),
      );
    } catch (error) {
      console.error(
        `Could not tell which failures have a fix: ${describeFailure(error)}`,
      );
    }
    return answers;
  }

  /** Returns the marks the file holds. Throws when it cannot be read. */
  async #read(): Promise<Mark[]> {
    const held = await this.#cacheFile().read((text) =>
      fileSchema.parse(JSON.parse(text))
    );
    return held?.marks ?? [];
  }

  /** Replaces the marks with what `change` makes of them. */
  async #change(change: (marks: readonly Mark[]) => Mark[]): Promise<void> {
    const file = this.#cacheFile();
    await file.locked(async () => {
      const held = await file.read((text) =>
        fileSchema.parse(JSON.parse(text))
      );
      const value = { ...held, marks: change(held?.marks ?? []) };
      await file.write(JSON.stringify(value), value);
    });
  }

  /** Returns the file, whose directory is settled by its first use. */
  #cacheFile(): CacheFile<z.infer<typeof fileSchema>> {
    return this.#file ??= new CacheFile(
      this.#path ?? datasetCacheFile(this.#dataset, "flaky-fixes"),
    );
  }
}

/** Whether one commit contains another that fixed a test. */
interface Question {
  commit: string;
  fix: string;
}

/** Answers to questions, by what distinguishes each. */
type Answers = ReadonlyMap<string, boolean | undefined>;

/** What distinguishes a question from the others. */
const pairOf = ({ commit, fix }: Question): string => `${fix} ${commit}`;

/** What distinguishes a mark from another, of the same test or not. */
const markId = ({ test, commit, markedAt }: Mark): string =>
  JSON.stringify([testIdentityKey(test), commit, markedAt]);

/**
 * Judges a mark by a test's failures, given which of their commits contain the
 * fix.
 */
function stateOf(
  mark: Mark,
  failures: readonly Disagreement[],
  answers: Answers,
): FixState {
  const { commit, markedAt, failure } = mark;
  if (failure !== undefined) {
    return { commit, markedAt, status: "failed", failure };
  }
  const answered = failures.map((seen) => ({
    seen,
    answer: answers.get(pairOf({ commit: seen.commit, fix: commit })),
  }));
  // Each list is oldest first, so of two on one day the later is the newer.
  const against = answered.filter(({ answer }) => answer === true)
    .reverse().sort((a, b) => b.seen.day.localeCompare(a.seen.day))[0]?.seen;
  if (against !== undefined) {
    const { passed: _, ...seen } = against;
    return { commit, markedAt, status: "failed", failure: seen };
  }
  const unchecked = answered.some(({ answer }) => answer === undefined);
  return { commit, markedAt, status: unchecked ? "unchecked" : "tentative" };
}

/** The marks other than those of the tests `keys` names. */
function without(marks: readonly Mark[], keys: ReadonlySet<string>): Mark[] {
  return marks.filter((mark) => !keys.has(testIdentityKey(mark.test)));
}

/** Returns whether a state is of a test tentatively fixed. */
export function isTentative(state: FixState | undefined): boolean {
  return state?.status === "tentative";
}
