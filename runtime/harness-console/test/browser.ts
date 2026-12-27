/** Builds the native binary once and passes Cargo's actual artifact path to the page tests. */

const build = await new Deno.Command("cargo", {
  cwd: new URL("../../core/", import.meta.url),
  args: [
    "build",
    "--locked",
    "--workspace",
    "--bin",
    "cf-harness",
    "--message-format=json-render-diagnostics",
  ],
  stderr: "inherit",
}).output();
if (!build.success) Deno.exit(build.code);
let binary: string | undefined;
for (const line of new TextDecoder().decode(build.stdout).trim().split("\n")) {
  const artifact = JSON.parse(line);
  if (artifact.target?.name === "cf-harness") binary = artifact.executable;
}
if (!binary) throw new Error("Cargo did not build cf-harness.");
const status = await new Deno.Command(Deno.execPath(), {
  args: ["task", "test-page", ...Deno.args],
  env: { CF_HARNESS_BINARY: binary },
}).spawn().status;
Deno.exit(status.code);
