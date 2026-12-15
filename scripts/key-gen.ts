#!/usr/bin/env -S deno run
import { Identity } from "@commonfabric/identity";

/**
 * Usage:
 * `deno task key-gen > key.ed25519`
 */

async function main() {
  const pkcs8Material = await Identity.generateKeyFile();
  await Deno.stdout.write(pkcs8Material);
}

if (import.meta.main) {
  main();
}
