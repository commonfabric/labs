/** Finds the published `cf` binaries and the sources they were built from. */

import { sha256 } from "@commonfabric/content-hash";

import type { Binary } from "./cf.ts";

const REPOSITORY = "commonfabric/labs";
const WORKFLOW = "compiled-row-publish.yml";

/** Runs a program of the caller's environment and returns what it prints. */
async function run(program: string, args: string[], cwd?: string) {
  const { success, stdout, stderr } = await new Deno.Command(program, {
    args,
    cwd,
  }).output();
  if (!success) {
    const action = `${program} ${args.slice(0, 2).join(" ")}`;
    throw new Error(`${action}: ${new TextDecoder().decode(stderr).trim()}`);
  }
  return stdout;
}

const text = async (program: string, args: string[], cwd?: string) =>
  new TextDecoder().decode(await run(program, args, cwd)).trim();

/** The text of the file at `path`, or `undefined` where there is none. */
async function contents(path: string): Promise<string | undefined> {
  try {
    return (await Deno.readTextFile(path)).trim();
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return undefined;
    throw error;
  }
}

/**
 * Returns the `cf` in `folder`, once it has the digest and the commit that
 * its publication records.
 */
export async function verified(
  folder: string,
  commit: string,
): Promise<Binary> {
  const [digest] = (await contents(`${folder}/SHA256SUMS`) ?? "").split(" ");
  const path = `${folder}/cf`;
  if (sha256(await Deno.readFile(path)).toHex() !== digest) {
    throw new Error(
      `${path} does not have the digest that ${WORKFLOW} records`,
    );
  }
  if (await contents(`${folder}/SOURCE_COMMIT`) !== commit) {
    throw new Error(`${path} was not built from ${commit}`);
  }
  await Deno.chmod(path, 0o755);
  return { path, commit };
}

/**
 * Returns the binary that `name` selects: the path of a `cf`, a commit with a
 * successful publication, or `published` for the last one. A publication is
 * downloaded into `folder`, which must not exist.
 */
export async function binary(
  name: string,
  folder: string,
  repository: string,
): Promise<Binary> {
  const local = await Deno.stat(name).catch((error) => {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  });
  if (local?.isFile) {
    const path = await Deno.realPath(name);
    const beside = path.slice(0, path.lastIndexOf("/"));
    const commit = await contents(`${beside}/SOURCE_COMMIT`);
    return { path, commit: commit ?? "a local build" };
  }
  const commit = name === "published"
    ? []
    : ["--commit", await text("git", ["rev-parse", name], repository)];
  const found: { databaseId: number; headSha: string }[] = JSON.parse(
    await text("gh", [
      ...["run", "list", "--repo", REPOSITORY, "--workflow", WORKFLOW],
      ...["--branch", "main", "--status", "success", "--limit", "1"],
      ...["--json", "databaseId,headSha", ...commit],
    ]),
  );
  if (!found.length) {
    throw new Error(`There is no successful publication of ${name}`);
  }
  const [{ databaseId, headSha }] = found;
  const artifact = Deno.build.os === "darwin" ? "cf-macos-arm64" : "cf";
  await run("gh", [
    ...["run", "download", String(databaseId), "--repo", REPOSITORY],
    ...["--name", artifact, "--dir", folder],
  ]);
  return verified(folder, headSha);
}

/** Unpacks `patterns/` of `commit` into `folder` and returns its path. */
export async function patterns(
  commit: string,
  folder: string,
  repository: string,
): Promise<string> {
  const known = await run("git", ["cat-file", "-e", commit], repository)
    .then(() => true, () => false);
  if (!known) {
    const origin = `https://github.com/${REPOSITORY}`;
    // A depth limit would make a complete clone shallow.
    const shallow = ["rev-parse", "--is-shallow-repository"];
    const depth = await text("git", shallow, repository) === "true"
      ? ["--depth=1"]
      : [];
    await run("git", ["fetch", ...depth, origin, commit], repository);
  }
  await Deno.mkdir(folder);
  const archive = `${folder}/patterns.tar`;
  const kept = [commit, "patterns/apps", "patterns/system"];
  await run("git", ["archive", "--output", archive, ...kept], repository);
  await run("tar", ["-xf", archive, "-C", folder]);
  return `${folder}/patterns`;
}
