import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import {
  ALIAS_DIRECTORY,
  CI_WORKFLOW,
  DATASET_PREFIXES,
  LABS_KEY_BROKER,
  LABS_STORE,
  REPO,
  REPORTING_REPOSITORIES,
} from "./test-records-config.ts";
import { LABS } from "./ci-repository.ts";
import { ALIAS_FILE_SUFFIX } from "@commonfabric/test-support/records";
import { describe, it } from "@commonfabric/test-support/test";

/** The root of this checkout. */
const ROOT = fromFileUrl(new URL("..", import.meta.url));

describe("test-records-config", () => {
  describe("REPO", () => {
    it("names this repository", () => {
      expect(REPO).toBe("commonfabric/labs");
    });
  });

  describe("LABS_STORE", () => {
    it("keeps both areas in the infra-managed bucket", () => {
      expect(LABS_STORE).toEqual({
        bucket: "cf-ci-metadata",
        records: "labs/test-records",
        selection: "labs/test-selection",
      });
    });
  });

  describe("DATASET_PREFIXES", () => {
    it("submits records only where a minted key can write", () => {
      expect(DATASET_PREFIXES).toContain(LABS_STORE.records);
      expect(DATASET_PREFIXES).not.toContain(LABS_STORE.selection);
    });

    it("holds the records area of each reporting repository", () => {
      expect(REPORTING_REPOSITORIES).toContain(REPO);
      expect(DATASET_PREFIXES).toEqual(
        REPORTING_REPOSITORIES.map((name) =>
          `${name.slice("commonfabric/".length)}/test-records`
        ),
      );
      expect(DATASET_PREFIXES).toContain("cfs/test-records");
      expect(DATASET_PREFIXES).not.toContain("cfs/test-selection");
    });
  });

  describe("ALIAS_DIRECTORY", () => {
    it("names a directory of this checkout holding alias files", async () => {
      const names: string[] = [];
      for await (const entry of Deno.readDir(join(ROOT, ALIAS_DIRECTORY))) {
        names.push(entry.name);
      }
      expect(names.some((name) => name.endsWith(ALIAS_FILE_SUFFIX))).toBe(
        true,
      );
    });
  });

  describe("LABS_KEY_BROKER", () => {
    it("names a minting workflow of this checkout's", async () => {
      // The key tool dispatches it with a recipient and collects the
      // delivery it seals to that recipient.
      expect(LABS_KEY_BROKER.repository).toBe(REPO);
      const text = await Deno.readTextFile(
        join(ROOT, ".github/workflows", LABS_KEY_BROKER.mintWorkflow),
      );
      expect(text).toContain("workflow_dispatch");
      expect(text).toContain("test-records-key-${{");
    });

    it("dispatches the minting workflow at this repository's default branch", () => {
      expect(LABS_KEY_BROKER.ref).toBe(LABS.defaultBranch);
    });

    it("names the task that runs the key tool through the dispatcher", async () => {
      // The tool's messages repeat the command, so a person can type it.
      const task = LABS_KEY_BROKER.command.match(/^deno task (\S+)$/)?.[1];
      expect(task).toBeDefined();
      const tasks = (await Deno.readTextFile(join(ROOT, "deno.jsonc")))
        .split("\n").filter((line) => line.includes(`"${task}":`));
      expect(tasks.length).toBe(1);
      expect(tasks[0]).toMatch(/\.\/tasks\/ci\.ts test-records-key"/);
    });
  });

  describe("CI_WORKFLOW", () => {
    it("names a workflow this checkout holds that runs the lanes", async () => {
      const text = await Deno.readTextFile(
        join(ROOT, ".github/workflows", CI_WORKFLOW),
      );
      expect(text).toContain("tasks/ci.ts lane");
    });
  });
});
