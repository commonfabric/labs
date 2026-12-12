/** Drives the Rust verifier and reference interpreter with canonical plan bytes. */

/** Runs one request against the native compiler fixture bridge. */
export async function runNativePlan<T>(
  request: object,
  engine: "reference" | "exec" = "reference",
): Promise<T> {
  const process = new Deno.Command("cargo", {
    args: [
      "run",
      "--quiet",
      "--locked",
      "-p",
      "commonfabric-core-" + engine,
      "--example",
      engine === "reference" ? "compiler-query-fixture" : "exec-query-fixture",
    ],
    cwd: new URL("../../../../runtime/core/", import.meta.url),
    stdin: "piped",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const write = async () => {
    const input = process.stdin.getWriter();
    try {
      await input.write(new TextEncoder().encode(JSON.stringify(request)));
    } finally {
      await input.close();
    }
  };
  const [result] = await Promise.all([process.output(), write()]);
  const decoder = new TextDecoder();
  if (!result.success) throw new Error(decoder.decode(result.stderr));
  return JSON.parse(decoder.decode(result.stdout)) as T;
}
