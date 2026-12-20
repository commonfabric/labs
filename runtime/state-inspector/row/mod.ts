/** Public offline inspection and rendering for compiled spaces. */

import type { CompiledRowSpaceInspection } from "./reader.ts";
export {
  type CompiledRowSpaceInspection,
  inspectCompiledRowSpace,
  isCompiledRowSpace,
} from "./reader.ts";

/** Uses the same sections and ordering for terminal and machine readers. */
export function formatInspection(
  report: CompiledRowSpaceInspection,
  json = false,
) {
  if (json) return JSON.stringify(report, null, 2);
  const { spaceMeta, relations, plans, instances, members, batchLog } = report;
  const title = [
    spaceMeta.address ?? "Compiled-row space (address unavailable)",
    `Generation ${spaceMeta.generation}, batch ${spaceMeta.batchHead}, history from ${spaceMeta.historyFloor}`,
    `${plans.length} plans, ${instances.length} instances, ${members.length} members, ${batchLog.length} retained batches`,
    ...relations.map((r) =>
      `Relation ${r.lineage}/${r.relation} holds ${r.count} rows`
    ),
  ];
  const sections = Object.entries(report).map(([name, value]) => {
    const title = name.replace(/[A-Z]/g, (c) => " " + c.toLowerCase());
    const lines = Array.isArray(value)
      ? value.map((row) => JSON.stringify(row))
      : [JSON.stringify(value)];
    return [
      title + (Array.isArray(value) ? " (" + value.length + ")" : ""),
      ...lines,
    ].join("\n  ");
  });
  return [...title, "", ...sections].join("\n");
}
