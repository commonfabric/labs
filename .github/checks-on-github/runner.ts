/**
 * Prepares this runner for the tests of the checkout in the current folder, as
 * a lane of the continuous integration does, and hands the later steps the
 * environment that this gives.
 */

const root = `file://${Deno.cwd()}/`;
const { CAPABILITIES } = await import(`${root}tasks/ci-capabilities.ts`);
const { execOf, openCapabilities } = await import(
  `${root}base/ci/src/ci-capabilities.ts`
);

// A package server that stops answering ends one try and not the job: apt gives
// up a connection after 20 seconds, and a whole installation after 4 minutes.
const plain = execOf({});
if (Deno.build.os === "linux") {
  await plain("sh", [
    "-c",
    'printf \'Acquire::Retries "3";\nAcquire::http::Timeout "20";\n' +
    'Acquire::https::Timeout "20";\n\' | ' +
    "sudo tee /etc/apt/apt.conf.d/99-checks",
  ]);
}

/** Runs a command, and an installation up to three times. */
async function exec(
  command: string,
  args: readonly string[],
  options?: unknown,
): Promise<string> {
  const bounded = command === "npx"
    ? ["timeout", ["--kill-after=10", "240", command, ...args]] as const
    : [command, args] as const;
  if (command !== "npx" && command !== "sudo") {
    return await plain(command, args, options);
  }
  for (let left = 2;; left--) {
    try {
      return await plain(...bounded, options);
    } catch (error) {
      if (left === 0) throw error;
      console.log(`Again, ${left} left: ${error}`);
      // What `sudo` started outlives the bound and holds the lock of dpkg.
      await plain("sh", ["-c", "sudo pkill -x 'apt-get|apt|dpkg'; sleep 5"]);
    }
  }
}

const ids: string[] = [...CAPABILITIES]
  .filter(([, capability]) => capability.preparesRunner === true)
  .map(([id]) => id);
const opened = await openCapabilities(ids, {
  root: Deno.cwd(),
  dryRun: false,
  workDir: await Deno.makeTempDir(),
  report: console.log,
  exec,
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
