/** Encodes the historical CLI output and its matching typed trace for native replay. */
import { ballot } from "../../../../base/pattern-language/test/harness/ballot.ts";
import type { PlanLock } from "../../../../base/pattern-language/test/plan/lock.ts";

// The third file is the output of the compiler's `plan_facts` example.
const [binary, registry, facts] = Deno.args;
const planBytes = await Deno.readFile(binary);
if (planBytes.length !== 97704) {
  throw new Error("Unexpected historical executable size");
}
const lock: PlanLock = JSON.parse(await Deno.readTextFile(registry));
const [{ handlers }] = JSON.parse(await Deno.readTextFile(facts));
const { rows, handlerRuns } = ballot({ handlers, lock });
console.log(JSON.stringify({ plan: planBytes.toHex(), rows, handlerRuns }));
