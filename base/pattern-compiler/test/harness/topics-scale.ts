/** Supplies the native scale test with the survey's exact executable and locked IDs. */

import { compilePatternSource } from "../../src/mod.ts";

const entry = "/survey/topics/main.ts";

/** Compiles the original module and locates its activity query and topic fields. */
export function topicsPlan() {
  const result = compilePatternSource({
    [entry]: Deno.readTextFileSync(
      new URL("../../../pattern-language" + entry, import.meta.url),
    ),
  }, entry);
  if (!result.accepted) throw new Error(JSON.stringify(result.diagnostics));
  const { plan, lock } = result;
  const activity = [...plan.interface.queries.values()].find((q) =>
    q.name.current === "activity"
  )!;
  const relation = lock.relations.active["entry#Topics.topics"];
  return { result, activity, relation, fields: lock.fields[relation].active };
}

if (import.meta.main) {
  const { result, activity, relation, fields } = topicsPlan();
  // A separate relational pipeline crosses the local-array boundary without
  // changing the survey or its execution plan.
  const mapped = compilePatternSource({
    [entry]: `
    import {pattern,type PatternState,type PerSpace,type Default} from "@commonfabric/pattern-language";
    interface Topic { title: string }
    interface State { topics: PerSpace<Default<Topic[], []>> }
    export const Board = pattern((state: PatternState<State>) => ({
      page: state.topics.map(row=>({title:row.title})).slice(0,50),
      all: state.topics.map(row=>({label:row.title})),
    }));
  `,
  }, entry);
  if (!mapped.accepted) throw new Error(JSON.stringify(mapped.diagnostics));
  const source = mapped.lock.relations.active["entry#Board.topics"];
  console.log(JSON.stringify([
    {
      plan: result.planBytes.toHex(),
      query: activity.query,
      relation,
      fields,
      scenario: "activity",
    },
    ...[...mapped.plan.interface.queries.values()].map((q) => ({
      plan: mapped.planBytes.toHex(),
      query: q.query,
      relation: source,
      fields: mapped.lock.fields[source].active,
      scenario: q.name.current,
    })),
  ]));
}
