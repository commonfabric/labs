/**
 * Every number that decides what test selection does or reports: which
 * tests a run selects, how it scores and packs them, and what its reports
 * and alarms say. The explain command's `dials` mode prints these with their
 * comments, and every manifest records the values it was built with, so a
 * manifest explains its own behavior and a change in what runs can always
 * be traced to a change in them. Numbers that decide only how the tooling
 * does its work, such as how many records the publisher fetches at once or
 * how finely a duration is counted, live beside the code they govern.
 *
 * No dial's value is set here: each repository chooses its own, as the
 * `dials` of its `Repository`.
 *
 * A **chosen** dial (`ChosenDials`) is a decision somebody made, and editing
 * it is how the decision changes. A **derived** dial (the rest of `Dials`)
 * is computed from those by `deriveDials()`, and editing it means editing
 * them. The table also names the label that makes a run the full one, which
 * is **fixed**: the library's own, the same for every repository.
 */

/**
 * The label that makes a pull request's run the full one, the same for every
 * repository.
 */
export const FULL_RUN_LABEL = "ci: full";

/**
 * Why a member carries no measured set. `size` is a member whose set is
 * past what the whole run holds, which comes off once its tests fit.
 * `source` is a member whose own tests are not what should measure it, or
 * that has none, which no measurement changes.
 */
export interface CoverageExclusion {
  kind: "size" | "source";

  /** The reason, in words a person reads. */
  reason: string;
}

/**
 * The dials somebody decides, each under the name a manifest records it by
 * and the explain command's `dials` mode prints.
 */
export interface ChosenDials {
  /**
   * What a pull-request lane is packed to finish inside, setup included. The
   * workflow's step and job timeouts sit above it and only stop a lane that
   * hangs. They are not this bound.
   */
  readonly LANE_BOUND_SECONDS: number;

  /**
   * Checkout, Deno, cache restore, ship, and job overhead. A chosen figure:
   * nothing measures it.
   */
  readonly LANE_PROLOGUE_SECONDS: number;

  /** Headroom for a slower-than-usual runner. */
  readonly LANE_SAFETY_SECONDS: number;

  /**
   * What a lane of the full run on the default branch is packed to finish
   * inside. That run makes no promise about a first answer the way a pull
   * request does, so this is chosen for how many jobs the run should take rather
   * than for how long anybody waits.
   */
  readonly FULL_LANE_BOUND_SECONDS: number;

  /**
   * Seconds of tests chosen by score that a pull request runs beside the work
   * its change makes mandatory: what the value, density and exploration
   * passes share between them. A pull request takes the fewest lanes that
   * hold its mandatory work and this much more, so a change that forces a
   * great deal of work in takes more lanes rather than running nothing chosen
   * by score. A pull request labelled `ci: <n>x` runs `n` times this.
   */
  readonly DISCRETIONARY_SECONDS: number;

  /**
   * The most lanes a run that is not the full run is split into, which is
   * what keeps one run from taking every runner the runs beside it need. A
   * run needing more takes no more lanes. A pull request's tests chosen by
   * score then get what room is left, and any run's mandatory work may put
   * its lanes past their budget: the packer places every mandatory test,
   * running a repeated one fewer times where its runs fit in no lane, and
   * putting one that fits nowhere even once in the lane it leaves shortest.
   * At least one.
   */
  readonly LANES_MAX: number;

  /**
   * The most lanes a full run may take, which GitHub's job-matrix limit
   * caps. The workflow limits how many run at once independently of this
   * count. At least one.
   */
  readonly FULL_LANES_MAX: number;

  /**
   * What one execution of a test nothing has measured is charged, where the
   * suite it belongs to has no measured unit to take a figure from. Above
   * zero, so that the packer charges work it knows nothing about for some
   * time: free work all fits in the first lane it is offered.
   */
  readonly UNMEASURED_COST_SECONDS: number;

  /**
   * The score of a test that has never failed anywhere. With the three
   * weights it sums to one, so that a score is a share of the most a test
   * can earn.
   */
  readonly VALUE_FLOOR: number;

  /** The share of the score a record of new real test failures carries. */
  readonly WEIGHT_PROVEN: number;

  /** The share of the score distinct reporting sources carry. */
  readonly WEIGHT_BREADTH: number;

  /** The share of the score recent failures carry. */
  readonly WEIGHT_CHURN: number;

  /**
   * Weighted new real test failures at which `proven` reaches half its
   * ceiling.
   */
  readonly PROVEN_SATURATION: number;

  /**
   * Days over which a new real test failure loses half the value age can
   * take.
   */
  readonly FRESHNESS_HALF_LIFE_DAYS: number;

  /** What a new real test failure keeps however old it gets. */
  readonly FRESHNESS_FLOOR: number;

  /** What a new real test failure on a workstation counts for. */
  readonly NEW_REAL_TEST_FAILURE_WEIGHT_LOCAL: number;

  /**
   * What a new real test failure on a pull request counts for. It is the
   * unit of the other two.
   */
  readonly NEW_REAL_TEST_FAILURE_WEIGHT_PR: number;

  /** What a new real test failure on the default branch counts for. */
  readonly NEW_REAL_TEST_FAILURE_WEIGHT_MAIN: number;

  /** Distinct sources at which `breadth` reaches half its ceiling. */
  readonly BREADTH_SATURATION: number;

  /**
   * Distinct sources a failure must appear across, inside
   * `NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS`, before it reads as the
   * environment rather than as any one change.
   */
  readonly ENVIRONMENTAL_MIN_SOURCES: number;

  /**
   * Identities one run must newly break, one source at one commit in one
   * order, before its failures read as the run or the change as a whole
   * rather than as any one test.
   */
  readonly MASS_FAILURE_MIN_IDENTITIES: number;

  /** Days over which a day's failure count halves. */
  readonly CHURN_HALF_LIFE_DAYS: number;

  /** Days of decayed failure counts the churn term reads. */
  readonly CHURN_WINDOW_DAYS: number;

  /**
   * Runs after a disagreement over which its weight halves. Runs rather
   * than days, because what shows a test has settled is running without
   * disagreeing; a test that has not run has shown nothing.
   */
  readonly FLAKE_HALF_LIFE_RUNS: number;

  /** Days of flake counts the flake rate reads at all. */
  readonly FLAKE_WINDOW_DAYS: number;

  /** Days of durations an item's cost estimate reads. */
  readonly COST_WINDOW_DAYS: number;

  /**
   * The share of the discretionary target spent in descending value. With
   * the next two it sums to one, since the last pass stops where the three
   * shares together do.
   */
  readonly FILL_VALUE_SHARE: number;

  /** The share spent in descending value per second. */
  readonly FILL_DENSITY_SHARE: number;

  /** The share spent on items the value ordering did not pick. */
  readonly FILL_EXPLORATION_SHARE: number;

  /**
   * Observations a suite needs before its slope is fitted at all.
   *
   * Two points fit a line exactly, so a line through two of them says
   * whatever they say and nothing about their noise. It is low because a
   * slope fitted too high only over-charges, where one fitted too low lets
   * a lane pack work it has no time for: two batches of one suite have
   * fitted a slope of zero, which says a second of its tests costs nothing.
   */
  readonly MIN_CORRECTION_SAMPLES: number;

  /**
   * How many times the count of identities too long for any lane has to
   * grow from one manifest to the next before the cost model is reported
   * broken, with `HEALTH_TOO_LONG_JUMP`. Both have to be passed.
   */
  readonly HEALTH_TOO_LONG_FACTOR: number;

  /**
   * How many identities the count too long for any lane has to grow by,
   * beside `HEALTH_TOO_LONG_FACTOR`, so that a count going from one to
   * three is not reported as the model breaking.
   */
  readonly HEALTH_TOO_LONG_JUMP: number;

  /**
   * The share of the lanes projected to finish inside their bound that may
   * run past it before the cost model is reported broken. A lane projected
   * past its bound running past it is a plan the packer knew it could not
   * fit, which is capacity rather than calibration, so those lanes are not
   * counted.
   *
   * The fit charges a batch what a batch of its shape spends on average,
   * so some lanes run long by design, and the safety margin is what keeps
   * them few. The share is set above the one that runs long while the model
   * holds.
   */
  readonly HEALTH_OVERRUN_SHARE: number;

  /**
   * Lanes projected inside their bound that the cost window has to hold
   * before `HEALTH_OVERRUN_SHARE` is judged, so that one slow lane in a
   * quiet week is not a share.
   */
  readonly HEALTH_MIN_LANES: number;

  /**
   * How far from one the ninetieth percentile of a suite's batches' spending
   * over what they were charged may drift, either way, before the cost
   * model is reported broken for that suite.
   *
   * The fit charges a batch what a batch of its shape spends on average,
   * so the median sits near one while the model holds and the ninetieth
   * percentile above it. A suite charged a fixed factor too little or too
   * much moves both.
   */
  readonly HEALTH_DRIFT_FACTOR: number;

  /**
   * Batches recording what they were charged that a suite has to have in
   * the cost window before its drift is judged. Over nine or fewer the
   * ninetieth percentile is the largest of them.
   */
  readonly HEALTH_MIN_BATCHES: number;

  /** The flake rate above which an item leaves the selectable set. */
  readonly FLAKE_EXCLUSION_RATE: number;

  /**
   * What an item that has ever disagreed with itself runs, however rarely
   * it does. One execution cannot tell a pass from a lucky pass, so an
   * item with any flake rate at all is run at least twice.
   */
  readonly FLAKE_MIN_EXECUTIONS: number;

  /**
   * The flake rate the execution count is anchored at, with
   * `FLAKE_ANCHOR_EXECUTIONS`. Between that point and
   * `FLAKE_MIN_EXECUTIONS` at a rate of nothing, and beyond it, the count
   * is the line through the two. Above `FLAKE_EXCLUSION_RATE`, since what
   * reaches a lane above that rate is a change that edits the test, which
   * the count makes prove itself.
   */
  readonly FLAKE_ANCHOR_RATE: number;

  /**
   * What an item at `FLAKE_ANCHOR_RATE` runs, more than
   * `FLAKE_MIN_EXECUTIONS` so that the line climbs.
   */
  readonly FLAKE_ANCHOR_EXECUTIONS: number;

  /**
   * The most times one item is run inside a lane, no fewer than
   * `FLAKE_ANCHOR_EXECUTIONS`.
   */
  readonly MAX_EXECUTIONS: number;

  /**
   * The most times a lane of the full run runs a unit again after its
   * batches, where a test in the unit failed every time the batch ran it.
   * The lane stops rerunning a unit once each such test has passed, since a
   * pass beside a failure at one commit is what marks a test as flaky.
   */
  readonly RERUN_EXECUTIONS: number;

  /**
   * The seconds of reruns one lane of the full run may take on. A rerun
   * starts only where what the lane is charged for it fits in what is left.
   */
  readonly RERUN_BUDGET_SECONDS: number;

  /** Uncovered lines a change must add before the comment mentions it. */
  readonly COVERAGE_COMMENT_LINES: number;

  /** Seconds past which a measured set's units are reported as expensive. */
  readonly LOCAL_COVERAGE_MAX_SECONDS: number;

  /**
   * How old a measured set's coverage baseline may be and still be
   * published. A publisher keeps one measured within this many days of the
   * moment it publishes, and drops the rest.
   */
  readonly LOCAL_COVERAGE_BASELINE_DAYS: number;

  /** Days within which failures across branches read as the environment. */
  readonly NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS: number;

  /**
   * Days the fold remembers what an identity did at a commit, which is how
   * a rerun that disagrees with the run it repeats is read as the test
   * disagreeing with itself rather than as a new real test failure.
   *
   * Its own dial rather than the breadth window's, because the two ask
   * different questions over different spans. Breadth asks whether many
   * branches saw one test fail around the same time, which is a question
   * about weeks. This asks whether a rerun of one commit could still
   * arrive, which is a question about hours: a commit is superseded long
   * before a day is out, and nothing reruns a three-week-old one.
   *
   * A floor rather than an exact span. Aging happens once per batch, after
   * the batch has been judged, so an entry older than this survives until
   * the next batch arrives and can still answer for a rerun that lands
   * late. That is the more accurate answer — a pass and a failure at one
   * commit is the test disagreeing with itself however far apart they
   * arrive — so the lateness is left alone rather than tightened.
   */
  readonly SAME_COMMIT_REACH_DAYS: number;

  /**
   * How many of the most recently observed commits the fold remembers
   * outcomes at, so that a failure arriving in a later batch than the pass
   * it disagrees with is still read as the test disagreeing with itself.
   *
   * What slides out of the window keeps the identities the failure witness
   * still names. So a test that has already failed goes on being exact,
   * and stops when `SAME_COMMIT_REACH_DAYS` drops the commit — that span,
   * not the witness's own, is what bounds it.
   */
  readonly FLAKE_COMMIT_REACH: number;

  /**
   * How long a commit stays reachable: how late a re-run of it may arrive
   * and still be recognized as one. Past this a repeated commit is judged
   * as though it were new, which errs toward calling its failure a new real
   * test failure.
   */
  readonly COMMIT_REACH_DAYS: number;

  /**
   * How alike two test names have to be before one is offered as the
   * other's new name, between zero and one. A rename usually keeps most of
   * a name, and below this the pairing is a guess: a wrong bridge silently
   * credits one test with another's record. The whole score rests on
   * attributing new real test failures to the right test, so there is no
   * downstream check that would notice.
   */
  readonly RENAME_SIMILARITY: number;

  /**
   * How far ahead of the next candidate the best pairing has to be before
   * a rename is offered, in the same units. Test names share a describe
   * chain, so several leaves under one chain are alike; what separates a
   * rename from a deletion beside an unrelated addition is that a rename's
   * new name is clearly closer than anything else that arrived.
   */
  readonly RENAME_MARGIN: number;

  /** The most rename suggestions one comment carries. */
  readonly RENAME_SUGGESTIONS: number;

  /** How many of the costliest identities no lane can hold a report names. */
  readonly NAMED_UNSCHEDULABLE: number;
}

/** Every dial: the chosen ones, and those `deriveDials` computes from them. */
export interface Dials extends ChosenDials {
  /**
   * What the packer may fill, derived rather than chosen so that the bound,
   * the prologue, and the safety margin cannot drift into a budget that
   * does not fit inside its own bound.
   */
  readonly LANE_BUDGET_SECONDS: number;

  /**
   * What the packer may fill in a lane of the full run, derived from that
   * lane's bound exactly as a pull request's is from its own. A lane of
   * either run pays the same prologue and wants the same headroom, because
   * both are the same job doing the same setup on the same runner; what
   * differs between them is only the bound they are held to.
   */
  readonly FULL_LANE_BUDGET_SECONDS: number;

  /**
   * How far apart a suite's batches must have been in the time their own
   * tests took before its fitted slope is believed: the largest figure any
   * of them recorded, less the smallest. `fitSuite()` says why a slope
   * fitted over a narrow range is not believed. A range is narrow wherever
   * it sits, so this is the width of the range rather than where it falls:
   * batches of 199, 200 and 200 seconds say as little about a slope as
   * batches of two, three and four.
   *
   * Below this the slope is one, which is the reading that needs no
   * evidence: a second of test time costs a second.
   */
  readonly MIN_CORRECTION_SPAN_SECONDS: number;
}

/**
 * What a lane held to `boundSeconds` may fill, once it has paid its
 * prologue and its safety margin.
 */
export function budgetInside(
  boundSeconds: number,
  dials: Pick<ChosenDials, "LANE_PROLOGUE_SECONDS" | "LANE_SAFETY_SECONDS">,
): number {
  return boundSeconds - dials.LANE_PROLOGUE_SECONDS - dials.LANE_SAFETY_SECONDS;
}

/**
 * How far a sum of shares may sit from one and still be one: floating-point
 * error, and nothing a person would write on purpose.
 */
const SUM_TOLERANCE = 1e-9;

/** A relation between dials that the code reading them relies on. */
interface DialInvariant {
  /** What has to hold, naming the dials it constrains. */
  readonly says: string;

  /** Whether it holds for `dials`. */
  readonly holds: (dials: Dials) => boolean;
}

/** An invariant that the shares `names` sum to one. */
function sumsToOne(names: readonly (keyof ChosenDials)[]): DialInvariant {
  return {
    says: `${names.map((name) => `\`${name}\``).join(" + ")} is one`,
    holds: (dials) =>
      Math.abs(
        names.reduce((sum, name) => sum + dials[name], 0) - 1,
      ) <= SUM_TOLERANCE,
  };
}

/** An invariant that `name` is above zero. */
function positive(name: keyof ChosenDials): DialInvariant {
  return { says: `\`${name}\` is above zero`, holds: (d) => d[name] > 0 };
}

/** An invariant that `name`, a count, is a whole number. */
function whole(name: keyof ChosenDials): DialInvariant {
  return {
    says: `\`${name}\` is a whole number`,
    holds: (d) => Number.isInteger(d[name]),
  };
}

/** The dials that count whole things: lanes, runs, days, and the like. */
const COUNTS: readonly (keyof ChosenDials)[] = [
  "LANES_MAX",
  "FULL_LANES_MAX",
  "ENVIRONMENTAL_MIN_SOURCES",
  "MASS_FAILURE_MIN_IDENTITIES",
  "CHURN_WINDOW_DAYS",
  "FLAKE_WINDOW_DAYS",
  "COST_WINDOW_DAYS",
  "MIN_CORRECTION_SAMPLES",
  "HEALTH_TOO_LONG_JUMP",
  "HEALTH_MIN_LANES",
  "HEALTH_MIN_BATCHES",
  "FLAKE_MIN_EXECUTIONS",
  "FLAKE_ANCHOR_EXECUTIONS",
  "MAX_EXECUTIONS",
  "RERUN_EXECUTIONS",
  "COVERAGE_COMMENT_LINES",
  "LOCAL_COVERAGE_BASELINE_DAYS",
  "NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS",
  "SAME_COMMIT_REACH_DAYS",
  "FLAKE_COMMIT_REACH",
  "COMMIT_REACH_DAYS",
  "RENAME_SUGGESTIONS",
  "NAMED_UNSCHEDULABLE",
];

/**
 * Every relation between dials that the code reading them relies on, for
 * the reasons the dials' own comments give. A saturation, a half-life, and
 * the anchor rate also each divide.
 */
const dialInvariants: readonly DialInvariant[] = [
  sumsToOne([
    "FILL_VALUE_SHARE",
    "FILL_DENSITY_SHARE",
    "FILL_EXPLORATION_SHARE",
  ]),
  sumsToOne(["VALUE_FLOOR", "WEIGHT_PROVEN", "WEIGHT_BREADTH", "WEIGHT_CHURN"]),
  {
    says: "`LANE_BUDGET_SECONDS`, `LANE_BOUND_SECONDS` less " +
      "`LANE_PROLOGUE_SECONDS` and `LANE_SAFETY_SECONDS`, is above zero",
    holds: (d) => d.LANE_BUDGET_SECONDS > 0,
  },
  {
    says: "`FULL_LANE_BUDGET_SECONDS`, `FULL_LANE_BOUND_SECONDS` less " +
      "`LANE_PROLOGUE_SECONDS` and `LANE_SAFETY_SECONDS`, is above zero",
    holds: (d) => d.FULL_LANE_BUDGET_SECONDS > 0,
  },
  positive("UNMEASURED_COST_SECONDS"),
  {
    says: "`FLAKE_MIN_EXECUTIONS` is at least two",
    holds: (d) => d.FLAKE_MIN_EXECUTIONS >= 2,
  },
  {
    says: "`FLAKE_ANCHOR_EXECUTIONS` is more than `FLAKE_MIN_EXECUTIONS`",
    holds: (d) => d.FLAKE_ANCHOR_EXECUTIONS > d.FLAKE_MIN_EXECUTIONS,
  },
  {
    says: "`MAX_EXECUTIONS` is at least `FLAKE_ANCHOR_EXECUTIONS`",
    holds: (d) => d.MAX_EXECUTIONS >= d.FLAKE_ANCHOR_EXECUTIONS,
  },
  positive("FLAKE_ANCHOR_RATE"),
  {
    says: "`FLAKE_ANCHOR_RATE` is above `FLAKE_EXCLUSION_RATE`",
    holds: (d) => d.FLAKE_ANCHOR_RATE > d.FLAKE_EXCLUSION_RATE,
  },
  positive("PROVEN_SATURATION"),
  positive("BREADTH_SATURATION"),
  positive("FRESHNESS_HALF_LIFE_DAYS"),
  positive("CHURN_HALF_LIFE_DAYS"),
  positive("FLAKE_HALF_LIFE_RUNS"),
  positive("LANES_MAX"),
  positive("FULL_LANES_MAX"),
  {
    says: "`FULL_LANES_MAX` is at most 256, the most jobs one GitHub job " +
      "matrix holds",
    holds: (d) => d.FULL_LANES_MAX <= 256,
  },
  ...COUNTS.map(whole),
];

/**
 * Completes `chosen` with the dials computed from it. A derived dial
 * `chosen` happens to carry is computed again rather than kept, so a
 * `Dials` value can be varied by spreading it and passing it back here.
 * Throws where the result breaks a relation between dials that the code
 * reading them relies on, or holds a dial that is not a finite number,
 * naming each one it breaks.
 */
export function deriveDials(chosen: ChosenDials): Dials {
  const laneBudget = budgetInside(chosen.LANE_BOUND_SECONDS, chosen);
  const dials: Dials = {
    ...chosen,
    LANE_BUDGET_SECONDS: laneBudget,
    FULL_LANE_BUDGET_SECONDS: budgetInside(
      chosen.FULL_LANE_BOUND_SECONDS,
      chosen,
    ),
    MIN_CORRECTION_SPAN_SECONDS: laneBudget / 10,
  };
  const broken = [
    ...Object.entries(dials).flatMap(([name, value]) =>
      Number.isFinite(value) ? [] : [`\`${name}\` is a finite number`]
    ),
    ...dialInvariants.flatMap((invariant) =>
      invariant.holds(dials) ? [] : [invariant.says]
    ),
  ];
  if (broken.length > 0) {
    throw new Error(
      "these dials cannot be used, because the code reading them relies " +
        `on what they break: ${broken.join("; ")}`,
    );
  }
  return dials;
}

/** One dial, as the explain command's `dials` mode prints it. */
export interface Dial {
  /**
   * The `Dials` field its value is read from, the label that makes a run
   * the full one, or the coverage exclusion list, whose value is how many
   * members it names.
   */
  name: keyof Dials | "FULL_RUN_LABEL" | "EXCLUDED_FROM_COVERAGE_GATE";

  value: number | string;
  unit: string;

  /**
   * Whether it is a repository's decision, computed from its decisions, or
   * the library's own and the same for every repository.
   */
  setBy: "chosen" | "derived" | "fixed";

  /** Why you would move it, and which way. */
  why: string;
}

/** One dial before it is given a value, `chosen` where `setBy` is absent. */
type DialNote = Omit<Dial, "value" | "setBy"> & Partial<Pick<Dial, "setBy">>;

/**
 * Every dial, with the unit its value counts and the reason to move it.
 * The units matter because several dials are bare fractions that do not
 * mean the same thing: `WEIGHT_BREADTH` is a share of a test's score and
 * `FILL_DENSITY_SHARE` is a share of the discretionary target, and naming
 * the unit is what keeps them from being compared to each other.
 */
const dialNotes: readonly DialNote[] = [
  {
    name: "LANE_BOUND_SECONDS",
    unit: "seconds",
    why: "Up when more should fit in a lane; down when it is longer than " +
      "anybody will wait for a first answer. It sets what a lane packs " +
      "against, not the workflow's step timeout, which only stops a lane " +
      "that hangs.",
  },
  {
    name: "LANE_PROLOGUE_SECONDS",
    unit: "seconds",
    why: "Up when checkout, setup, and cache restore take longer than this " +
      "and eat into the safety margin; down when they take less. Nothing " +
      "measures it.",
  },
  {
    name: "LANE_SAFETY_SECONDS",
    unit: "seconds",
    why: "Up when lanes overrun their bound on slow runners; down when they " +
      "finish early every time and the headroom is buying nothing.",
  },
  {
    name: "LANE_BUDGET_SECONDS",
    unit: "seconds",
    setBy: "derived",
    why:
      "Nothing edits this. It is the bound less the prologue and the safety " +
      "margin, so a budget that does not fit inside its own bound cannot be " +
      "written down.",
  },
  {
    name: "FULL_LANE_BOUND_SECONDS",
    unit: "seconds",
    why: "Up when the run on the default branch uses more jobs than it " +
      "needs; down when it takes too long to say something broke.",
  },
  {
    name: "FULL_LANE_BUDGET_SECONDS",
    unit: "seconds",
    setBy: "derived",
    why: "Nothing edits this. It is the full run's bound less the same " +
      "prologue and safety margin a pull request's lane pays, since a lane " +
      "of either run is the same job doing the same setup on the same " +
      "runner.",
  },
  {
    name: "DISCRETIONARY_SECONDS",
    unit: "seconds",
    why: "Up when regressions reach the default branch past pull requests " +
      "that did not run the test chosen by score that would have caught " +
      "them; down when pull requests take more lanes than runner minutes " +
      "allow. The label `ci: <n>x` multiplies it by n for one pull request.",
  },
  {
    name: "LANES_MAX",
    unit: "lanes",
    why: "The most lanes a run other than the full run takes. Up when the " +
      "lane-count job says such a run needs more lanes than this, and the " +
      "organization's runner limit has room; down when one run crowds out " +
      "the runs behind it. A pull request needing more lanes than this " +
      "takes this many, and then runs fewer tests chosen by score, and its " +
      "mandatory work may put its lanes past their budget.",
  },
  {
    name: "FULL_LANES_MAX",
    unit: "lanes",
    why: "The most lanes the full run takes, which GitHub's job-matrix " +
      "limit caps. Up when the full run's lanes run past their budget for " +
      "want of more of them; down when it takes more jobs than are worth " +
      "running. Concurrency per run is limited by the workflow's " +
      "`max-parallel`, independently of how many lanes the work needs.",
  },
  {
    name: "FULL_RUN_LABEL",
    unit: "a label",
    setBy: "fixed",
    why: "Not a quantity, and not a repository's to move: every " +
      "repository's pull requests ask for the full run with the same label.",
  },
  {
    name: "UNMEASURED_COST_SECONDS",
    unit: "seconds",
    why: "Up when a lane holding new tests runs long; down when it finishes " +
      "early. It is reached for only by a suite with no measured unit at " +
      "all, since a suite that has any charges an unmeasured one the larger " +
      "of its units' mean and their ninetieth percentile.",
  },
  {
    name: "VALUE_FLOOR",
    unit: "score",
    why:
      "Up when the cheap tail is not being swept up; down when it crowds out " +
      "tests with a record of new real test failures.",
  },
  {
    name: "WEIGHT_PROVEN",
    unit: "share of the score",
    why: "Up when a record of new real test failures should count for more. " +
      "The three weights are shares of one score, so what this gains the " +
      "other two lose.",
  },
  {
    name: "WEIGHT_BREADTH",
    unit: "share of the score",
    why: "Up when a test that several distinct sources have hit should count " +
      "for more; down when breadth is mostly telling you about the " +
      "environment rather than the test.",
  },
  {
    name: "WEIGHT_CHURN",
    unit: "share of the score",
    why:
      "Up when something going wrong right now should jump the queue faster; " +
      "down when the queue keeps being jumped by noise.",
  },
  {
    name: "PROVEN_SATURATION",
    unit: "new real test failures",
    why: "Where the `proven` term reaches half its ceiling. Up when the " +
      "term should go on telling eight new real test failures from four; " +
      "down when one new real test failure should already be worth nearly " +
      "everything a test can earn.",
  },
  {
    name: "FRESHNESS_HALF_LIFE_DAYS",
    unit: "days",
    why: "Up when new real test failures should keep more of their value as " +
      "they age; down when a test that had a new real test failure a year " +
      "ago crowds out one that had one last week.",
  },
  {
    name: "FRESHNESS_FLOOR",
    unit: "multiplier",
    why: "Up when a very old new real test failure should keep more of its " +
      "worth; down when age should be allowed to retire one almost " +
      "completely.",
  },
  {
    name: "NEW_REAL_TEST_FAILURE_WEIGHT_LOCAL",
    unit: "multiplier",
    why: "Up when evidence from a workstation should count for more; down if " +
      "local records ever arrive in volume and stop being the scarce signal " +
      "they are today.",
  },
  {
    name: "NEW_REAL_TEST_FAILURE_WEIGHT_PR",
    unit: "multiplier",
    why:
      "Neither. It is the unit the other two are expressed against, so move " +
      "those instead.",
  },
  {
    name: "NEW_REAL_TEST_FAILURE_WEIGHT_MAIN",
    unit: "multiplier",
    why:
      "Up when an escape should pull harder on what gets selected next; down " +
      "when the failures on the default branch are mostly environmental " +
      "rather than real.",
  },
  {
    name: "BREADTH_SATURATION",
    unit: "sources",
    why: "Where the `breadth` term reaches half its ceiling. Up when the " +
      "term should go on telling eight sources from four; down when one " +
      "source should already be worth nearly all it can give.",
  },
  {
    name: "ENVIRONMENTAL_MIN_SOURCES",
    unit: "sources",
    why: "How many distinct sources a failure must span inside " +
      "`NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS` before it reads as the " +
      "environment. Up when a genuinely broad regression is written off; " +
      "down when a broken runner's failures still count as new real test " +
      "failures.",
  },
  {
    name: "MASS_FAILURE_MIN_IDENTITIES",
    unit: "identities",
    why: "How many identities one run must newly break before none of " +
      "those failures is a new real test failure. Up when a breakage that " +
      "reached many tests still escaped the pull requests that ran some of " +
      "them; down when one broken run still credits a new real test " +
      "failure to a whole suite.",
  },
  {
    name: "CHURN_HALF_LIFE_DAYS",
    unit: "days",
    why:
      "Up when recent trouble should stay relevant for longer; down when a " +
      "problem already fixed keeps its tests selected for weeks afterwards.",
  },
  {
    name: "CHURN_WINDOW_DAYS",
    unit: "days",
    why: "How far back the decayed counts are read. Four half-lives leave a " +
      "day under one part in sixteen of its weight, so past that moving it " +
      "is a performance decision rather than a policy one.",
  },
  {
    name: "FLAKE_HALF_LIFE_RUNS",
    unit: "runs",
    why: "How many runs without disagreeing halve what a disagreement counts " +
      "for. It is also how much evidence the share is measured over, so far " +
      "below one over `FLAKE_EXCLUSION_RATE` the share swings about on too " +
      "little: up when it does; down when a test that has plainly settled " +
      "is still judged by what it did.",
  },
  {
    name: "FLAKE_WINDOW_DAYS",
    unit: "days",
    why: "How far back the counts are read at all. The weight decays by " +
      "runs rather than by days, so this bounds what is remembered rather " +
      "than marking where the weight has faded: a test that runs rarely can " +
      "still be carrying weight when its days fall off the end.",
  },
  {
    name: "COST_WINDOW_DAYS",
    unit: "days",
    why:
      "Up when cost estimates are noisy; down when durations drift with the " +
      "code or the runner image faster than the estimate follows.",
  },
  {
    name: "FILL_VALUE_SHARE",
    unit: "share of the discretionary target",
    why: "Up when expensive high-value tests are crowded out by cheap ones; " +
      "down when a lane spends its budget on a few slow tests and runs " +
      "little else. The three shares sum to one.",
  },
  {
    name: "FILL_DENSITY_SHARE",
    unit: "share of the discretionary target",
    why: "Up when more of the cheap tail should run; down when the tail is " +
      "displacing tests with a record.",
  },
  {
    name: "FILL_EXPLORATION_SHARE",
    unit: "share of the discretionary target",
    why:
      "Up when the unselected corpus is going stale; down when lanes spend " +
      "the share on tests that never find anything.",
  },
  {
    name: "MIN_CORRECTION_SPAN_SECONDS",
    unit: "seconds",
    setBy: "derived",
    why: "A tenth of a lane's budget, measured as the widest gap between " +
      "the time two batches' own tests took. Nothing edits it: it moves " +
      "only when the lane's budget does.",
  },
  {
    name: "MIN_CORRECTION_SAMPLES",
    unit: "batches",
    why:
      "Up when a slope is being fitted from too little and swinging about; " +
      "down when a suite's real slope takes too long to be believed.",
  },
  {
    name: "HEALTH_TOO_LONG_FACTOR",
    unit: "multiplier",
    why: "Up when the test selection tile goes red for ordinary growth in " +
      "the tests too long for any lane; down when a jump that took tests " +
      "out of every pull request went unreported.",
  },
  {
    name: "HEALTH_TOO_LONG_JUMP",
    unit: "identities",
    why: "Up when a handful of newly slow tests turns the test selection " +
      "tile red; down when a suite's worth of tests left pull requests " +
      "without it going red.",
  },
  {
    name: "HEALTH_OVERRUN_SHARE",
    unit: "share of lanes",
    why: "Up when the test selection tile goes red over lanes a slow " +
      "runner held up; down when lanes ran past their bound for days " +
      "without it going red.",
  },
  {
    name: "HEALTH_MIN_LANES",
    unit: "lanes",
    why: "Up when a quiet week's few lanes turn the test selection tile " +
      "red; down when lanes running long go unjudged for want of enough " +
      "of them.",
  },
  {
    name: "HEALTH_DRIFT_FACTOR",
    unit: "multiplier",
    why: "Up when the test selection tile goes red for a suite whose " +
      "charges are off in a way nobody will fix; down when a suite " +
      "charged twice or half what it spends went unreported.",
  },
  {
    name: "HEALTH_MIN_BATCHES",
    unit: "batches",
    why: "Up when a suite few lanes run turns the test selection tile red " +
      "on a handful of batches; down when a suite's drift goes unjudged " +
      "for want of enough of them.",
  },
  {
    name: "FLAKE_EXCLUSION_RATE",
    unit: "share of runs",
    why:
      "Up when fewer tests should be held back from pull requests; down when " +
      "flakes are still blocking people.",
  },
  {
    name: "FLAKE_MIN_EXECUTIONS",
    unit: "runs of one item",
    why: "What an item that has ever disagreed runs. Down to one when the " +
      "cheapest evidence of intermittency is not worth a second execution; " +
      "nowhere useful above two, since the line through the anchor covers " +
      "everything flakier.",
  },
  {
    name: "FLAKE_ANCHOR_RATE",
    unit: "share of runs",
    why: "With `FLAKE_ANCHOR_EXECUTIONS`, the point the count's line passes " +
      "through. Down to make the count climb faster with the rate; up to " +
      "make it climb slower.",
  },
  {
    name: "FLAKE_ANCHOR_EXECUTIONS",
    unit: "runs of one item",
    why: "What an item at `FLAKE_ANCHOR_RATE` runs. Up when intermittent " +
      "regressions still get through; down when executions crowd a lane.",
  },
  {
    name: "MAX_EXECUTIONS",
    unit: "runs of one item",
    why:
      "Where the line stops. Up when the flakiest items a change forces in " +
      "still are not proven by what runs; down when they crowd a lane.",
  },
  {
    name: "RERUN_EXECUTIONS",
    unit: "runs of one unit",
    why: "The most times the full run runs a unit again where a test in it " +
      "failed every time. Up when flaky tests on the default branch fail " +
      "every rerun " +
      "and go on being counted as new real test failures; down when a real " +
      "break's reruns take time that tells nobody anything.",
  },
  {
    name: "RERUN_BUDGET_SECONDS",
    unit: "seconds",
    why: "What one lane of the full run may spend rerunning its failures. " +
      "Up when failures go without reruns for want of it; down when a " +
      "broken default branch holds every lane this much longer than it " +
      "needs.",
  },
  {
    name: "COVERAGE_COMMENT_LINES",
    unit: "lines",
    why:
      "Up when coverage comments are too noisy; down when debt is climbing " +
      "unnoticed.",
  },
  {
    name: "LOCAL_COVERAGE_MAX_SECONDS",
    unit: "seconds",
    why:
      "Up when too many sets are reported as expensive for the report to be " +
      "worth reading; down when one is quietly eating a lane. Nothing is " +
      "excluded either way; it only decides what the summary mentions.",
  },
  {
    name: "EXCLUDED_FROM_COVERAGE_GATE",
    unit: "workspace members",
    why: "Not a quantity. A member comes off when it gains a measured set, " +
      "as when its tests come to fit the run's budget. A member goes on " +
      "when its own tests stop being what covers it.",
  },
  {
    name: "LOCAL_COVERAGE_BASELINE_DAYS",
    unit: "days",
    why:
      "Up when branches based further back are being reported for want of a " +
      "baseline they contain; down when the manifest carries more history " +
      "than anybody reads.",
  },
  {
    name: "NEW_REAL_TEST_FAILURE_BREADTH_WINDOW_DAYS",
    unit: "days",
    why: "Up when a broken runner's failures are being counted as new real " +
      "test failures; down when genuine breadth is being written off as " +
      "environmental.",
  },
  {
    name: "SAME_COMMIT_REACH_DAYS",
    unit: "days",
    why: "How far back the fold remembers a commit's outcomes, so that a " +
      "rerun landing in a later batch than the run it repeats is still read " +
      "as the test disagreeing with itself. Up when reruns land far enough " +
      "behind that their disagreement is being counted as a new real test " +
      "failure; down when the fold's memory is the thing that will not " +
      "fit. It costs the number of identities that have failed times the " +
      "number of commits, so it is the dial to check first when a run runs " +
      "out of memory.",
  },
  {
    name: "FLAKE_COMMIT_REACH",
    unit: "commits",
    why: "How many of the most recently observed commits the fold keeps " +
      "every identity's outcomes at. Past that a commit keeps only the " +
      "identities that have already failed, so this bounds a test's first " +
      "failure: up when one lands more commits after the pass it disagrees " +
      "with than this and is counted as a new real test failure; down when " +
      "the fold's memory is the thing that will not fit.",
  },
  {
    name: "COMMIT_REACH_DAYS",
    unit: "days",
    why: "How late a re-run of a commit may arrive and still be recognized " +
      "as one rather than judged as a new commit. Up when re-runs landing " +
      "later than this have their failures counted as new real test " +
      "failures; down when the fold's memory of commits is the thing that " +
      "will not fit.",
  },
  {
    name: "RENAME_SIMILARITY",
    unit: "share of the longer name's own part",
    why: "Up when the run report offers rename pairings nobody meant; down " +
      "when a rename that discarded history goes unoffered. It only " +
      "decides what is suggested — nothing is written to the alias file " +
      "without somebody appending it.",
  },
  {
    name: "RENAME_MARGIN",
    unit: "share of the longer name's own part",
    why:
      "Up when the run report pairs a deletion with an unrelated addition; " +
      "down when a rename made alongside another rename in the same area " +
      "goes unoffered.",
  },
  {
    name: "RENAME_SUGGESTIONS",
    unit: "suggestions in one comment",
    why: "Up when a change that renamed many tests has its later suggestions " +
      "cut off; down when a comment carrying this many is one nobody reads.",
  },
  {
    name: "NAMED_UNSCHEDULABLE",
    unit: "identities",
    why: "How many of the costliest identities no lane can hold a report " +
      "names before it counts the rest. Up when a report leaves out one " +
      "worth seeing; down when the list is longer than anybody reads.",
  },
];

/**
 * Every dial in `dials`, with its unit and the reason to move it, in the
 * order the explain command's `dials` mode prints them and a manifest records
 * them. The label that makes a run the full one is a row of its own, and so
 * is the coverage exclusion list, counting the members `excluded` names.
 */
export function dialTable(
  dials: Dials,
  excluded: ReadonlyMap<string, CoverageExclusion>,
): readonly Dial[] {
  const values: Record<Dial["name"], number | string> = {
    ...dials,
    FULL_RUN_LABEL,
    EXCLUDED_FROM_COVERAGE_GATE: excluded.size,
  };
  return dialNotes.map((note) => ({
    setBy: "chosen",
    ...note,
    value: values[note.name],
  }));
}
