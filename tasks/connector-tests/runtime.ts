/** Provides isolated storage for connector compilation and compatibility checks. */

import { Identity } from "@commonfabric/identity";
import {
  experimentalOptionsFromEnv,
  Runtime,
  runtimePresets,
} from "@commonfabric/runner";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";

/** Creates a fresh runtime for one check. */
export async function createRuntime() {
  const storageManager = StorageManager.emulate({
    as: await Identity.fromPassphrase("builder"),
  });
  return new Runtime(runtimePresets.localDev({
    apiUrl: new URL(import.meta.url),
    storageManager,
    experimental: experimentalOptionsFromEnv(Deno.env.get),
  }));
}
