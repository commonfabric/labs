/**
 * Prepares this runner for the tests of the checkout in the current folder, as
 * a lane of the continuous integration does, and hands the later steps the
 * environment that this gives.
 */

const root = `file://${Deno.cwd()}/`;
const { CAPABILITIES } = await import(`${root}tasks/ci-capabilities.ts`);
const { openCapabilities } = await import(
  `${root}base/ci/src/ci-capabilities.ts`
);

const ids: string[] = [...CAPABILITIES]
  .filter(([, capability]) => capability.preparesRunner === true)
  .map(([id]) => id);
const opened = await openCapabilities(ids, {
  root: Deno.cwd(),
  dryRun: false,
  workDir: await Deno.makeTempDir(),
  report: console.log,
}, CAPABILITIES);
const { PATH, ...others } = opened.envFor(ids) as Record<string, string>;
const known = new Set((Deno.env.get("PATH") ?? "").split(":"));
const added = (PATH ?? "").split(":").filter((dir) => dir && !known.has(dir));
await append("GITHUB_PATH", added);
await append(
  "GITHUB_ENV",
  Object.entries(others).map(([name, value]) => `${name}=${value}`),
);

/** Adds lines to a file with which a step tells the runner something. */
async function append(variable: string, lines: string[]): Promise<void> {
  const file = Deno.env.get(variable);
  console.log(variable, lines);
  if (!file || lines.length === 0) return;
  await Deno.writeTextFile(file, `${lines.join("\n")}\n`, { append: true });
}
