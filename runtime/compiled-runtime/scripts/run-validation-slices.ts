/**
 * Executes the full Compiled Relational Runtime validation suite:
 * - 289-file repository pattern lowering census
 * - Slice A (`LunchPoll` shared CRUD, burst, 4-arm attribution, crash drill)
 * - Slice B (`Topics` `100 -> 1,000 -> 10,000`, §8.17 backlinks, 5 pull regimes)
 * - Slice C (`Home` & `FabriChatRoom` cold open Modes A/B/C, Home creation, `<TrustedSurface>`)
 * - Slice D (`100`-space co-hosted `Weaver` fan-out & `4`-server `50 ms` WAN federation)
 */

import { dirname, fromFileUrl, resolve } from "@std/path";

import {
  runColdOpenSlice,
  runFederationSlice,
  runLunchPollSlice,
  runTopicsSlice,
} from "../benchmarks/mod.ts";
import { runPatternCorpusCensus } from "../src/index.ts";

const SCRIPT_DIR = dirname(fromFileUrl(import.meta.url));
const REPO_ROOT = resolve(SCRIPT_DIR, "..", "..", "..");

if (import.meta.main) {
  const census = runPatternCorpusCensus(REPO_ROOT);
  const sliceA = await runLunchPollSlice({ pairs: 7 });
  const sliceB = await runTopicsSlice({ pairs: 7 });
  const sliceC = await runColdOpenSlice({ pairs: 7 });
  const sliceD = await runFederationSlice({ pairs: 7 });

  console.log(
    JSON.stringify(
      {
        census: {
          filesScanned: census.filesScanned,
          reactiveCallbacksTotal: census.reactiveCallbacksTotal,
          handlersTotal: census.handlersTotal,
          loweredDirectlyCount: census.loweredDirectlyCount,
          loweredPercentage: census.loweredPercentage,
          reactiveWriteCount: census.reactiveWriteCount,
          legacyCompartmentCount: census.legacyCompartmentCount,
          reasonsBreakdown: census.reasonsBreakdown,
        },
        sliceA,
        sliceB,
        sliceC,
        sliceD,
      },
      null,
      2,
    ),
  );
}
