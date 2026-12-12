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

/** Installs executable frames in dependency order through the Rust verifier. */
export async function installBundle(
  artifacts: readonly { planHash: Uint8Array; planBytes: Uint8Array }[],
) {
  const child = new Deno.Command("cargo", {
    args: ["run", "--quiet", "--locked"],
    cwd: new URL("./bundle/", import.meta.url),
    stdin: "piped",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  const writer = child.stdin.getWriter();
  await writer.write(
    new TextEncoder().encode(
      artifacts.map((a) => a.planHash.toHex() + a.planBytes.toHex() + "\n")
        .join(""),
    ),
  );
  await writer.close();
  const result = await child.output();
  if (!result.success) throw new Error(new TextDecoder().decode(result.stderr));
  return Number(new TextDecoder().decode(result.stdout));
}
