/**
 * Repository-owned constants for test-run recording and the personal keys
 * that let a person's runs report. The canonical repository name is a
 * constant rather than something derived from git remotes, because clones
 * and forks carry misleading remote names. This module reaches nothing of
 * the continuous-integration machinery but the record-store and
 * personal-key leaves, so the test runners that record a run load none of
 * the rest through it.
 */

import {
  commonfabricStore,
  type RecordsRepository,
  type RecordStore,
} from "@commonfabric/ci/record-store";
import type { KeyBroker, KeyNames } from "@commonfabric/ci/personal-key";

/** Canonical name of this repository in every record context. */
export const REPO = "commonfabric/labs";

/** The workflow, under `.github/workflows`, whose runs hold the lanes. */
export const CI_WORKFLOW = "deno.yml";

/**
 * What `.github/workflows/test-order-tomorrow.yml` names the job calling
 * `CI_WORKFLOW`, before ` (<seed>)`.
 */
export const ORDER_JOB_NAME = "Tomorrow's order";

/**
 * GCP project holding the per-person service accounts, and nothing else:
 * the broker can manage accounts there and nowhere else (infra:
 * tofu/test-records).
 */
export const KEY_HOLDER_PROJECT = "cf-test-record-keys";

/**
 * Where a workstation keeps the personal key, which every repository that
 * reports reads, and what the broker's accounts are named.
 */
export const LABS_KEY_NAMES: KeyNames = {
  dir: "commonfabric",
  legacy: {
    dir: "common-fabric",
    deliveryFiles: [
      "test-records-identity.json",
      "test-records-pending-identity.json",
      "test-records-key.json.new",
    ],
  },
  file: "test-records-key.json",
  accountPrefix: "test-records-gh-",
  accountProject: KEY_HOLDER_PROJECT,
};

/**
 * The broker of personal keys, which this repository runs for every
 * repository that reports: the key tool dispatches its minting workflow.
 */
export const LABS_KEY_BROKER: KeyBroker = {
  repository: REPO,
  mintWorkflow: "test-records-mint.yml",
  ref: "main",
  command: "deno task test-records-key",
  names: LABS_KEY_NAMES,
};

/**
 * Every repository that reports test records (infra: `relay_repositories`
 * in tofu/test-records). A minted key can write a submissions/local/
 * <username>/ folder in each one's dataset, and pull requests in each keep
 * a key alive. A key gets its folders when it is minted, so a key minted
 * before a repository was added writes there only once its holder mints
 * again.
 */
export const REPORTING_REPOSITORIES = ["commonfabric/labs", "commonfabric/cfs"];

/** Where this repository keeps its test-identity aliases, from its root. */
export const ALIAS_DIRECTORY = "tasks/test-identity-aliases";

/** Where this repository's runs' records go. */
export const LABS_STORE: RecordStore = commonfabricStore(REPO);

/**
 * This repository, as the record tools see it. `LABS` spreads it, and a
 * script holding a write token is handed this alone, loading none of the
 * topology.
 */
export const LABS_RECORDS: RecordsRepository = {
  name: REPO,
  store: LABS_STORE,
  aliases: ALIAS_DIRECTORY,
};

/**
 * Dataset prefixes whose submissions/local/<username>/ folders in
 * `LABS_STORE`'s bucket a minted key can write: the records area of each of
 * `REPORTING_REPOSITORIES`, this repository's among them, so a minted key
 * can always write where its uploads go. The minting workflow creates the
 * key holder's folder under each prefix.
 */
export const DATASET_PREFIXES: readonly string[] = REPORTING_REPOSITORIES.map(
  (name) => commonfabricStore(name).records,
);
