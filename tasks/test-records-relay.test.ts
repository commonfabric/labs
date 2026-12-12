import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** A run of a fork whose actor is not on the member list. */
const FORK_PAYLOAD = {
  workflow_run: {
    id: 987654,
    run_attempt: 2,
    name: "CI",
    event: "pull_request",
    head_sha: "a".repeat(40),
    head_branch: "feature-branch",
    run_started_at: "2026-08-17T20:30:00Z",
    repository: { full_name: "commonfabric/labs" },
    head_repository: { full_name: "fork/labs" },
    actor: { login: "someone", id: 999 },
  },
};

describe("test-records-relay", () => {
  describe("as a program", () => {
    const root = fromFileUrl(new URL("..", import.meta.url));
    let dir: string;

    beforeEach(async () => {
      dir = await Deno.makeTempDir({ prefix: "test-records-relay-main-" });
    });

    afterEach(async () => {
      await Deno.remove(dir, { recursive: true });
    });

    function run(args: string[]): Promise<Deno.CommandOutput> {
      return runDenoCommandWithTemporaryLock({
        root,
        args: (lockPath) => [
          "run",
          "--config",
          join(root, "deno.jsonc"),
          "--lock",
          lockPath,
          "--allow-read",
          "--allow-env",
          "--unstable-lazy-dynamic-imports",
          join(root, "tasks/ci.ts"),
          "records-relay",
          ...args,
        ],
        env: { TEST_RECORDS_MEMBER_ACTOR_IDS: "1,2" },
      });
    }

    it("exits 2 with the usage for a malformed command line", async () => {
      const { code, stdout, stderr } = await run(["--artifacts"]);
      expect(code).toBe(2);
      expect(new TextDecoder().decode(stdout)).toBe("");
      expect(new TextDecoder().decode(stderr)).toBe(
        "usage: records-relay --artifacts <dir> [--run-json <file>]\n" +
          "       records-relay --decide <payload> --listing <file>\n",
      );
    });

    it("decides with no network, printing the lines a workflow's output takes", async () => {
      // The program is given no network at all, so a decision reaching the
      // store, or anything else, would fail it.
      const payload = join(dir, "payload.json");
      await Deno.writeTextFile(payload, JSON.stringify(FORK_PAYLOAD));
      const listing = join(dir, "listing");
      await Deno.writeTextFile(listing, "test-records-tests-1-a2\n");
      const { code, stdout } = await run([
        "--decide",
        payload,
        "--listing",
        listing,
      ]);
      expect(code).toBe(0);
      expect(new TextDecoder().decode(stdout)).toBe(
        "ships=false\nattempt=2\n",
      );
    });

    it("exits 0 for a well-formed command line naming a fork run that ships nothing", async () => {
      const payload = join(dir, "payload.json");
      await Deno.writeTextFile(payload, JSON.stringify(FORK_PAYLOAD));
      const { code, stdout, stderr } = await run([
        "--artifacts",
        join(dir, "absent"),
        "--run-json",
        payload,
      ]);
      expect(new TextDecoder().decode(stderr)).toBe("");
      expect(code).toBe(0);
      expect(new TextDecoder().decode(stdout)).toContain("nothing ships");
    });
  });
});
