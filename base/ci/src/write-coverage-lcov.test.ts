import {
  assert,
  assertEquals,
  assertRejects,
  assertStringIncludes,
} from "@std/assert";
import { join, toFileUrl } from "@std/path";
import { stub } from "@std/testing/mock";
import { test } from "@commonfabric/test-support/test";
import {
  collectCoverageFiles,
  isCheckoutFile,
  isTrackedFile,
  main,
  normalizeLcovInstancePaths,
  parseFilesMissingTranspiledSource,
  parseFilesWithNoSource,
  relativeLcovSourcePaths,
  writeLcovReport,
} from "./write-coverage-lcov.ts";

/**
 * Whether the figures of the repositories these tests convert for count
 * `relativePath`: any `.ts` file other than a `.test.ts` file.
 */
function tracks(relativePath: string): boolean {
  return relativePath.endsWith(".ts") && !relativePath.endsWith(".test.ts");
}

test("normalizeLcovInstancePaths strips a per-instance query from SF lines", () => {
  assertEquals(
    normalizeLcovInstancePaths(
      "SF:/a/b/foo.ts?testRun=abc-123\nDA:1,1\nend_of_record",
    ),
    "SF:/a/b/foo.ts\nDA:1,1\nend_of_record",
  );
});

test("normalizeLcovInstancePaths leaves a plain path and non-SF lines unchanged", () => {
  const input = "SF:/a/b/foo.ts\nDA:1,1\nFN:2,x\nend_of_record";
  assertEquals(normalizeLcovInstancePaths(input), input);
});

test("relativeLcovSourcePaths makes a path inside the root relative to it", () => {
  assertEquals(
    relativeLcovSourcePaths(
      [
        "SF:/home/me/checkout 🦆/runtime/a/mod.ts",
        "DA:1,1",
        "end_of_record",
        "SF:/home/me/checkout 🦆 other/b.ts",
        "SF:/elsewhere/c.ts",
      ].join("\n"),
      "/home/me/checkout 🦆",
    ),
    [
      "SF:runtime/a/mod.ts",
      "DA:1,1",
      "end_of_record",
      "SF:/home/me/checkout 🦆 other/b.ts",
      "SF:/elsewhere/c.ts",
    ].join("\n"),
  );
});

//
// Two cache-busting imports of one file arrive as two records; collapsing the
// suffix is what lets a downstream consumer accumulate them as one file.
//

test("normalizeLcovInstancePaths maps two instances of one file to the same path", () => {
  const out = normalizeLcovInstancePaths(
    [
      "SF:/a/foo.ts?testRun=1",
      "DA:1,1",
      "end_of_record",
      "SF:/a/foo.ts?testRun=2",
      "DA:1,0",
      "end_of_record",
    ].join("\n"),
  );
  assertEquals(
    out.split("\n").filter((line) => line.startsWith("SF:")),
    ["SF:/a/foo.ts", "SF:/a/foo.ts"],
  );
});

test("normalizeLcovInstancePaths handles CRLF input", () => {
  assertEquals(
    normalizeLcovInstancePaths(
      "SF:/a/foo.ts?testRun=1\r\nDA:1,1\r\nend_of_record",
    ),
    "SF:/a/foo.ts\nDA:1,1\nend_of_record",
  );
});

/**
 * Runs the conversion for `args` over the repository at `root`, and
 * returns the status it would exit with and what it printed, with
 * `console.log` as its standard output and `console.warn` and
 * `console.error` as its standard error.
 */
async function convert(
  args: string[],
  root = "/nonexistent-repository",
): Promise<{ code: number; stdout: string; stderr: string }> {
  const stdout: string[] = [];
  const stderr: string[] = [];
  const into = (lines: string[]) => (...data: unknown[]) => {
    lines.push(data.join(" "));
  };
  using _log = stub(console, "log", into(stdout));
  using _warn = stub(console, "warn", into(stderr));
  using _error = stub(console, "error", into(stderr));
  const code = await main(args, { tracks, root });
  return { code, stdout: stdout.join("\n"), stderr: stderr.join("\n") };
}

test("write-coverage-lcov prints usage and exits 2 without arguments", async () => {
  const result = await convert([]);
  assertEquals(result.code, 2);
  assertStringIncludes(result.stderr, "Usage:");
});

test("write-coverage-lcov writes an empty report when the profile dir is absent", async () => {
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const output = join(root, "out.lcov");
    const result = await convert([join(root, "missing"), output]);
    assertEquals(result.code, 0);
    assertEquals(await Deno.readTextFile(output), "");
    assertStringIncludes(result.stderr, "wrote an empty LCOV report");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov drops empty profiles and reports none remain", async () => {
  // An empty profile file is dropped, and with nothing left the script writes
  // an empty report rather than invoking `deno coverage` on it.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const profileDir = join(root, "raw");
    await Deno.mkdir(profileDir);
    await Deno.writeTextFile(join(profileDir, "empty.json"), "");
    const output = join(root, "out.lcov");

    const result = await convert([profileDir, output]);

    assertEquals(result.code, 0);
    assertEquals(await Deno.readTextFile(output), "");
    assertEquals([...Deno.readDirSync(profileDir)].length, 0);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

// Write a standalone module and a test that exercises it, run that test under
// coverage, and hand back the directory of raw V8 profiles it produced. The
// profiles are generated by the Deno running this test, which is the Deno the
// conversion reports them with — one version cannot read the transpiled sources
// another cached, so a report built by the other one drops every file.
async function generateSampleProfiles(root: string): Promise<string> {
  await Deno.writeTextFile(
    join(root, "sample.ts"),
    "export const add = (a: number, b: number): number => a + b;\n",
  );
  await Deno.writeTextFile(
    join(root, "sample.test.ts"),
    'import { add } from "./sample.ts";\n' +
      'Deno.test("add", () => {\n' +
      '  if (add(1, 2) !== 3) throw new Error("wrong");\n' +
      "});\n",
  );
  const rawDir = join(root, "raw");
  const generate = await new Deno.Command(Deno.execPath(), {
    args: [
      "test",
      "--no-check",
      "--no-lock",
      `--coverage=${rawDir}`,
      join(root, "sample.test.ts"),
    ],
    env: { DENO_COVERAGE_DIR: rawDir },
    stdout: "null",
    stderr: "null",
  }).output();
  assert(generate.success, "generating the sample coverage profile failed");
  return rawDir;
}

// A V8 coverage profile naming one script with one executed range. The shape is
// what `deno test --coverage` writes, so `deno coverage` reads it as a real
// profile and looks for the script's transpiled source.
async function writeProfileForSource(
  profileDir: string,
  name: string,
  sourcePath: string,
): Promise<void> {
  await Deno.writeTextFile(
    join(profileDir, name),
    JSON.stringify({
      scriptId: "9001",
      url: toFileUrl(sourcePath).href,
      functions: [
        {
          functionName: "",
          ranges: [{ startOffset: 0, endOffset: 1, count: 1 }],
          isBlockCoverage: true,
        },
      ],
    }),
  );
}

test("write-coverage-lcov converts real profiles to a normalized LCOV report", async () => {
  // The happy path: a real V8 coverage profile is generated from a standalone
  // test, then converted to an LCOV report with the instance-path suffix
  // stripped.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const rawDir = await generateSampleProfiles(root);

    const output = join(root, "out.lcov");
    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 0);
    const lcov = await Deno.readTextFile(output);
    // Named relative to the repository's root.
    assertStringIncludes(lcov, "SF:sample.ts\n");
    // The suffix stripper ran over the report, so no instance query survives.
    assert(
      !lcov.includes("?testRun="),
      "instance query survived normalization",
    );
    assertStringIncludes(result.stdout, "Wrote LCOV");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov joins a runner's own report to the converted profiles", async () => {
  // A runner that writes LCOV itself, such as coverage.py, leaves its report
  // among the profiles. The one report names both producers' files relative
  // to the root, and the runner's report needs no profile beside it.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const rawDir = await generateSampleProfiles(root);
    await Deno.writeTextFile(join(root, "tool.py"), "a = 1\nb = 2\n");
    const runner = `SF:${join(root, "tool.py")}\nDA:1,1\nDA:2,0\nend_of_record`;
    await Deno.writeTextFile(join(rawDir, "runner.lcov"), runner);

    const output = join(root, "out.lcov");
    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 0);
    const lcov = await Deno.readTextFile(output);
    assertStringIncludes(lcov, "SF:sample.ts\n");
    assertStringIncludes(lcov, "SF:tool.py\nDA:1,1\nDA:2,0\nend_of_record\n");
    assert(!lcov.includes(root), "a path inside the root stayed absolute");

    const alone = join(root, "alone");
    await Deno.mkdir(alone);
    await Deno.writeTextFile(join(alone, "runner.lcov"), runner);
    const aloneOutput = join(root, "alone.lcov");
    const aloneResult = await convert([alone, aloneOutput], root);
    assertEquals(aloneResult.code, 0);
    assertEquals(
      await Deno.readTextFile(aloneOutput),
      "SF:tool.py\nDA:1,1\nDA:2,0\nend_of_record\n",
    );
    assert(
      !aloneResult.stderr.includes("empty LCOV report"),
      "a directory holding a runner's report was called empty",
    );
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov refuses a runner's report naming a file the repository does not hold", async () => {
  // A reader in another checkout resolves each path against its own root, so
  // a path outside this one, or one naming nothing, would charge or credit a
  // file no reader can find.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    await Deno.writeTextFile(join(root, "tool.py"), "a = 1\n");
    const dir = join(root, "raw");
    await Deno.mkdir(dir);
    const deps = { root, tracks: () => true };
    const output = join(root, "out.lcov");
    const write = async (source: string) => {
      await Deno.writeTextFile(
        join(dir, "runner.lcov"),
        `SF:${source}\nDA:1,1\nend_of_record\n`,
      );
      return writeLcovReport(dir, output, deps);
    };
    for (const source of ["/elsewhere/b.py", "../tool.py", "gone.py"]) {
      assertEquals(await write(source), {
        ok: true,
        refused: [
          `${join(dir, "runner.lcov")}:1 names ${source}, which is not a ` +
          `file of the repository at ${root}`,
        ],
      });
      assertEquals(await Deno.readTextFile(output), "");
    }
    await Deno.writeTextFile(
      join(dir, "runner.lcov"),
      "SF:tool.py\nDA:1,1\nend_of_record\nSF:gone.py\nDA:1,1\nend_of_record\n",
    );
    const { refused } = await writeLcovReport(dir, output, deps);
    assertEquals(refused.length, 1);
    assertStringIncludes(refused[0]!, "runner.lcov:4 names gone.py,");
    for (const source of ["tool.py", join(root, "tool.py")]) {
      assertEquals(await write(source), { ok: true, refused: [] });
    }
    assertEquals(
      await Deno.readTextFile(output),
      "SF:tool.py\nDA:1,1\nend_of_record\n",
    );
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov writes everything but a refused runner's report, and exits 1 naming it", async () => {
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const rawDir = await generateSampleProfiles(root);
    await Deno.writeTextFile(join(root, "tool.py"), "a = 1\n");
    const report = (source: string) => `SF:${source}\nDA:1,1\nend_of_record\n`;
    for (const [name, source] of [["a", "gone.py"], ["b", "tool.py"]]) {
      await Deno.writeTextFile(join(rawDir, `${name}.lcov`), report(source!));
    }
    const output = join(root, "out.lcov");

    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 1);
    assertStringIncludes(result.stderr, "a.lcov:1 names gone.py,");
    assert(!result.stderr.includes("b.lcov"), result.stderr);
    const lcov = await Deno.readTextFile(output);
    assertStringIncludes(lcov, "SF:sample.ts\n");
    assertStringIncludes(lcov, report("tool.py"));
    assert(!lcov.includes("gone.py"), lcov);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("isCheckoutFile holds only for a file inside the checkout", async () => {
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    await Deno.mkdir(join(root, "tool"));
    await Deno.writeTextFile(join(root, "tool", "a.py"), "a = 1\n");
    for (const source of ["tool/a.py", join(root, "tool", "a.py")]) {
      assert(await isCheckoutFile(source, root), source);
    }
    for (
      const source of [
        "tool",
        "tool/gone.py",
        "tool/../tool/a.py",
        `../${root.split("/").at(-1)}/tool/a.py`,
        join(root, "..", "elsewhere.py"),
        `${root}-sibling/tool/a.py`,
      ]
    ) {
      assert(!(await isCheckoutFile(source, root)), source);
    }
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("isCheckoutFile follows a symbolic link, and holds only where it ends inside the checkout", async () => {
  const dir = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const root = join(dir, "checkout");
    const outside = join(dir, "checkout-sibling");
    for (const tree of [join(root, "tool"), outside]) {
      await Deno.mkdir(tree, { recursive: true });
      await Deno.writeTextFile(join(tree, "a.py"), "a = 1\n");
    }
    await Deno.symlink(join(root, "tool"), join(root, "within"));
    await Deno.symlink(outside, join(root, "out"));
    await Deno.symlink(join(outside, "a.py"), join(root, "out.py"));
    await Deno.symlink(root, join(dir, "linked"));

    // The checkout itself may be reached through a link.
    for (const at of [root, join(dir, "linked")]) {
      assert(await isCheckoutFile("within/a.py", at), at);
      assert(await isCheckoutFile("tool/a.py", at), at);
      assert(!(await isCheckoutFile("out/a.py", at)), at);
      assert(!(await isCheckoutFile("out.py", at)), at);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

test("write-coverage-lcov fails loudly on a runner's report it cannot read", async () => {
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const loop = join(root, "loop.lcov");
    await Deno.symlink(loop, loop);
    const result = await convert([root, join(root, "out", "out.lcov")], root);
    assertEquals(result.code, 1);
    assertStringIncludes(result.stderr, loop);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

// A file the coverage-debt metric tracks in the repository at `root`, which
// nothing has compiled, so the cache holds no transpiled form of it while the
// file is there to be read. Its name is unique, so no earlier run compiled it.
async function writeUncompiledTrackedFile(root: string): Promise<string> {
  const filePath = join(
    root,
    `.write-lcov-uncompiled.${Deno.pid}.${crypto.randomUUID()}.ts`,
  );
  await Deno.writeTextFile(
    filePath,
    "export const double = (n: number): number => n * 2;\n",
  );
  return filePath;
}

test("write-coverage-lcov fails when a tracked file is left out", async () => {
  // The dangerous case, because `deno coverage` exits zero and writes a report
  // that simply lacks the file: the report looks healthy, and every line of the
  // dropped file reads as uncovered downstream.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  const dropped = await writeUncompiledTrackedFile(root);
  try {
    const rawDir = await generateSampleProfiles(root);
    await writeProfileForSource(rawDir, "dropped.json", dropped);
    const output = join(root, "out.lcov");

    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 1);
    assertStringIncludes(result.stderr, "tracked file(s) out of");
    assertStringIncludes(result.stderr, ".write-lcov-uncompiled.");
    // The report of what did convert is written and named, so it can be read
    // while the failure is diagnosed. It is not announced on stdout as a
    // success, because the run failed.
    assertStringIncludes(
      result.stderr,
      "Wrote the LCOV report that did convert",
    );
    assertEquals(result.stdout.includes("Wrote LCOV coverage report"), false);
    const lcov = await Deno.readTextFile(output);
    assertStringIncludes(lcov, "sample.ts");
    assert(
      !lcov.includes(".write-lcov-uncompiled."),
      "the dropped file was in the report after all, so nothing was lost",
    );
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov fails when every file left out is a tracked file", async () => {
  // Same loss, but with nothing left to report, so `deno coverage` calls it an
  // error too. The exit status must still say the conversion broke rather than
  // let the empty report stand as a measurement.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  const dropped = await writeUncompiledTrackedFile(root);
  try {
    const profileDir = join(root, "raw");
    await Deno.mkdir(profileDir);
    await writeProfileForSource(profileDir, "dropped.json", dropped);
    const output = join(root, "out.lcov");

    const result = await convert([profileDir, output], root);

    assertEquals(result.code, 1);
    assertStringIncludes(result.stderr, "failed to convert");
    assertStringIncludes(result.stderr, "tracked file(s) out of");
    // An output file is still there for a caller that collects it as an
    // artifact, so the failure surfaces here rather than as a missing file.
    assertEquals(await Deno.readTextFile(output), "");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov succeeds when the profiles cover only test files", async () => {
  // `deno coverage` leaves test files out of a report by design, so a profile
  // set covering nothing else converts to nothing and it calls that an error.
  // No file was lost and nothing downstream tracks a test file, so the empty
  // report is honest and the conversion succeeds.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    await Deno.writeTextFile(
      join(root, "solo.test.ts"),
      'Deno.test("solo", () => {\n' +
        '  if (1 + 1 !== 2) throw new Error("wrong");\n' +
        "});\n",
    );
    const rawDir = join(root, "raw");
    const generate = await new Deno.Command(Deno.execPath(), {
      args: [
        "test",
        "--no-check",
        "--no-lock",
        `--coverage=${rawDir}`,
        join(root, "solo.test.ts"),
      ],
      env: { DENO_COVERAGE_DIR: rawDir },
      stdout: "null",
      stderr: "null",
    }).output();
    assert(generate.success, "generating the solo coverage profile failed");
    const output = join(root, "out.lcov");

    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 0);
    assertStringIncludes(result.stderr, "found nothing to report");
    assertEquals(await Deno.readTextFile(output), "");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov warns without failing when a dropped source is gone", async () => {
  // A source that is genuinely gone is a different message from a source that
  // is present with no transpiled form, and it is not a failure: no report
  // could name the file and nothing downstream tracks it.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const rawDir = await generateSampleProfiles(root);
    await writeProfileForSource(rawDir, "gone.json", join(root, "vanished.ts"));
    const output = join(root, "out.lcov");

    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 0);
    assertStringIncludes(result.stderr, "tracks nothing for");
    assertStringIncludes(result.stderr, "vanished.ts");
    assertStringIncludes(result.stdout, "Wrote LCOV coverage report");
    assertStringIncludes(await Deno.readTextFile(output), "sample.ts");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov succeeds when the file left out is outside the repository", async () => {
  // A test that copies a fixture project holding a configuration of its own
  // into a temporary directory and runs Deno there gets its modules compiled
  // under that configuration, where neither the conversion's configuration
  // nor none finds their transpiled form. Nothing downstream tracks a file
  // outside the repository, so that is a warning and the conversion
  // succeeds.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const project = join(root, "project");
    await Deno.mkdir(project);
    await Deno.writeTextFile(
      join(project, "deno.json"),
      JSON.stringify({ compilerOptions: { jsx: "react", jsxFactory: "h" } }),
    );
    await Deno.writeTextFile(
      join(project, "lib.ts"),
      "export const add = (a: number, b: number): number => a + b;\n",
    );
    await Deno.writeTextFile(
      join(project, "lib.test.ts"),
      'import { add } from "./lib.ts";\n' +
        'Deno.test("add", () => {\n' +
        '  if (add(1, 2) !== 3) throw new Error("wrong");\n' +
        "});\n",
    );
    const rawDir = join(root, "raw");
    const generate = await new Deno.Command(Deno.execPath(), {
      args: ["test", "--no-check", "--no-lock", `--coverage=${rawDir}`, "."],
      cwd: project,
      env: { DENO_COVERAGE_DIR: rawDir },
      stdout: "null",
      stderr: "null",
    }).output();
    assert(generate.success, "generating the project coverage profile failed");
    const output = join(root, "out.lcov");
    const repository = join(root, "repository");
    await Deno.mkdir(repository);

    const result = await convert([rawDir, output], repository);

    assertEquals(result.code, 0);
    assertStringIncludes(result.stderr, "tracks nothing for");
    assertStringIncludes(result.stderr, "lib.ts");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

/**
 * Runs `module` in a child Deno under `--no-config`, measured into `rawDir`
 * through DENO_COVERAGE_DIR as a lane measures a test's children.
 */
async function runUnconfigured(module: string, rawDir: string): Promise<void> {
  await Deno.writeTextFile(
    module,
    "export const add = (a: number, b: number): number => a + b;\n" +
      "add(1, 2);\n",
  );
  const generate = await new Deno.Command(Deno.execPath(), {
    args: ["run", "--no-config", "--no-lock", module],
    env: { DENO_COVERAGE_DIR: rawDir },
    stdout: "null",
    stderr: "null",
  }).output();
  assert(generate.success, "running the child under coverage failed");
}

// The conversion runs where these tests do, under the workspace's
// configuration, whose compiler options are not the defaults a child run
// under `--no-config` compiles with, so that is not where such a child's
// transpiled form is cached.

test("write-coverage-lcov converts what a child Deno ran under no configuration", async () => {
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const rawDir = join(root, "raw");
    await runUnconfigured(join(root, "child.ts"), rawDir);
    const output = join(root, "out.lcov");

    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 0);
    assertStringIncludes(await Deno.readTextFile(output), "SF:child.ts\n");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov joins what each configuration converts", async () => {
  // The usual lane: most of the profiles convert under the workspace's
  // configuration, and a child's under none.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  try {
    const rawDir = await generateSampleProfiles(root);
    await runUnconfigured(join(root, "child.ts"), rawDir);
    const output = join(root, "out.lcov");

    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 0);
    const lcov = await Deno.readTextFile(output);
    assertStringIncludes(lcov, "SF:sample.ts\n");
    assertStringIncludes(lcov, "SF:child.ts\n");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("write-coverage-lcov converts under no configuration even below one", async () => {
  // Deno looks for a configuration upward from where it runs, so a temporary
  // directory inside a configured tree would put the second conversion under
  // that tree's options rather than under none.
  const root = await Deno.makeTempDir({ prefix: "write-lcov-" });
  const temporary = Deno.env.get("TMPDIR");
  try {
    const configured = join(root, "configured");
    await Deno.mkdir(join(configured, "tmp"), { recursive: true });
    await Deno.writeTextFile(
      join(configured, "deno.json"),
      JSON.stringify({ compilerOptions: { jsx: "react", jsxFactory: "h" } }),
    );
    const rawDir = join(root, "raw");
    await runUnconfigured(join(root, "child.ts"), rawDir);
    const output = join(root, "out.lcov");
    Deno.env.set("TMPDIR", join(configured, "tmp"));

    const result = await convert([rawDir, output], root);

    assertEquals(result.code, 0);
    assertStringIncludes(await Deno.readTextFile(output), "SF:child.ts\n");
  } finally {
    if (temporary === undefined) Deno.env.delete("TMPDIR");
    else Deno.env.set("TMPDIR", temporary);
    await Deno.remove(root, { recursive: true });
  }
});

test("isTrackedFile agrees with what the coverage metric charges for", () => {
  // The metric is asked about a path relative to the repository's root, and
  // only about a file under that root.

  const asked: string[] = [];
  const recording = (relativePath: string) => {
    asked.push(relativePath);
    return relativePath !== "runtime/a/README.md";
  };
  assert(isTrackedFile("file:///repo/runtime/a/mod.ts", "/repo", recording));
  assert(isTrackedFile("file:///repo/tasks/a.ts", "/repo", recording));
  assert(!isTrackedFile("file:///elsewhere/mod.ts", "/repo", recording));
  // A sibling directory whose name merely starts with the root's name.
  assert(!isTrackedFile("file:///repo-other/mod.ts", "/repo", recording));
  // The cache-busting query some tests import with does not hide the path.
  assert(
    isTrackedFile(
      "file:///repo/runtime/a/mod.ts?testRun=x",
      "/repo",
      recording,
    ),
  );
  assert(!isTrackedFile("https://example.com/mod.ts", "/repo", recording));
  // In the repository, but a file the metric does not count, so losing it
  // from the report costs nothing.
  assert(
    !isTrackedFile("file:///repo/runtime/a/README.md", "/repo", recording),
  );
  assertEquals(asked, [
    "runtime/a/mod.ts",
    "tasks/a.ts",
    "runtime/a/mod.ts",
    "runtime/a/README.md",
  ]);
});

test("parseFilesMissingTranspiledSource reads every dropped file out of the warnings", () => {
  const stderr = [
    'Missing transpiled source code for: "file:///a/one.ts" (was it deleted after coverage was collected?). Skipping.',
    "Check file:///a/two.ts",
    'Source not found for "file:///a/gone.ts" (was it deleted after coverage was collected?). Skipping.',
    'Missing transpiled source code for: "file:///a/three.ts" (was it deleted after coverage was collected?). Skipping.',
  ].join("\n");
  assertEquals(parseFilesMissingTranspiledSource(stderr), [
    "file:///a/one.ts",
    "file:///a/three.ts",
  ]);
  assertEquals(parseFilesWithNoSource(stderr), ["file:///a/gone.ts"]);
});

test("the dropped-file parsers find nothing in output that reports no drop", () => {
  const stderr = "Lcov coverage report has been generated at x\n";
  assertEquals(parseFilesMissingTranspiledSource(stderr), []);
  assertEquals(parseFilesWithNoSource(stderr), []);
});

function dirEntry(name: string, isDirectory: boolean): Deno.DirEntry {
  return { name, isDirectory, isFile: !isDirectory, isSymlink: false };
}

//
// A full coverage run can leave far more profile files in one directory than
// the number of arguments V8 lets a single call take (a ceiling near 130,000).
// Present the collector a directory that large through an injected reader — no
// real files — and confirm it gathers every profile. A collector that merged a
// subdirectory's list into its parent with a spread would overflow here; a
// walk that appends into one shared array does not, whatever the stack size.
//

test("collectCoverageFiles gathers a directory larger than the argument limit", async () => {
  const COUNT = 200_000;
  const root = "/coverage-root";
  const sub = join(root, "sub");
  const readDir = (dir: string): AsyncIterable<Deno.DirEntry> => {
    async function* entries(): AsyncGenerator<Deno.DirEntry> {
      if (dir === root) {
        yield dirEntry("sub", true);
      } else if (dir === sub) {
        for (let i = 0; i < COUNT; i++) yield dirEntry(`p${i}.json`, false);
      }
    }
    return entries();
  };

  const files = (await collectCoverageFiles(root, readDir)).profiles;

  assertEquals(files.length, COUNT);
  assertEquals(files[0], join(sub, "p0.json"));
  assertEquals(files.at(-1), join(sub, `p${COUNT - 1}.json`));
});

test("collectCoverageFiles walks nested directories and tells profiles from reports", async () => {
  const root = await Deno.makeTempDir({ prefix: "write-lcov-collect-" });
  try {
    await Deno.writeTextFile(join(root, "top.json"), "{}");
    await Deno.writeTextFile(join(root, "ignored.txt"), "");
    const nested = join(root, "nested", "deeper");
    await Deno.mkdir(nested, { recursive: true });
    await Deno.writeTextFile(join(nested, "leaf.json"), "{}");
    await Deno.writeTextFile(join(nested, "notes.md"), "");

    await Deno.writeTextFile(join(nested, "runner.lcov"), "");

    const files = await collectCoverageFiles(root);
    assertEquals(files.profiles.sort(), [
      join(root, "nested", "deeper", "leaf.json"),
      join(root, "top.json"),
    ]);
    assertEquals(files.reports, [
      join(root, "nested", "deeper", "runner.lcov"),
    ]);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("collectCoverageFiles returns empty for a missing directory", async () => {
  const root = await Deno.makeTempDir({ prefix: "write-lcov-collect-" });
  try {
    assertEquals(await collectCoverageFiles(join(root, "missing")), {
      profiles: [],
      reports: [],
    });
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

test("collectCoverageFiles surfaces a directory that cannot be read", async () => {
  // Only a directory that is not there reads as empty. One that is there and
  // refuses to be read would otherwise drop its profiles from the report.
  const readDir = (): AsyncIterable<Deno.DirEntry> => ({
    [Symbol.asyncIterator]: () => ({
      next: () => Promise.reject(new Deno.errors.PermissionDenied("refused")),
    }),
  });

  await assertRejects(
    () => collectCoverageFiles("/coverage-root", readDir),
    Deno.errors.PermissionDenied,
    "refused",
  );
});
