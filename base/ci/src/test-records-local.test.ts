import { expect } from "@std/expect";
import { assert } from "@std/assert";
import { dirname, fromFileUrl, join, resolve } from "@std/path";
import { stub } from "@std/testing/mock";

import {
  buildLocalContext,
  finishRunRecording,
  type LocalRepository,
  main,
  readPersonalKey,
  recordingChildEnv,
  type Shipper,
  shipSpool,
  type Spawn,
  spawnInherited,
  startRunRecording,
  sweepSpools,
} from "./test-records-local.ts";
import type { KeyNames } from "./personal-key.ts";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { commonfabricStore } from "./record-store.ts";
import { fileSuite, type Suite } from "./test-topology/suite.ts";
import {
  createRunSpool,
  FRAGMENT_PREFIX,
  FRAGMENT_SUFFIX,
  FragmentWriter,
  gunzipToText,
  KeyRefusedError,
  listSpools,
  listStagingSpools,
  RECORD_SCHEMA_VERSION,
  type ResultLine,
  type RunContext,
  SPOOL_STAGING_PREFIX,
  tryAdoptSpool,
} from "@commonfabric/test-support/records";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** Where the personal keys of the repository here live. */
const NAMES: KeyNames = {
  dir: "bakery",
  legacy: { dir: "old-bakery", deliveryFiles: ["oven-identity.json"] },
  file: "oven-key.json",
  accountPrefix: "bakery-gh-",
  accountProject: "bakery-keys",
};

/**
 * The repository the runs here record for, which is no real one. Its
 * topology is loaded only for a spool holding results, which no run here
 * shipping to it holds.
 */
const BAKERY: LocalRepository = {
  name: "commonfabric/bakery",
  store: commonfabricStore("commonfabric/bakery"),
  aliases: "aliases",
  topology: () => Promise.reject(new Error("no results to place")),
  keyNames: NAMES,
};

const KEY = {
  client_email: "test-records-gh-octocat@proj.iam.gserviceaccount.com",
  private_key: "unused by the stub transport",
  token_uri: "https://oauth2.googleapis.com/token",
  cf_username: "octocat",
};

const SHIPPER: Shipper = { key: KEY, repository: BAKERY, checkout: undefined };

const CONTEXT: RunContext = {
  schema: RECORD_SCHEMA_VERSION,
  line: "context",
  reportId: "01SHIPTEST00000000000000",
  repo: BAKERY.name,
  commit: "d".repeat(40),
  dirty: false,
  branch: "main",
  env: "local",
  os: "darwin",
  arch: "aarch64",
  denoVersion: "2.9.4",
  startedAt: "2026-08-17T22:00:00.000Z",
};

function okFetch(
  requests: { url: string; body: Uint8Array }[],
): typeof fetch {
  return ((input: URL | RequestInfo, init?: RequestInit) => {
    requests.push({ url: String(input), body: init?.body as Uint8Array });
    return Promise.resolve(new Response("{}", { status: 200 }));
  }) as typeof fetch;
}

describe("test-records-local", () => {
  let root: string;

  beforeEach(async () => {
    root = await Deno.makeTempDir({ prefix: "test-records-owner-" });
  });

  afterEach(async () => {
    await Deno.remove(root, { recursive: true }).catch(() => {});
  });

  describe("buildLocalContext()", () => {
    it("returns the given repository's name and this checkout's commit and machine facts", async () => {
      const context = await buildLocalContext(
        BAKERY,
        Deno.cwd(),
        () => undefined,
      );
      expect(context.repo).toBe("commonfabric/bakery");
      expect(context.commit).toMatch(/^[0-9a-f]{40}$/);
      expect(context.env).toBe("local");
      expect(context.denoVersion).toBe(Deno.version.deno);
      expect(context.agent).toBeUndefined();
    });

    it("carries the agent label when the variable is set", async () => {
      const context = await buildLocalContext(
        BAKERY,
        Deno.cwd(),
        (name) => name === "CF_TEST_AGENT" ? "probe-agent" : undefined,
      );
      expect(context.agent).toBe("probe-agent");
    });

    it("carries the branch when the checkout is on one", async () => {
      // The ambient checkout cannot drive this either way: continuous
      // integration builds a pull request from a detached merge commit, where
      // `git branch --show-current` is empty and the branch is left off. A
      // scratch repository on a named branch reaches it on every run.
      const repo = await Deno.makeTempDir({ prefix: "test-records-branch-" });
      try {
        const git = async (...args: string[]) => {
          const result = await new Deno.Command("git", {
            args: ["-C", repo, ...args],
            stdout: "null",
            stderr: "null",
          }).output();
          expect(result.success).toBe(true);
        };
        await git("init", "-b", "probe-branch");
        await git("config", "user.name", "Probe");
        await git("config", "user.email", "probe@example.invalid");
        await Deno.writeTextFile(`${repo}/probe.txt`, "probe\n");
        await git("add", "probe.txt");
        await git("commit", "-m", "probe");

        const context = await buildLocalContext(BAKERY, repo, () => undefined);
        expect(context.branch).toBe("probe-branch");
      } finally {
        await Deno.remove(repo, { recursive: true });
      }
    });

    it("stamps the seed of the commit it read, or the one the environment names", async () => {
      const repo = await Deno.makeTempDir({ prefix: "test-records-seed-" });
      try {
        const git = async (...args: string[]) => {
          const result = await new Deno.Command("git", {
            args: ["-C", repo, ...args],
            // Late on the 21st in the Pacific zone and early on the 22nd
            // in UTC, so reading the wrong zone reads the wrong day.
            env: { GIT_COMMITTER_DATE: "2026-09-21T23:30:00-07:00" },
            stdout: "null",
            stderr: "null",
          }).output();
          expect(result.success).toBe(true);
        };
        await git("init");
        await git("config", "user.name", "Probe");
        await git("config", "user.email", "probe@example.invalid");
        await Deno.writeTextFile(`${repo}/probe.txt`, "probe\n");
        await git("add", "probe.txt");
        await git("commit", "-m", "probe");

        const fromCommit = await buildLocalContext(
          BAKERY,
          repo,
          () => undefined,
        );
        expect(fromCommit.shuffleSeed).toBe(20260921);
        const overridden = await buildLocalContext(
          BAKERY,
          repo,
          (name) => name === "CF_TEST_SHUFFLE_SEED" ? "7" : undefined,
        );
        expect(overridden.shuffleSeed).toBe(7);
      } finally {
        await Deno.remove(repo, { recursive: true });
      }
    });

    it("falls back to unknown facts in a directory that does not exist", async () => {
      // Git cannot even be started in a missing directory.

      const context = await buildLocalContext(
        BAKERY,
        join(root, "absent"),
        () => undefined,
      );
      expect(context.commit).toBe("unknown");
      expect(context.branch).toBeUndefined();
      expect(context.dirty).toBe(false);
    });

    it("falls back to unknown facts outside a repository", async () => {
      const context = await buildLocalContext(BAKERY, root, () => undefined);
      expect(context.commit).toBe("unknown");
      expect(context.branch).toBeUndefined();
      expect(context.dirty).toBe(false);
    });
  });

  describe("readPersonalKey()", () => {
    it("returns undefined with the variable unset", () => {
      expect(readPersonalKey(NAMES, () => undefined)).toBeUndefined();
    });

    it("returns undefined for an unreadable key path", () => {
      expect(
        readPersonalKey(
          NAMES,
          (name) =>
            name === "CF_TEST_RECORDS_KEY_FILE"
              ? join(root, "absent.json")
              : undefined,
        ),
      ).toBeUndefined();
    });

    /** Whatever `read` warned of, with `console.warn` taken back after. */
    function warnings(read: () => void): string[] {
      const warned: string[] = [];
      const warn = console.warn;
      console.warn = (line: string) => warned.push(line);
      try {
        read();
      } finally {
        console.warn = warn;
      }
      return warned;
    }

    describe("with the variable unset", () => {
      const env = (name: string) =>
        name === "XDG_CONFIG_HOME" ? root : undefined;

      it("reads the key the key tool installs", async () => {
        await Deno.mkdir(join(root, "bakery"), { recursive: true });
        await Deno.writeTextFile(
          join(root, "bakery", "oven-key.json"),
          JSON.stringify(KEY),
        );
        expect(readPersonalKey(NAMES, env)).toEqual(KEY);
      });

      it("returns undefined, warning of nothing, with no key installed", () => {
        // A workstation that never opted in says nothing on every run.
        let key: unknown = KEY;
        expect(warnings(() => key = readPersonalKey(NAMES, env))).toEqual([]);
        expect(key).toBeUndefined();
      });

      it("reads the key under the home directory without XDG_CONFIG_HOME", async () => {
        await Deno.mkdir(join(root, ".config", "bakery"), {
          recursive: true,
        });
        await Deno.writeTextFile(
          join(root, ".config", "bakery", "oven-key.json"),
          JSON.stringify(KEY),
        );
        expect(
          readPersonalKey(NAMES, (name) => name === "HOME" ? root : undefined),
        )
          .toEqual(KEY);
        expect(readPersonalKey(NAMES, env)).toBeUndefined();
      });
    });

    it("returns undefined with the variable empty and a key installed", async () => {
      await Deno.mkdir(join(root, "bakery"), { recursive: true });
      await Deno.writeTextFile(
        join(root, "bakery", "oven-key.json"),
        JSON.stringify(KEY),
      );
      expect(
        readPersonalKey(
          NAMES,
          (name) =>
            name === "XDG_CONFIG_HOME"
              ? root
              : name === "CF_TEST_RECORDS_KEY_FILE"
              ? ""
              : undefined,
        ),
      ).toBeUndefined();
    });

    it("warns of a key file the variable names and that is missing", () => {
      const path = join(root, "absent.json");
      const warned = warnings(() =>
        readPersonalKey(
          NAMES,
          (name) => name === "CF_TEST_RECORDS_KEY_FILE" ? path : undefined,
        )
      );
      expect(warned).toHaveLength(1);
      expect(warned[0]).toContain(
        `test records: cannot read the reporting key at ${path}`,
      );
    });

    it("follows a key moved out of the legacy directory", async () => {
      const env = (name: string) =>
        name === "CF_TEST_RECORDS_KEY_FILE"
          ? join(root, "old-bakery", "oven-key.json")
          : undefined;
      // Nothing at either place: still no key.
      expect(readPersonalKey(NAMES, env)).toBeUndefined();
      await Deno.mkdir(join(root, "bakery"), { recursive: true });
      await Deno.writeTextFile(
        join(root, "bakery", "oven-key.json"),
        JSON.stringify(KEY),
      );
      expect(readPersonalKey(NAMES, env)).toEqual(KEY);
    });

    it("follows no other missing path to the shared directory", async () => {
      await Deno.mkdir(join(root, "bakery"), { recursive: true });
      await Deno.writeTextFile(
        join(root, "bakery", "oven-key.json"),
        JSON.stringify(KEY),
      );
      expect(
        readPersonalKey(
          NAMES,
          (name) =>
            name === "CF_TEST_RECORDS_KEY_FILE"
              ? join(root, "elsewhere", "oven-key.json")
              : undefined,
        ),
      ).toBeUndefined();
    });

    it("returns undefined for a file that is not a key", async () => {
      const path = join(root, "not-a-key.json");
      await Deno.writeTextFile(path, "{}");
      expect(
        readPersonalKey(
          NAMES,
          (name) => name === "CF_TEST_RECORDS_KEY_FILE" ? path : undefined,
        ),
      ).toBeUndefined();
    });
  });

  describe("startRunRecording()", () => {
    it("joins an enclosing run when the records variable is set", async () => {
      const recording = await startRunRecording(
        BAKERY,
        (name) => name === "CF_TEST_RECORDS_DIR" ? "/some/spool" : undefined,
      );
      expect(recording).toEqual({ mode: "join", dir: "/some/spool" });
      expect(recordingChildEnv(recording)).toEqual({});
    });

    it("is off when the spool root cannot be created", async () => {
      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      const blocking = join(root, "blocking-file");
      await Deno.writeTextFile(blocking, "not a directory");
      const recording = await startRunRecording(BAKERY, (name) => {
        if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
        if (name === "CF_TEST_RECORDS_SPOOL_ROOT") {
          return join(blocking, "root");
        }
        return undefined;
      });
      expect(recording).toEqual({ mode: "off" });
    });

    it("is off, with a warning, when the working directory is gone", async () => {
      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      const tree = join(root, "tree");
      await Deno.mkdir(tree);
      const cwd = Deno.cwd();
      using warned = stub(console, "warn");
      Deno.chdir(tree);
      try {
        await Deno.remove(tree);
        const recording = await startRunRecording(BAKERY, (name) => {
          if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
          if (name === "CF_TEST_RECORDS_SPOOL_ROOT") return root;
          return undefined;
        });
        expect(recording).toEqual({ mode: "off" });
      } finally {
        Deno.chdir(cwd);
      }
      expect(warned.calls.flatMap((call) => call.args).join("\n")).toContain(
        `cannot record this run under ${root}`,
      );
    });

    it("is off when no spool root can be derived at all", async () => {
      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      const recording = await startRunRecording(
        BAKERY,
        (name) => name === "CF_TEST_RECORDS_KEY_FILE" ? keyPath : undefined,
      );
      expect(recording).toEqual({ mode: "off" });
    });

    it("owns a run with the key its repository's names place, and no other", async () => {
      const env = (name: string) =>
        name === "XDG_CONFIG_HOME" || name === "CF_TEST_RECORDS_SPOOL_ROOT"
          ? root
          : undefined;
      await Deno.mkdir(join(root, "commonfabric"), { recursive: true });
      await Deno.writeTextFile(
        join(root, "commonfabric", "test-records-key.json"),
        JSON.stringify(KEY),
      );
      expect(await startRunRecording(BAKERY, env)).toEqual({ mode: "off" });
      await Deno.mkdir(join(root, "bakery"), { recursive: true });
      await Deno.writeTextFile(
        join(root, "bakery", "oven-key.json"),
        JSON.stringify(KEY),
      );
      const recording = await startRunRecording(BAKERY, env);
      assert(recording.mode === "own");
      recording.spool.close();
    });

    it("is off with neither a run nor a key", async () => {
      const recording = await startRunRecording(BAKERY, () => undefined);
      expect(recording).toEqual({ mode: "off" });
    });

    it("owns a run when a key file is present", async () => {
      // Its producers name their files relative to its working directory,
      // with every symbolic link resolved, and that directory places them,
      // though no `.git` lies above it.
      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      const tree = join(root, "tree");
      await Deno.mkdir(tree);
      const link = join(root, "link");
      await Deno.symlink(tree, link);
      const cwd = Deno.cwd();
      Deno.chdir(link);
      try {
        const recording = await startRunRecording(BAKERY, (name) => {
          if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
          if (name === "CF_TEST_RECORDS_SPOOL_ROOT") return root;
          return undefined;
        });
        assert(recording.mode === "own");
        const real = Deno.realPathSync(tree);
        expect(recordingChildEnv(recording)).toEqual({
          CF_TEST_RECORDS_DIR: recording.spool.dir,
          CF_TEST_ROOT: real,
          CF_TEST_SHUFFLE_SEED: String(recording.context.shuffleSeed),
        });
        expect(recording.checkout).toBe(real);
        expect(real).not.toBe(link);
        recording.spool.close();
      } finally {
        Deno.chdir(cwd);
      }
    });
  });

  describe("shipSpool()", () => {
    it("leaves a spool with no readable context in place", async () => {
      const dir = join(root, "run-01NOCONTEXT0000000000000");
      await Deno.mkdir(dir);
      const shipped = await shipSpool(dir, SHIPPER, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: okFetch([]),
      });
      expect(shipped).toBe(false);
      expect((await listSpools(root)).length).toBe(1);
    });

    it("uploads one gzipped object under the holder's prefix and deletes the spool", async () => {
      const spool = await createRunSpool(root, CONTEXT);
      const writer = FragmentWriter.open(spool.dir);
      writer?.append({
        line: "record",
        test: { k: "unit", s: "bakery", n: "glaze > sets" },
        outcome: "pass",
        durationMs: 3,
      });
      writer?.close();
      spool.close();

      const requests: { url: string; body: Uint8Array }[] = [];
      const shipped = await shipSpool(spool.dir, SHIPPER, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: okFetch(requests),
      });
      expect(shipped).toBe(true);
      expect(requests.length).toBe(1);
      const bodyText = new TextDecoder().decode(requests[0]!.body);
      expect(bodyText).toContain(
        '"name":"bakery/test-records/submissions/local/octocat/' +
          'v1/2026/08/17/01SHIPTEST00000000000000-main.ndjson"',
      );
      expect(await listSpools(root)).toEqual([]);
    });

    it("warns about the lines it dropped and ships the rest", async () => {
      const spool = await createRunSpool(root, CONTEXT);
      const writer = FragmentWriter.open(spool.dir);
      writer?.append({
        line: "record",
        test: { k: "unit", s: "bakery", n: "glaze > sets" },
        outcome: "pass",
        durationMs: 3,
      });
      writer?.close();
      await Deno.writeTextFile(
        join(spool.dir, `${FRAGMENT_PREFIX}torn${FRAGMENT_SUFFIX}`),
        '{"line":"rec',
      );
      spool.close();

      const warned: string[] = [];
      const requests: { url: string; body: Uint8Array }[] = [];
      const shipped = await shipSpool(spool.dir, SHIPPER, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: okFetch(requests),
        warn: (message) => warned.push(message),
      });
      expect(shipped).toBe(true);
      expect(warned).toEqual([
        `dropped a torn final line in ${FRAGMENT_PREFIX}torn${FRAGMENT_SUFFIX}`,
      ]);
      const payload = findGzipStart(requests[0]!.body);
      const ndjson = await gunzipToText(
        requests[0]!.body.slice(payload.start, payload.end),
      );
      expect(ndjson).toContain('"n":"glaze > sets"');
    });

    it("treats an object already in the store as shipped and deletes the spool", async () => {
      const spool = await createRunSpool(root, CONTEXT);
      spool.close();
      const warned: string[] = [];
      const shipped = await shipSpool(spool.dir, SHIPPER, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: (() =>
          Promise.resolve(
            new Response("precondition failed", { status: 412 }),
          )) as typeof fetch,
        warn: (message) => warned.push(message),
      });
      expect(shipped).toBe(true);
      expect(warned).toEqual([
        "bakery/test-records/submissions/local/octocat/" +
        "v1/2026/08/17/01SHIPTEST00000000000000-main.ndjson was already " +
        "in the store; treating it as shipped",
      ]);
      expect(await listSpools(root)).toEqual([]);
    });

    it("leaves the spool in place when the key cannot sign a token", async () => {
      // With no token minter given, the spool ships under a token the key
      // itself signs for, and a private key that is not one signs nothing.

      const spool = await createRunSpool(root, CONTEXT);
      spool.close();
      const warned: string[] = [];
      const shipped = await shipSpool(spool.dir, SHIPPER, {
        fetchImpl: (() => {
          throw new Error("nothing must ship");
        }) as unknown as typeof fetch,
        warn: (message) => warned.push(message),
      });
      expect(shipped).toBe(false);
      expect(warned.length).toBe(1);
      expect(warned[0]).toMatch(
        new RegExp(
          `^shipping ${spool.dir} failed; it stays for a later sweep: `,
        ),
      );
      expect(await listSpools(root)).toEqual([spool.dir]);
    });

    it("says so, keeping the spool, when Google refuses the key", async () => {
      const spool = await createRunSpool(root, CONTEXT);
      spool.close();
      const warned: string[] = [];
      for (
        const refusal of [
          new KeyRefusedError("the token endpoint refused the key"),
          new Error("token exchange failed: HTTP 503"),
        ]
      ) {
        const shipped = await shipSpool(spool.dir, SHIPPER, {
          mintToken: () => Promise.reject(refusal),
          warn: (message) => warned.push(message),
        });
        expect(shipped).toBe(false);
      }
      expect(warned).toEqual([
        "Google no longer accepts the reporting key (the token endpoint " +
        "refused the key), so test runs here are not reported; their " +
        "records stay spooled, and the key tool's setup command makes a " +
        "new key",
        `shipping ${spool.dir} failed; it stays for a later sweep: ` +
        "Error: token exchange failed: HTTP 503",
      ]);
      expect(await listSpools(root)).toEqual([spool.dir]);
    });

    it("leaves the spool in place when the create fails", async () => {
      const spool = await createRunSpool(root, CONTEXT);
      spool.close();
      const shipped = await shipSpool(spool.dir, SHIPPER, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: (() =>
          Promise.resolve(
            new Response("denied", { status: 403 }),
          )) as typeof fetch,
      });
      expect(shipped).toBe(false);
      expect((await listSpools(root)).length).toBe(1);
    });

    describe("given the results its tests wrote", () => {
      /** One results line for a test of `file`, run in `variant` if named. */
      const result = (
        file: string,
        name: string[],
        outcome: "pass" | "fail",
        variant?: string,
      ): ResultLine => ({
        line: "result",
        file,
        name,
        outcome,
        durationMs: 2,
        ...(variant === undefined ? {} : { variant }),
      });

      /**
       * A suite running each of `files` with `deno test`, in `variant` if
       * named, recorded as `scope` with names qualified by file if asked.
       */
      const suite = (
        id: string,
        scope: string,
        files: string[],
        { variant, qualifiedByFile = false }: {
          variant?: string;
          qualifiedByFile?: boolean;
        } = {},
      ): Suite =>
        fileSuite({
          id,
          ...(variant === undefined ? {} : { variant }),
          needs: [],
          parts: [{
            packageDir: scope,
            flags: [],
            records: { kind: "unit", scope, qualifiedByFile },
            files,
          }],
        });

      /**
       * Ships a spool whose tests wrote `lines`, beside one record a
       * producer spooled, from a checkout at `checkout` whose topology is
       * `suites`, and returns the records shipped, what was warned, and the
       * roots the topology was read at.
       */
      async function shipResults(
        lines: readonly ResultLine[],
        suites: Suite[],
        checkout: string | undefined,
      ) {
        const spool = await createRunSpool(root, CONTEXT);
        const writer = FragmentWriter.open(spool.dir);
        writer?.append({
          line: "record",
          test: { k: "gate", s: "repo", n: "icing" },
          outcome: "pass",
          durationMs: 1,
        });
        writer?.close();
        await Deno.writeTextFile(
          join(spool.dir, "results-01BAKE0000000000000000000.ndjson"),
          lines.map((line) => JSON.stringify(line) + "\n").join(""),
        );
        spool.close();
        const roots: string[] = [];
        const warned: string[] = [];
        const requests: { url: string; body: Uint8Array }[] = [];
        const shipped = await shipSpool(spool.dir, {
          key: KEY,
          repository: {
            ...BAKERY,
            topology: (at) => {
              roots.push(at);
              return Promise.resolve(suites);
            },
          },
          checkout,
        }, {
          mintToken: () => Promise.resolve("stub-token"),
          fetchImpl: okFetch(requests),
          warn: (message) => warned.push(message),
        });
        expect(shipped).toBe(true);
        expect(await listSpools(root)).toEqual([]);
        const payload = findGzipStart(requests[0]!.body);
        const ndjson = await gunzipToText(
          requests[0]!.body.slice(payload.start, payload.end),
        );
        const records = ndjson.trimEnd().split("\n").slice(1).map((line) =>
          JSON.parse(line)
        ).map(({ test, outcome }) => [test, outcome]);
        return { records, warned, roots };
      }

      it("ships them under the kind and scope the command of the suite holding each file in the variant it ran in declares", async () => {
        // One file, run once in no variant and once in "hot", is two
        // suites' unit.

        const shipped = await shipResults([
          result("oven/bake.test.ts", ["bake", "rises"], "pass"),
          result("oven/bake.test.ts", ["bake", "browns"], "pass", "hot"),
          result("glaze/set.test.ts", ["set"], "fail"),
        ], [
          suite("oven", "oven", ["oven/bake.test.ts"]),
          suite("oven-hot", "oven-hot", ["oven/bake.test.ts"], {
            variant: "hot",
          }),
          suite("glaze", "glaze", ["glaze/set.test.ts"]),
        ], "/bakery");
        expect(shipped).toEqual({
          records: [
            [{ k: "gate", s: "repo", n: "icing" }, "pass"],
            [{ k: "unit", s: "oven", n: "bake > rises" }, "pass"],
            [
              { k: "unit", s: "oven-hot", n: "bake > browns", v: "hot" },
              "pass",
            ],
            [{ k: "unit", s: "glaze", n: "set" }, "fail"],
          ],
          warned: [],
          roots: ["/bakery"],
        });
      });

      it("names the tests of a suite whose names are qualified by file with their file, as a lane does", async () => {
        const shipped = await shipResults([
          result("oven/bake.test.ts", ["bake", "rises"], "pass"),
          result("glaze/set.test.ts", ["set"], "fail"),
        ], [
          suite("oven", "oven", ["oven/bake.test.ts"], {
            qualifiedByFile: true,
          }),
          suite("glaze", "glaze", ["glaze/set.test.ts"], {
            qualifiedByFile: false,
          }),
        ], "/bakery");
        expect(shipped).toEqual({
          records: [
            [{ k: "gate", s: "repo", n: "icing" }, "pass"],
            [
              { k: "unit", s: "oven", n: "oven/bake.test.ts::bake > rises" },
              "pass",
            ],
            [{ k: "unit", s: "glaze", n: "set" }, "fail"],
          ],
          warned: [],
          roots: ["/bakery"],
        });
      });

      it("leaves out, warning, those of a file no suite of its variant holds, or several record differently", async () => {
        const shipped = await shipResults([
          result("oven/bake.test.ts", ["rises"], "pass"),
          result("oven/hot.test.ts", ["browns"], "pass"),
          result("oven/cool.test.ts", ["sets"], "pass", "hot"),
          result("oven/hot.test.ts", ["chars"], "pass", "cold"),
          result("crumb/stray.test.ts", ["falls"], "fail"),
        ], [
          suite("oven", "oven", ["oven/bake.test.ts", "oven/cool.test.ts"]),
          suite("oven-again", "pantry", ["oven/bake.test.ts"]),
          suite("oven-hot", "oven", ["oven/hot.test.ts"], { variant: "hot" }),
        ], "/bakery");
        expect(shipped).toEqual({
          records: [[{ k: "gate", s: "repo", n: "icing" }, "pass"]],
          warned: [
            "the results of oven/bake.test.ts are not recorded: suites " +
            "record them as unit/oven, unit/pantry",
            "the results of oven/hot.test.ts are not recorded: suites " +
            "record them as nothing",
            "the results of oven/cool.test.ts in hot are not recorded: " +
            "suites record them as nothing",
            "the results of oven/hot.test.ts in cold are not recorded: " +
            "suites record them as nothing",
            "the results of crumb/stray.test.ts are not recorded: suites " +
            "record them as nothing",
          ],
          roots: ["/bakery"],
        });
      });

      it("passes on what reading the results warned of, and ships the rest", async () => {
        const unread = { ...result("glaze.test.ts", ["sets"], "pass") };
        const shipped = await shipResults(
          [result("glaze.test.ts", ["melts"], "fail"), {
            ...unread,
            durationMs: -1,
          }],
          [suite("glaze", "bakery", ["glaze.test.ts"])],
          "/work",
        );
        expect(shipped.records).toEqual([
          [{ k: "gate", s: "repo", n: "icing" }, "pass"],
          [{ k: "unit", s: "bakery", n: "melts" }, "fail"],
        ]);
        expect(shipped.warned).toEqual([
          expect.stringContaining("dropped a line no reader accepts in"),
        ]);
      });

      it("ships the rest, warning, from a run that started outside a checkout", async () => {
        const shipped = await shipResults(
          [result("oven/bake.test.ts", ["rises"], "pass")],
          [suite("oven", "oven", ["oven/bake.test.ts"])],
          undefined,
        );
        expect(shipped.records).toEqual([
          [{ k: "gate", s: "repo", n: "icing" }, "pass"],
        ]);
        expect(shipped.roots).toEqual([]);
        expect(shipped.warned).toEqual([
          "the results of oven/bake.test.ts are not recorded: no checkout " +
          "places them",
        ]);
      });
    });
  });

  describe("sweepSpools()", () => {
    it("ships released spools and skips the one it owns", async () => {
      const orphan = await createRunSpool(root, {
        ...CONTEXT,
        reportId: "01ORPHAN0000000000000000",
      });
      orphan.close();
      const own = await createRunSpool(root, {
        ...CONTEXT,
        reportId: "01OWNED00000000000000000",
      });

      const requests: { url: string; body: Uint8Array }[] = [];
      await sweepSpools(root, SHIPPER, own.dir, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: okFetch(requests),
      });
      expect(requests.length).toBe(1);
      expect(await listSpools(root)).toEqual([own.dir]);
      own.close();
    });

    it("leaves a released spool stamped with another repository's name", async () => {
      const foreign = await createRunSpool(root, {
        ...CONTEXT,
        reportId: "01FOREIGN000000000000000",
        repo: "commonfabric/pantry",
      });
      foreign.close();
      const orphan = await createRunSpool(root, {
        ...CONTEXT,
        reportId: "01ORPHAN0000000000000000",
      });
      orphan.close();

      const requests: { url: string; body: Uint8Array }[] = [];
      await sweepSpools(root, SHIPPER, undefined, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: okFetch(requests),
      });
      expect(requests.length).toBe(1);
      expect(new TextDecoder().decode(requests[0]!.body)).toContain(
        "01ORPHAN0000000000000000",
      );
      expect(await listSpools(root)).toEqual([foreign.dir]);
    });

    it("leaves a spool whose owner still holds it", async () => {
      const live = await createRunSpool(root, CONTEXT);
      const requests: { url: string; body: Uint8Array }[] = [];
      try {
        await sweepSpools(root, SHIPPER, undefined, {
          mintToken: () => Promise.resolve("stub-token"),
          fetchImpl: okFetch(requests),
        });
        expect(requests).toEqual([]);
        expect(await listSpools(root)).toEqual([live.dir]);
      } finally {
        live.close();
      }
    });

    it("deletes an abandoned staging directory and keeps a held one", async () => {
      const abandoned = join(
        root,
        `${SPOOL_STAGING_PREFIX}01ABANDONED000000000000`,
      );
      const held = join(root, `${SPOOL_STAGING_PREFIX}01HELD00000000000000000`);
      await Deno.mkdir(abandoned);
      await Deno.mkdir(held);
      const owner = await tryAdoptSpool(held);
      assert(owner !== undefined);
      try {
        await sweepSpools(root, SHIPPER, undefined, {
          mintToken: () => Promise.resolve("stub-token"),
          fetchImpl: okFetch([]),
        });
        expect(await listStagingSpools(root)).toEqual([held]);
      } finally {
        owner.close();
      }
    });

    it({
      name: "warns when an abandoned staging directory cannot be deleted",
      // Removing an entry needs write permission on the directory holding
      // it, which the superuser has regardless of the mode.
      ignore: Deno.build.os === "windows" || Deno.uid() === 0,
      async fn() {
        const abandoned = join(
          root,
          `${SPOOL_STAGING_PREFIX}01ABANDONED000000000000`,
        );
        await Deno.mkdir(abandoned);
        await Deno.chmod(root, 0o555);
        const warned: string[] = [];
        try {
          await sweepSpools(root, SHIPPER, undefined, {
            mintToken: () => Promise.resolve("stub-token"),
            fetchImpl: okFetch([]),
            warn: (message) => warned.push(message),
          });
        } finally {
          await Deno.chmod(root, 0o755);
        }
        expect(warned.length).toBe(1);
        expect(warned[0]).toMatch(
          new RegExp(`^deleting abandoned ${abandoned} failed: `),
        );
        expect(await listStagingSpools(root)).toEqual([abandoned]);
      },
    });
  });

  describe("finishRunRecording()", () => {
    it("ships the owned spool and sweeps the root", async () => {
      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      const env = (name: string) => {
        if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
        if (name === "CF_TEST_RECORDS_SPOOL_ROOT") return root;
        return undefined;
      };
      const recording = await startRunRecording(BAKERY, env);
      assert(recording.mode === "own");

      const requests: { url: string; body: Uint8Array }[] = [];
      await finishRunRecording(recording, {
        mintToken: () => Promise.resolve("stub-token"),
        fetchImpl: okFetch(requests),
      });
      expect(requests.length).toBe(1);
      const gzipStart = findGzipStart(requests[0]!.body);
      const ndjson = await gunzipToText(requests[0]!.body.slice(
        gzipStart.start,
        gzipStart.end,
      ));
      const context = JSON.parse(ndjson.trimEnd().split("\n")[0]!);
      expect(context.line).toBe("context");
      expect(context.env).toBe("local");
      expect(context.repo).toBe(BAKERY.name);
      expect(requests[0]!.url).toContain(`/b/${BAKERY.store.bucket}/o?`);
      expect(new TextDecoder().decode(requests[0]!.body)).toMatch(
        /"name":"bakery\/test-records\/submissions\/local\/octocat\//,
      );
      expect(await listSpools(root)).toEqual([]);
    });
  });
  describe("main()", () => {
    let errors: string[];
    const error = console.error;

    beforeEach(() => {
      errors = [];
      console.error = (line: string) => errors.push(line);
    });

    afterEach(() => {
      console.error = error;
    });

    /** A spawner that records what it was asked to start and ends as told. */
    function fakeSpawn(
      status: Deno.CommandStatus,
      started: Parameters<Spawn>[] = [],
    ): Spawn {
      return (...call) => {
        started.push(call);
        return Promise.resolve(status);
      };
    }

    it("hands the command its spool and ships the run to the repository's store", async () => {
      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      const requests: { url: string; body: Uint8Array }[] = [];
      const code = await main(["--", "probe", "--flag"], {
        repository: BAKERY,
        env: (name) => {
          if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
          if (name === "CF_TEST_RECORDS_SPOOL_ROOT") return root;
          return undefined;
        },
        spawn: (command, args, _cwd, env) => {
          expect([command, args]).toEqual(["probe", ["--flag"]]);
          const writer = FragmentWriter.open(env.CF_TEST_RECORDS_DIR!);
          writer?.append({
            line: "record",
            test: { k: "unit", s: "bakery", n: "proof > rises" },
            outcome: "fail",
            durationMs: 3,
          });
          writer?.close();
          return Promise.resolve({ success: false, code: 3, signal: null });
        },
        ship: {
          mintToken: () => Promise.resolve("stub-token"),
          fetchImpl: okFetch(requests),
        },
      });
      expect(code).toBe(3);
      expect(requests.length).toBe(1);
      const body = new TextDecoder().decode(requests[0]!.body);
      expect(body).toContain(
        '"name":"bakery/test-records/submissions/local/octocat/',
      );
      const payload = findGzipStart(requests[0]!.body);
      expect(
        await gunzipToText(requests[0]!.body.slice(payload.start, payload.end)),
      ).toContain('"n":"proof > rises"');
      expect(await listSpools(root)).toEqual([]);
      expect(errors).toEqual([
        "test records: shipped a run of commonfabric/bakery to " +
        "gs://cf-ci-metadata/bakery/test-records",
      ]);
    });

    for (
      const [what, status] of [
        ["the store refuses", 403],
        ["the store already holds", 412],
      ] as const
    ) {
      it(`claims to have shipped nothing for a run ${what}`, async () => {
        const keyPath = join(root, "key.json");
        await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
        const warned: string[] = [];
        await main(["--", "probe"], {
          repository: BAKERY,
          env: (name) => {
            if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
            if (name === "CF_TEST_RECORDS_SPOOL_ROOT") return root;
            return undefined;
          },
          spawn: fakeSpawn({ success: true, code: 0, signal: null }),
          ship: {
            mintToken: () => Promise.resolve("stub-token"),
            fetchImpl: () => Promise.resolve(new Response("no", { status })),
            warn: (message) => warned.push(message),
          },
        });
        expect(errors).toEqual([]);
        expect(warned).toHaveLength(1);
      });
    }

    it("names to the command the directory it was started in as the root, not the working tree's root", async () => {
      // The command's tests name their files relative to that directory, as
      // they do under every other entry point that sets the root; a
      // repository runs it from its root to name them from there.

      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      const here = dirname(fromFileUrl(import.meta.url));
      const checkout = Deno.realPathSync(resolve(here, "../../.."));
      const started: Parameters<Spawn>[] = [];
      const cwd = Deno.cwd();
      Deno.chdir(here);
      try {
        const code = await main(["--", "probe"], {
          repository: BAKERY,
          env: (name) => {
            if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
            if (name === "CF_TEST_RECORDS_SPOOL_ROOT") return root;
            return undefined;
          },
          spawn: fakeSpawn({ success: true, code: 0, signal: null }, started),
          ship: {
            mintToken: () => Promise.resolve("stub-token"),
            fetchImpl: okFetch([]),
          },
        });
        expect(code).toBe(0);
      } finally {
        Deno.chdir(cwd);
      }
      expect(started).toEqual([["probe", [], Deno.realPathSync(here), {
        CF_TEST_RECORDS_DIR: expect.any(String),
        CF_TEST_ROOT: Deno.realPathSync(here),
        CF_TEST_SHUFFLE_SEED: expect.stringMatching(/^\d{8}$/),
      }]]);
      expect(checkout).not.toBe(Deno.realPathSync(here));
    });

    it("stamps the run with the seed its command is to shuffle by", async () => {
      const keyPath = join(root, "key.json");
      await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
      // The commit's seed, and the one the environment names instead.
      const { shuffleSeed } = await buildLocalContext(
        BAKERY,
        Deno.cwd(),
        () => undefined,
      );
      for (
        const [named, seed] of [[undefined, shuffleSeed], ["7", 7]] as const
      ) {
        const requests: { url: string; body: Uint8Array }[] = [];
        const started: Parameters<Spawn>[] = [];
        await main(["--", "probe"], {
          repository: BAKERY,
          env: (name) => {
            if (name === "CF_TEST_RECORDS_KEY_FILE") return keyPath;
            if (name === "CF_TEST_RECORDS_SPOOL_ROOT") return root;
            return name === "CF_TEST_SHUFFLE_SEED" ? named : undefined;
          },
          spawn: fakeSpawn({ success: true, code: 0, signal: null }, started),
          ship: {
            mintToken: () => Promise.resolve("stub-token"),
            fetchImpl: okFetch(requests),
          },
        });
        expect(started[0]![3].CF_TEST_SHUFFLE_SEED).toBe(String(seed));
        const payload = findGzipStart(requests[0]!.body);
        expect(
          await gunzipToText(
            requests[0]!.body.slice(payload.start, payload.end),
          ),
        ).toContain(`"shuffleSeed":${seed}`);
      }
      expect(shuffleSeed).not.toBe(7);
    });

    it("runs the command in its own working directory, recording nothing, with neither a run nor a key", async () => {
      // Not where an INIT_CWD it inherited names: the repository calling it
      // decides where its command runs by where it calls it from.

      const started: Parameters<Spawn>[] = [];
      const code = await main(["--", "probe"], {
        repository: BAKERY,
        env: (name) => name === "INIT_CWD" ? root : undefined,
        spawn: fakeSpawn({ success: true, code: 0, signal: null }, started),
      });
      expect(code).toBe(0);
      expect(errors).toEqual([]);
      expect(started).toEqual([["probe", [], Deno.cwd(), {}]]);
      expect(root).not.toBe(Deno.cwd());
    });

    it("reports the signal that terminated the command", async () => {
      const code = await main(["--", "/bin/sh"], {
        repository: BAKERY,
        env: () => undefined,
        spawn: fakeSpawn({ success: false, code: 143, signal: "SIGTERM" }),
      });
      expect(code).toBe(143);
      expect(errors).toEqual([
        "records-local: `/bin/sh` terminated by `SIGTERM`.",
      ]);
    });

    it("returns 127 for a command that cannot start", async () => {
      const code = await main(["--", "/no/such/binary"], {
        repository: BAKERY,
        env: () => undefined,
        spawn: () => Promise.reject(new Deno.errors.NotFound("no such binary")),
      });
      expect(code).toBe(127);
      expect(errors).toEqual([
        "records-local: cannot run /no/such/binary: NotFound: no such binary",
      ]);
    });

    for (
      const [what, args] of [
        ["no separator", ["probe"]],
        ["no command", ["--"]],
      ] as const
    ) {
      it(`returns 2, prints the usage, and runs nothing for ${what}`, async () => {
        const started: Parameters<Spawn>[] = [];
        const code = await main(args, {
          repository: BAKERY,
          env: () => undefined,
          spawn: fakeSpawn({ success: true, code: 0, signal: null }, started),
        });
        expect(code).toBe(2);
        expect(errors).toEqual(["usage: records-local -- <command...>"]);
        expect(started).toEqual([]);
      });
    }
  });

  describe("spawnInherited()", () => {
    it("resolves to the exit code of the command it started", async () => {
      const status = await spawnInherited(
        Deno.execPath(),
        ["eval", "Deno.exit(Deno.env.get('PROBE') === 'set' ? 3 : 4)"],
        root,
        { PROBE: "set" },
      );
      expect(status.code).toBe(3);
      expect(status.signal).toBeNull();
    });

    it("runs the command in the directory it is given, and not its own", async () => {
      const real = await Deno.realPath(root);
      const ranIn = (cwd: string) =>
        spawnInherited(
          Deno.execPath(),
          ["eval", `Deno.exit(Deno.cwd() === ${JSON.stringify(real)} ? 0 : 1)`],
          cwd,
          {},
        );
      expect((await ranIn(root)).code).toBe(0);
      expect((await ranIn(Deno.cwd())).code).toBe(1);
    });

    it("rejects for a command that does not exist", async () => {
      await expect(spawnInherited("/no/such/binary", [], root, {})).rejects
        .toThrow(Deno.errors.NotFound);
    });
  });

  describe("a signal asking the recorder to stop", {
    ignore: Deno.build.os === "windows",
  }, () => {
    const src = dirname(fromFileUrl(import.meta.url));
    const config = join(src, "../deno.jsonc");
    const recorder = JSON.stringify(
      new URL("./test-records-local.ts", import.meta.url).href,
    );

    /**
     * Runs `script` in a process of its own, which the signal is sent to,
     * holding open a socket that `WHILE_RECORDER_RUNS` waits on.
     */
    async function inProcess(script: string): Promise<Deno.CommandOutput> {
      const path = join(root, "recorder.ts");
      await Deno.writeTextFile(
        path,
        `const held = Deno.listen({ hostname: "127.0.0.1", port: 0 });
        Deno.env.set("RECORDER_PORT", String(held.addr.port));
        ${script}`,
      );
      return await runDenoCommandWithTemporaryLock({
        root: resolve(src, "../../.."),
        cwd: src,
        args: (
          lock,
        ) => [
          "run",
          "-A",
          "--no-check",
          "--lock",
          lock,
          "--config",
          config,
          path,
        ],
      });
    }

    /** What ends a command's source, to keep it going as long as that process. */
    const WHILE_RECORDER_RUNS = `
      const port = Number(Deno.env.get("RECORDER_PORT"));
      const recorder = await Deno.connect({ hostname: "127.0.0.1", port });
      await recorder.read(new Uint8Array(1));
    `;

    for (
      const [sent, number] of [["SIGHUP", 1], ["SIGINT", 2], ["SIGTERM", 15]]
    ) {
      it(`ships the run, and reports the signal, once the command ${sent} reached has ended`, async () => {
        // The command records one more test after the signal reaches it, and
        // exits claiming success.
        const command = `
          import { FragmentWriter } from "@commonfabric/test-support/records";
          Deno.addSignalListener("${sent}", () => {
            const writer = FragmentWriter.open(
              Deno.env.get("CF_TEST_RECORDS_DIR"),
            );
            writer.append({
              line: "record",
              test: { k: "unit", s: "bakery", n: "oven > cools" },
              outcome: "pass",
              durationMs: 1,
            });
            writer.close();
            Deno.exit(0);
          });
          Deno.kill(Deno.ppid, "${sent}");
          ${WHILE_RECORDER_RUNS}
        `;
        const keyPath = join(root, "key.json");
        await Deno.writeTextFile(keyPath, JSON.stringify(KEY));
        const shipped = join(root, "shipped");
        const { code, signal, stderr } = await inProcess(`
          import { main } from ${recorder};
          const env = ${
          JSON.stringify({
            CF_TEST_RECORDS_KEY_FILE: keyPath,
            CF_TEST_RECORDS_SPOOL_ROOT: root,
          })
        };
          Deno.exit(await main(
            ["--", Deno.execPath(), "eval", ${JSON.stringify(command)}],
            {
              repository: ${JSON.stringify(BAKERY)},
              env: (name) => env[name],
              ship: {
                mintToken: () => Promise.resolve("stub-token"),
                fetchImpl: async (_url, init) => {
                  await Deno.writeFile(${JSON.stringify(shipped)}, init.body);
                  return new Response("{}");
                },
              },
            },
          ));
        `);
        const said = new TextDecoder().decode(stderr);
        expect(signal, said).toBeNull();
        expect(code, said).toBe(128 + Number(number));
        expect(said).toContain(`terminated by \`${sent}\``);
        const body = await Deno.readFile(shipped);
        const payload = findGzipStart(body);
        expect(await gunzipToText(body.slice(payload.start, payload.end)))
          .toContain('"n":"oven > cools"');
        expect(await listSpools(root)).toEqual([]);
      });
    }

    for (
      const [what, terminal, ended] of [
        [
          "passes an interrupt on away from a terminal",
          false,
          { success: false, code: 130, signal: "SIGINT", stopped: true },
        ],
        [
          "leaves an interrupt on a terminal to reach the command by itself",
          true,
          { success: false, code: 4, signal: null, stopped: true },
        ],
      ] as const
    ) {
      it(what, async () => {
        // The recorder has the command exit, as its own answer to an
        // interrupt might, once it has handled the interrupt itself.
        const pid = JSON.stringify(join(root, "pid"));
        const command = `
          Deno.addSignalListener("SIGINT", () => {});
          Deno.addSignalListener("SIGUSR1", () => Deno.exit(4));
          Deno.writeTextFileSync(${pid}, String(Deno.pid));
          Deno.kill(Deno.ppid, "SIGINT");
          ${WHILE_RECORDER_RUNS}
        `;
        const { code, stdout, stderr } = await inProcess(`
          import { spawnInherited } from ${recorder};
          const ended = spawnInherited(
            Deno.execPath(),
            ["eval", ${JSON.stringify(command)}],
            Deno.cwd(),
            {},
            ${terminal},
          );
          const exit = () =>
            Deno.kill(Number(Deno.readTextFileSync(${pid})), "SIGUSR1");
          Deno.addSignalListener("SIGINT", exit);
          const status = await ended;
          Deno.removeSignalListener("SIGINT", exit);
          console.log(JSON.stringify(status));
        `);
        expect(code, new TextDecoder().decode(stderr)).toBe(0);
        expect(JSON.parse(new TextDecoder().decode(stdout))).toEqual(ended);
      });
    }
  });
});

/** Byte offsets of the multipart payload between headers and tail. */
function findGzipStart(bytes: Uint8Array): { start: number; end: number } {
  const pattern = new TextEncoder().encode("\r\n\r\n");
  const matches: number[] = [];
  outer: for (let i = 0; i <= bytes.length - pattern.length; i++) {
    for (let j = 0; j < pattern.length; j++) {
      if (bytes[i + j] !== pattern[j]) continue outer;
    }
    matches.push(i);
  }
  const tail = new TextEncoder().encode("\r\n--");
  let end = -1;
  outer: for (let i = bytes.length - tail.length; i >= 0; i--) {
    for (let j = 0; j < tail.length; j++) {
      if (bytes[i + j] !== tail[j]) continue outer;
    }
    end = i;
    break;
  }
  return { start: matches[1]! + 4, end };
}
