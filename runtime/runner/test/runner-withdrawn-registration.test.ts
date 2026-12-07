import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { stampWaveRunContext, WaveAccumulator } from "../src/executor/wave.ts";
import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";
import { createTrustedBuilder } from "./support/trusted-builder.ts";

const signer = await Identity.fromPassphrase("withdrawn piece registration");
const space = signer.did();

describe("runner-withdrawn-registration", () => {
  let storage: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;

  beforeEach(() => {
    storage = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL(import.meta.url),
      storageManager: storage,
      servingPosture: true,
      experimental: { serverExecution: true },
    });
  });

  afterEach(async () => {
    runtime.clearSealDestination();
    await runtime.dispose();
    await storage.close();
  });

  for (const independent of [false, true]) {
    it(
      `builds the nested pieces of a result again after a wave withdrew its first run, when the result ${
        independent ? "was started in its own right" : "had no other start"
      }`,
      async () => {
        const { pattern } = createTrustedBuilder(runtime).commonfabric;
        const inner = pattern<{ value: number }>(({ value }) => ({ value }));
        const outer = pattern<{ value: number }>(({ value }) => ({
          child: inner({ value }),
        }));
        const result = runtime.getCell<{ child: { value: number } }>(
          space,
          "withdrawn-result",
          outer.resultSchema,
        );
        const wave = new WaveAccumulator({
          space,
          basisSeq: 0,
          scopeKeyIdentity: runtime.scopeKeyIdentity,
          replicaFor: (target) => storage.open(target).replica,
        });
        // A wave takes one seal at a time.
        let sealed: Promise<unknown> = Promise.resolve();
        runtime.installSealDestination({
          seal: (tx) => {
            const seal = sealed.then(() => wave.seal(tx));
            sealed = seal;
            return seal;
          },
        }, {
          runStamper: (tx, { actionId, kind }) =>
            stampWaveRunContext(tx, { actionId, kind }),
        });
        const first = runtime.edit();
        stampWaveRunContext(first, { actionId: "first", kind: "bookkeeping" });
        runtime.run(first, outer, { value: 1 }, result.withTx(first));
        expect((await first.commit().settled).error).toBeUndefined();
        if (independent) await runtime.start(result);
        runtime.clearSealDestination();
        wave.abandon("The first run is withdrawn");
        await wave.settled();
        expect(result.getRaw()).toBeUndefined();
        expect(runtime.runner.isRunning(result)).toBe(independent);

        const second = runtime.edit();
        runtime.run(second, outer, { value: 1 }, result.withTx(second));
        expect((await second.commit().settled).error).toBeUndefined();
        expect(await result.pull()).toEqual({ child: { value: 1 } });
      },
    );
  }
});
