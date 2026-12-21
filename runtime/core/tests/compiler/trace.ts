/** Encodes the historical CLI output and its matching typed trace for native replay. */
import { ballot } from "../../../../base/pattern-language/test/harness/ballot.ts";
import {
  decodeExecutablePlan,
  parsePlanLock,
} from "../../../../base/pattern-language/test/plan/mod.ts";
const [binary, registry] = Deno.args;
const planBytes = await Deno.readFile(binary);
if (planBytes.length !== 97704) {
  throw new Error("Unexpected historical executable size");
}
const plan = decodeExecutablePlan(planBytes);
const lock = parsePlanLock(await Deno.readTextFile(registry));
const { rows, handlerRuns } = ballot({ plan, lock, planBytes });
console.log(JSON.stringify({ plan: planBytes.toHex(), rows, handlerRuns }));
