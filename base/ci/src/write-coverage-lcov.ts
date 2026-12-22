/**
 * Converting the V8 coverage profiles a run collected into one LCOV report
 * whose paths are relative to the repository, and saying whether the report
 * accounts for every file the repository's coverage figures count.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import * as path from "@std/path";

/**
 * Normalize per-instance source paths in an LCOV report to their physical
 * file. A handful of tests deliberately import modules with a cache-busting
 * query (`foo.ts?testRun=<uuid>`) to get fresh module-scoped state per test;
 * V8 then reports each such import as a separate script, and
 * `deno coverage --lcov` emits a separate record per instance under the
 * suffixed path. Downstream consumers (the coverage-debt metric, the
 * combined IDE report) must see one record set per physical file — a line is
 * covered when ANY instance executed it — so the suffix is stripped here, at
 * generation, rather than taught to every consumer (CT-1861). Records are
 * left separate; LCOV consumers accumulate duplicate `SF:` sections.
 */
export function normalizeLcovInstancePaths(lcov: string): string {
  return lcov.split(/\r?\n/).map((line) =>
    line.startsWith("SF:") ? `SF:${line.slice(3).split("?")[0]}` : line
  ).join("\n");
}

/**
 * Rewrite the `SF:` path of each file inside `root` to its POSIX path relative
 * to `root`, leaving a path outside it unchanged. A report written this way
 * names the same files whichever directory the checkout was in when the tests
 * ran, so a reader in another checkout of the same tree resolves each path
 * against its own root.
 */
export function relativeLcovSourcePaths(lcov: string, root: string): string {
  return lcov.split(/\r?\n/).map((line) => {
    const source = line.slice(3);
    return line.startsWith("SF:") &&
        source.startsWith(`${root}${path.SEPARATOR}`)
      ? `SF:${path.relative(root, source).split(path.SEPARATOR).join("/")}`
      : line;
  }).join("\n");
}

/**
 * Collect every V8 coverage profile, a file ending `.json`, and every LCOV
 * report a runner wrote itself, a file ending `.lcov`, under `dir`,
 * descending into subdirectories. A missing directory, including one
 * removed mid-walk, yields an empty result rather than an error.
 *
 * A full local coverage run can leave several hundred thousand profile files
 * under one directory. The walk appends each path to a single shared array, so
 * no step ever passes a several-hundred-thousand-element array to a variadic
 * call such as `push(...items)`; doing so overflows the call stack, because
 * each element becomes a separate argument and V8 caps how many arguments one
 * call takes.
 *
 * `readDir` defaults to `Deno.readDir`; it is a parameter so a test can present
 * a very large directory without creating that many real files.
 */
export async function collectCoverageFiles(
  dir: string,
  readDir: (dir: string) => AsyncIterable<Deno.DirEntry> = Deno.readDir,
): Promise<{ profiles: string[]; reports: string[] }> {
  const profiles: string[] = [];
  const reports: string[] = [];
  async function walk(current: string): Promise<void> {
    try {
      for await (const entry of readDir(current)) {
        const fullPath = path.join(current, entry.name);
        if (entry.isDirectory) {
          await walk(fullPath);
        } else if (entry.name.endsWith(".json")) {
          profiles.push(fullPath);
        } else if (entry.name.endsWith(".lcov")) {
          reports.push(fullPath);
        }
      }
    } catch (error) {
      if (error instanceof Deno.errors.NotFound) return;
      throw error;
    }
  }

  await walk(dir);
  return { profiles, reports };
}

/**
 * Whether `source` names a file of the checkout at `root`: a path relative to
 * `root` that does not climb out of it, or an absolute path inside it, with a
 * file there that is inside `root` once every symbolic link is resolved. A
 * lane takes a runner's report naming files only this way, so a runner writing
 * one keeps only the files this holds for.
 */
export async function isCheckoutFile(
  source: string,
  root: string,
): Promise<boolean> {
  const inside = path.isAbsolute(source) ? path.relative(root, source) : source;
  if (path.isAbsolute(inside) || inside.split(/[\\/]/).includes("..")) {
    return false;
  }
  try {
    const file = await Deno.realPath(path.join(root, inside));
    return file.startsWith(`${await Deno.realPath(root)}${path.SEPARATOR}`) &&
      (await Deno.stat(file)).isFile;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
}

/**
 * The LCOV report a runner wrote at `at`, with each source file named by its
 * path relative to `root`.
 *
 * @throws where the report cannot be read, or where a line of it names a
 * source file that {@linkcode isCheckoutFile} says is not a file of the
 * checkout at `root`, naming the report and the line.
 */
export async function readRunnerReport(
  at: string,
  root: string,
): Promise<string> {
  const report = relativeLcovSourcePaths(
    normalizeLcovInstancePaths(await Deno.readTextFile(at)),
    root,
  );
  // Both rewrites keep the report's lines where they were, so an index here
  // is a line of the file.
  for (const [index, line] of report.split("\n").entries()) {
    const source = line.slice(3);
    if (line.startsWith("SF:") && !(await isCheckoutFile(source, root))) {
      throw new Error(
        `${at}:${index + 1} names ${source}, which is not a file of the ` +
          `repository at ${root}`,
      );
    }
  }
  return report;
}

function parseDroppedFiles(stderr: string, message: RegExp): string[] {
  return Array.from(stderr.matchAll(message), ([, file]) => file)
    .filter((file) => file !== undefined);
}

/**
 * The files `deno coverage` left out of the report because the Deno cache holds
 * no transpiled form for them, though their source is still on disk.
 *
 * `deno coverage` builds the report from each covered file's transpiled form in
 * the cache rather than from the source, so a file whose transpiled form is
 * absent is dropped with a warning on stderr. When other files do report, the
 * exit status stays zero and the report carries every one of them, so the loss
 * is invisible to anything reading only the report — and a consumer that scores
 * a file absent from the report as fully uncovered, which the coverage-debt
 * metric does, reads the drop as a coverage regression. One cause is a
 * profile collected by one Deno version and reported by another, because the
 * two share a cache directory but read transpiled sources only from their own
 * part of it. Another is a module compiled under other compiler options, which
 * file its transpiled form under another key; `convertProfiles()` looks again
 * under none for a module a child Deno ran with `--no-config`.
 */
export function parseFilesMissingTranspiledSource(stderr: string): string[] {
  return parseDroppedFiles(
    stderr,
    /^Missing transpiled source code for: "([^"]*)"/gm,
  );
}

/**
 * The files `deno coverage` left out of the report because their source is no
 * longer on disk, which it says with a different message than the one above. A
 * test that compiled a file and then deleted it leaves a profile no report can
 * name, and nothing downstream tracks such a file either.
 */
export function parseFilesWithNoSource(stderr: string): string[] {
  return parseDroppedFiles(stderr, /^Source not found for "([^"]*)"/gm);
}

/**
 * Whether a dropped file costs anything downstream, which is to say whether the
 * coverage figures charge for it, as `tracks` says of a path relative to
 * `repositoryRoot`.
 *
 * Anything else is dropped without cost. A file the metric does not track is
 * not part of the measurement at all, and a file outside the repository has an
 * ordinary reason to be missing from the cache the report is built from: the
 * cache key covers the Deno configuration in scope where the file was compiled,
 * so a module a test compiled under a configuration of its own is filed under
 * a scope the conversion never looks in. Tests that copy a fixture project
 * holding its own configuration into a temporary directory and run Deno there
 * produce exactly that.
 */
export function isTrackedFile(
  url: string,
  repositoryRoot: string,
  tracks: WriteCoverageLcovDeps["tracks"],
): boolean {
  let filePath: string;
  try {
    filePath = path.fromFileUrl(url);
  } catch {
    // A specifier naming no local file, such as an http or data URL, is
    // never tracked.
    return false;
  }
  if (!filePath.startsWith(`${repositoryRoot}${path.SEPARATOR}`)) return false;

  return tracks(
    path.relative(repositoryRoot, filePath).split(path.SEPARATOR).join("/"),
  );
}

async function removeEmptyCoverageProfiles(files: string[]): Promise<number> {
  let removed = 0;
  for (const file of files) {
    const info = await Deno.stat(file);
    if (info.size > 0) continue;
    await Deno.remove(file);
    removed++;
  }
  return removed;
}

/**
 * Converts every coverage profile under `profileDir` into one LCOV report
 * at `outputPath`, joins to it every LCOV report a runner wrote under
 * `profileDir` itself, as a file ending `.lcov`, names each file under
 * `root` by its path relative to `root`, and says whether the conversion
 * accounts for every file `tracks` says the figures count.
 *
 * A report is written whatever the outcome, so a caller collecting it as
 * a build artifact still finds one to collect and reads the outcome from
 * the answer rather than from the file. A runner's report that
 * {@linkcode readRunnerReport} throws for is left out of it, and `refused`
 * says why, once for each.
 */
export async function writeLcovReport(
  profileDir: string,
  outputPath: string,
  deps: WriteCoverageLcovDeps,
): Promise<{ ok: boolean; refused: string[] }> {
  const { profiles, reports } = await collectCoverageFiles(profileDir);
  const written: string[] = [];
  const refused: string[] = [];
  for (const at of reports.toSorted()) {
    try {
      written.push(await readRunnerReport(at, deps.root));
    } catch (error) {
      refused.push(describeFailure(error));
    }
  }
  const converted = await convertProfiles(
    profileDir,
    outputPath,
    profiles,
    deps,
  );
  const report = [converted.lcov, ...written]
    .filter((part) => part.trim().length > 0)
    .map((part) => part.endsWith("\n") ? part : `${part}\n`)
    .join("");
  await Deno.mkdir(path.dirname(outputPath), { recursive: true });
  await Deno.writeTextFile(outputPath, report);
  if (report.length === 0) {
    console.warn(
      `${profileDir} held no coverage that converted; wrote an empty LCOV ` +
        `report to ${outputPath}.`,
    );
  }
  return { ok: converted.ok, refused };
}

/**
 * Helper for `writeLcovReport()`, which converts the profiles alone into
 * the report bound for `outputPath`, with each file under `root` named
 * relative to it, and says why where that report is empty for a reason
 * other than there being no profiles.
 */
async function convertProfiles(
  profileDir: string,
  outputPath: string,
  profileFiles: string[],
  { root, tracks }: WriteCoverageLcovDeps,
): Promise<{ ok: boolean; lcov: string }> {
  if (profileFiles.length === 0) return { ok: true, lcov: "" };

  const removedEmptyProfiles = await removeEmptyCoverageProfiles(profileFiles);
  if (removedEmptyProfiles > 0) {
    console.warn(
      `Removed ${removedEmptyProfiles} empty coverage profile file(s) from ${profileDir}.`,
    );
  }

  const remainingProfiles = profileFiles.length - removedEmptyProfiles;
  if (remainingProfiles === 0) {
    console.warn(
      `No non-empty coverage profile files remain in ${profileDir}.`,
    );
    return { ok: true, lcov: "" };
  }

  const configured = await denoCoverage(profileDir);
  const missingTranspiled = parseFilesMissingTranspiledSource(
    configured.stderr,
  );
  const unconfigured = await convertUnconfigured(
    profileDir,
    missingTranspiled.filter((url) => isTrackedFile(url, root, tracks)),
  );
  const lost = unconfigured.missing;
  const result = {
    success: configured.success ||
      (convertedNothing(configured) && unconfigured.lcov !== ""),
    stdout: configured.stdout + unconfigured.lcov,
  };
  const stderr = configured.stderr + unconfigured.stderr;
  const untracked = [
    ...missingTranspiled.filter((url) => !isTrackedFile(url, root, tracks)),
    ...parseFilesWithNoSource(stderr),
  ];
  if (untracked.length > 0) {
    console.warn(
      `deno coverage left ${untracked.length} file(s) out of the report that it tracks nothing for:\n  ${
        untracked.join("\n  ")
      }`,
    );
  }

  const reportLostFiles = () => {
    console.error(
      `deno coverage left ${lost.length} tracked file(s) out of ${outputPath}:\n  ${
        lost.join("\n  ")
      }`,
    );
    console.error(
      "Every line of those files reads as uncovered downstream. They are missing from the Deno cache the report is built from, which happens when the profiles were collected under a different Deno version than the one reporting them, or under a Deno configuration other than the working directory's or none.",
    );
  };

  if (!result.success) {
    // `deno coverage` leaves test files out of a report by design, so profiles
    // covering nothing else convert to nothing and it calls that an error. With
    // no tracked file lost, nothing downstream is charged for the emptiness, so
    // it is honest.
    if (lost.length === 0 && convertedNothing(configured)) {
      console.warn(`deno coverage found nothing to report in ${profileDir}.`);
      return { ok: true, lcov: "" };
    }

    console.error(
      `deno coverage failed to convert the ${remainingProfiles} coverage profile file(s) in ${profileDir}.`,
    );
    if (lost.length > 0) reportLostFiles();
    console.error(stderr.trim());
    return { ok: false, lcov: "" };
  }

  const lcov = relativeLcovSourcePaths(
    normalizeLcovInstancePaths(result.stdout),
    root,
  );

  // The report of everything that did convert is written either way, so it
  // can be read while a loss is diagnosed. Only a run that lost nothing says
  // so.
  if (lost.length > 0) {
    console.error(`Wrote the LCOV report that did convert to ${outputPath}.`);
    reportLostFiles();
    if (unconfigured.stderr !== "") console.error(unconfigured.stderr.trim());
    return { ok: false, lcov };
  }

  console.log(`Wrote LCOV coverage report to ${outputPath}`);
  return { ok: true, lcov };
}

/** One `deno coverage --lcov` over `profileDir`, run from `cwd`. */
async function denoCoverage(
  profileDir: string,
  cwd?: string,
): Promise<{ success: boolean; stdout: string; stderr: string }> {
  const result = await new Deno.Command(Deno.execPath(), {
    args: ["coverage", "--lcov", profileDir],
    ...(cwd === undefined ? {} : { cwd }),
    stdout: "piped",
    stderr: "piped",
  }).output();
  const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
  return {
    success: result.success,
    stdout: decode(result.stdout),
    stderr: decode(result.stderr),
  };
}

/** Whether a run of `deno coverage` failed only for having nothing to report. */
function convertedNothing(run: { success: boolean; stderr: string }): boolean {
  return !run.success &&
    run.stderr.includes("No covered files included in the report");
}

/**
 * Helper for `convertProfiles()`, which converts `profileDir` again under no
 * configuration and keeps the records of the files `lost` names, those the
 * conversion under the working directory's configuration found no transpiled
 * form for. It answers with those records, which of `lost` are missing still,
 * and, where the run failed for another reason, what it said.
 *
 * A child Deno a test runs with `--no-config` compiles what it runs under the
 * default options, which file its transpiled form where only a report under no
 * configuration looks. The run is from a directory whose own configuration is
 * empty, so that no configuration in a directory above it is found instead.
 */
async function convertUnconfigured(
  profileDir: string,
  lost: string[],
): Promise<{ lcov: string; missing: string[]; stderr: string }> {
  if (lost.length === 0) return { lcov: "", missing: lost, stderr: "" };
  const bare = await Deno.makeTempDir({ prefix: "coverage-unconfigured-" });
  try {
    await Deno.writeTextFile(path.join(bare, "deno.json"), "{}\n");
    const run = await denoCoverage(path.resolve(profileDir), bare);
    const wanted = new Set(lost.map((url) => path.fromFileUrl(url)));
    const records = [
      ...normalizeLcovInstancePaths(run.stdout).matchAll(
        /^SF:(.*)\n[\s\S]*?^end_of_record\n/gm,
      ),
    ].flatMap(([record, file]) =>
      file !== undefined && wanted.has(file) ? [{ record, file }] : []
    );
    const found = new Set(records.map(({ file }) => file));
    return {
      lcov: records.map(({ record }) => record).join(""),
      missing: lost.filter((url) => !found.has(path.fromFileUrl(url))),
      stderr: run.success || convertedNothing(run) ? "" : run.stderr,
    };
  } finally {
    await Deno.remove(bare, { recursive: true });
  }
}

/**
 * What the conversion converts for. It runs in every job that collects
 * coverage, under a narrow permission envelope, so it takes the one rule it
 * applies rather than a whole `Repository`, and imports nothing else of the
 * package.
 */
export interface WriteCoverageLcovDeps {
  /** The repository's `CoverageSources.tracks()`. */
  tracks(path: string): boolean;

  /** The root of the working tree the profiles were collected in. */
  root: string;
}

/**
 * Runs the conversion for a command line naming a profile directory and a
 * report, and returns the status it exits with: 2 for a command line it
 * cannot read, 1 where the report lost a counted file or left out a runner's
 * report, and 0 otherwise.
 */
export async function main(
  args: readonly string[],
  deps: WriteCoverageLcovDeps,
): Promise<number> {
  const [profileDir, outputPath] = args;
  if (!profileDir || !outputPath) {
    console.error("Usage: write-coverage-lcov <profile-dir> <output.lcov>");
    return 2;
  }
  const { ok, refused } = await writeLcovReport(profileDir, outputPath, deps);
  for (const why of refused) console.error(why);
  return ok && refused.length === 0 ? 0 : 1;
}
