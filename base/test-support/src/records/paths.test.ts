import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  agentLabel,
  defaultSpoolRoot,
  recordingTestRoot,
  recordsDir,
  repositoryRoot,
  rootRelativePath,
  testRoot,
  writableSpool,
} from "./paths.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

describe("paths", () => {
  let outside: string;

  beforeEach(async () => {
    outside = await Deno.makeTempDir({ prefix: "test-records-paths-" });
  });

  afterEach(async () => {
    await Deno.remove(outside, { recursive: true }).catch(() => {});
  });

  describe("repositoryRoot()", () => {
    it("returns the directory holding .git when run inside a repository", () => {
      const root = repositoryRoot();
      expect(root).toBeDefined();
      expect(Deno.cwd().startsWith(root!)).toBe(true);

      // `.git` is a directory in an ordinary clone and a file holding a
      // `gitdir:` pointer in a worktree. The climb keys on the entry
      // existing, which `statSync()` answers for either shape, so asserting
      // which shape it is would fail wherever the checkout is a worktree --
      // and continuous integration, which uses a clone, would never see that.
      const stat = Deno.statSync(join(root!, ".git"));
      expect(stat.isDirectory || stat.isFile).toBe(true);
    });

    it("returns undefined outside any repository", () => {
      expect(repositoryRoot(outside)).toBeUndefined();
    });

    it("climbs from a nested directory to the same root", async () => {
      const nested = join(outside, "a", "b");
      await Deno.mkdir(join(outside, ".git"), { recursive: true });
      await Deno.mkdir(nested, { recursive: true });
      expect(repositoryRoot(nested)).toBe(outside);
    });
  });

  describe("testRoot()", () => {
    it("returns the absolute root the run names", () => {
      expect(testRoot((name) => name === "CF_TEST_ROOT" ? "/tree" : undefined))
        .toBe("/tree");
    });

    it("throws where the run names no root, or one that is not absolute", () => {
      for (const value of [undefined, "", "tree"]) {
        expect(() =>
          testRoot((name) => name === "CF_TEST_ROOT" ? value : undefined)
        ).toThrow("recording or skipping tests needs CF_TEST_ROOT");
      }
    });
  });

  describe("recordingTestRoot()", () => {
    it("returns the root where the run records", () => {
      const env = (name: string) =>
        ({ CF_TEST_RECORDS_DIR: "/spool", CF_TEST_ROOT: "/tree" })[name];
      expect(recordingTestRoot(env)).toBe("/tree");
    });

    it("returns undefined where the run does not record, root or none", () => {
      expect(recordingTestRoot(() => undefined)).toBeUndefined();
      expect(
        recordingTestRoot((name) =>
          name === "CF_TEST_ROOT" ? "/tree" : undefined
        ),
      ).toBeUndefined();
    });

    it("throws where the run records and names no root", () => {
      expect(() =>
        recordingTestRoot((name) =>
          name === "CF_TEST_RECORDS_DIR" ? "/spool" : undefined
        )
      ).toThrow("CF_TEST_ROOT");
    });
  });

  describe("rootRelativePath()", () => {
    it("returns the path from the root, forward-slashed", () => {
      expect(rootRelativePath(join(outside, "x", "file.ts"), outside))
        .toBe("x/file.ts");
    });

    it("names a file by the root it is given, whatever .git lies nearer it", async () => {
      // A repository vendoring another holds that one's checkout, `.git`
      // and all, inside its own tree.
      await Deno.mkdir(join(outside, "vendor", "labs", ".git"), {
        recursive: true,
      });
      expect(
        rootRelativePath(join(outside, "vendor", "labs", "a.test.ts"), outside),
      ).toBe("vendor/labs/a.test.ts");
    });

    it("throws for a file reached through a symbolic link the root does not name", async () => {
      // The paths are compared as written: whoever sets the root resolves
      // its links, so a file named through one is named from elsewhere.
      await Deno.mkdir(join(outside, "tree", "x"), { recursive: true });
      await Deno.writeTextFile(join(outside, "tree", "x", "file.ts"), "");
      await Deno.symlink(join(outside, "tree"), join(outside, "link"));
      expect(() =>
        rootRelativePath(
          join(outside, "link", "x", "file.ts"),
          join(outside, "tree"),
        )
      ).toThrow(/file\.ts is not inside .*CF_TEST_ROOT names/);
    });

    it("throws for a file the root does not hold", async () => {
      await Deno.mkdir(join(outside, "tree"));
      await Deno.writeTextFile(join(outside, "elsewhere.ts"), "");
      expect(() =>
        rootRelativePath(join(outside, "elsewhere.ts"), join(outside, "tree"))
      ).toThrow(/elsewhere\.ts is not inside .*CF_TEST_ROOT names/);
    });
  });

  describe("defaultSpoolRoot()", () => {
    it("prefers the explicit override", () => {
      const env = (name: string) =>
        name === "CF_TEST_RECORDS_SPOOL_ROOT" ? "/spool" : undefined;
      expect(defaultSpoolRoot(env)).toBe("/spool");
    });

    it("falls back from XDG_CACHE_HOME to HOME to USERPROFILE", () => {
      expect(
        defaultSpoolRoot((name) =>
          name === "XDG_CACHE_HOME" ? "/xdg" : undefined
        ),
      ).toBe(join("/xdg", "common-fabric", "test-records"));
      expect(
        defaultSpoolRoot((name) => name === "HOME" ? "/home/u" : undefined),
      ).toBe(join("/home/u", ".cache", "common-fabric", "test-records"));
      expect(
        defaultSpoolRoot((name) =>
          name === "USERPROFILE" ? "/Users/u" : undefined
        ),
      ).toBe(join("/Users/u", ".cache", "common-fabric", "test-records"));
      expect(defaultSpoolRoot(() => undefined)).toBeUndefined();
    });

    it("passes over a variable set to the empty string", () => {
      const env = (values: Record<string, string>) => (name: string) =>
        values[name];

      expect(
        defaultSpoolRoot(env({ XDG_CACHE_HOME: "", HOME: "/home/u" })),
      ).toBe(join("/home/u", ".cache", "common-fabric", "test-records"));
      expect(
        defaultSpoolRoot(env({ HOME: "", USERPROFILE: "/Users/u" })),
      ).toBe(join("/Users/u", ".cache", "common-fabric", "test-records"));
      expect(defaultSpoolRoot(env({ HOME: "", USERPROFILE: "" })))
        .toBeUndefined();
    });
  });

  describe("writableSpool()", () => {
    it("returns false where there is no spool, and true for one it may write", () => {
      expect(writableSpool(undefined)).toBe(false);
      expect(writableSpool(Deno.makeTempDirSync())).toBe(true);
    });
  });

  describe("recordsDir()", () => {
    it("treats an empty variable as recording off", () => {
      expect(recordsDir(() => "")).toBeUndefined();
    });
  });

  describe("agentLabel()", () => {
    it("returns the label only when the variable is non-empty", () => {
      expect(agentLabel(() => "probe")).toBe("probe");
      expect(agentLabel(() => "")).toBeUndefined();
    });

    it("names the harness an agent runs under", () => {
      expect(agentLabel((name) => name === "CLAUDECODE" ? "1" : undefined))
        .toBe("claude-code");
      expect(agentLabel((name) => name === "CURSOR_AGENT" ? "1" : undefined))
        .toBe("cursor");
      expect(
        agentLabel((name) => name === "CODEX_SANDBOX" ? "seatbelt" : undefined),
      )
        .toBe("codex");
      expect(
        agentLabel((name) =>
          name === "AI_AGENT" ? "claude-code_2-1-237_agent" : undefined
        ),
      ).toBe("agent");
    });

    it("keeps the deliberate label over the harness it runs under", () => {
      expect(
        agentLabel((name) =>
          name === "CF_TEST_AGENT"
            ? "labs-B"
            : name === "CLAUDECODE"
            ? "1"
            : undefined
        ),
      ).toBe("labs-B");
    });

    it("returns undefined for a shell with no agent in it", () => {
      expect(agentLabel((name) => name === "HOME" ? "/h" : undefined))
        .toBeUndefined();
    });
  });
});
