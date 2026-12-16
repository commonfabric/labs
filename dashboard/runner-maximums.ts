/**
 * The heading of the pool whose runners the controller in the
 * `ci-runner-controller` namespace of the stage cluster sizes, as
 * `tofu/ci-runners` in the infra repository describes.
 */
export const CONTROLLED_POOL = "cf-spot";

/**
 * How many jobs some kinds of runner can run at once, for the kinds whose
 * number GitHub's API does not say. The runners page shows every kind of
 * runner it finds, whether it is named here or not, and prefers a number
 * that GitHub's API gives. It shows a pool of runners that come and go named
 * here even while none of its runners exists, so a pool of autoscaled
 * runners is named here for as long as it is configured.
 *
 * Each name is the heading of a pool on the runners page, or, ending in `*`,
 * the start of a label that some of GitHub's own runners have, which share
 * the number between them as well as the one their pool has.
 */
export const RUNNER_MAXIMUMS: Readonly<Record<string, number>> = {
  // `max_runners` in `tofu/ci-runners/prod.tfvars` in the infra repository.
  [CONTROLLED_POOL]: 300,
  // The limits of GitHub's Enterprise plan, which GitHub Support can raise:
  // https://docs.github.com/en/actions/reference/limits#job-concurrency-limits-for-github-hosted-runners
  "GitHub-hosted": 500,
  "macos-*": 50,
};
