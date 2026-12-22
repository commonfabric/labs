import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { compareFixtures, compareGenerated, refusedRecord } from "./compare.ts";
import { runCompiled } from "./compiled.ts";
import { testModule } from "./staging.ts";

// The package's hermetic unit lane has no subprocess permission.
const native =
  (await Deno.permissions.query({ name: "run", command: "cargo" })).state ===
    "granted";

describe("compiled programs", { ignore: !native }, () => {
  it("behave as each fixture states, except those recorded as refused", async () => {
    const { failures, refusals } = await compareFixtures();
    expect(failures).toEqual([]);
    // Review a changed list, then rewrite it with `compare.ts --record`.
    expect(refusals).toEqual(
      (await Deno.readTextFile(refusedRecord)).trimEnd().split("\n"),
    );
  });

  it("give what JavaScript gives for generated functions and queries", async () => {
    const { failures, refusals } = await compareGenerated({
      seed: 2,
      functions: 200,
      queries: 150,
    });
    expect(failures).toEqual([]);
    expect(new Set(refusals)).toEqual(
      new Set([
        // Spreading a conditional or a call result.
        "function\tPLAN-14\tmissing checked expression type",
        // `toSorted()` with no comparator, on names taken from a query.
        "query\tPLAN-61\texpected comparator",
        // Pattern state read in the callback of a query within a query.
        "query\tPLAN-35\tcannot capture `state` here because it is not a scalar literal. You can compute it inside the callback, read it from state, or bind a constant scalar.",
      ]),
    );
  });

  it("keep the newest 200 of the visits logged in Lunch Poll", async () => {
    const id = "visits";
    const visits = Array.from(
      { length: 201 },
      (_, index) =>
        `ada.sends(app.logVisit, { title: "${
          index + 1
        }" }), wait({ seconds: 1 })`,
    );
    const outcomes = await runCompiled([{
      id,
      files: {
        "main.tsx": await Deno.readTextFile(
          new URL(
            "../../../../patterns/apps/lunch-poll/main.tsx",
            import.meta.url,
          ),
        ),
        // `cf test` steps cannot repeat, so write each one out.
        "main.test.ts": testModule(
          id,
          `ada.sends(app.join, { name: "Ada" }),
          ${visits.join(",\n")},
          ada.sees(app.visits, (visits) => visits.length === 200),
          ada.sees(app.visits, (visits) => visits[0].title === "201"),
          ada.sees(app.visits, (visits) => visits[199].title === "2")`,
        ).replace("import Fixture", "import { LunchPoll as Fixture }"),
      },
    }]);
    expect(outcomes.get(id)).toEqual({ failures: [] });
  });
});
