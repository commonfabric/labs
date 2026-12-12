/** Maps structured instruction addresses to source spans in the portable debug frame. */
import type ts from "typescript";
import type {
  Block,
  DebugFrame,
  ExecutablePlan,
  Influence,
  InstructionSite,
  Operation,
  SourceSpan,
} from "../plan/schema.ts";
import type { FlowRead, Location } from "./mod.ts";

/** Enumerates block paths in the core's branch order, including resultless writes. */
export function instructionSites(
  plan: ExecutablePlan,
  origins: ReadonlyMap<Operation, ts.Node>,
) {
  const sites = new Map<
    InstructionSite,
    { node: ts.Node; operation: Operation }
  >();
  plan.functions.forEach((fn, id) => {
    const visit = (block: Block, blockPath: number[]) => {
      block.instructions.forEach(({ operation }, instruction) => {
        const node = origins.get(operation);
        if (node) {
          sites.set({ function: id, blockPath, instruction }, {
            node,
            operation,
          });
        }
        const child = (body: Block, arm = 0) =>
          visit(body, [...blockPath, instruction, arm]);
        switch (operation.variant) {
          case "Loop":
            child(operation.body);
            break;
          case "Block":
            child(operation.arm.body);
            break;
          case "If":
            child(operation.yes.body);
            child(operation.no.body, 1);
            break;
          case "Switch":
            [...operation.arms].sort(([a], [b]) => a - b).forEach((
              [, arm],
              index,
            ) => child(arm.body, index));
            if (operation.default) {
              child(operation.default.body, operation.arms.size);
            }
        }
      });
    };
    visit(fn.body, []);
  });
  return sites;
}

function key(site: InstructionSite) {
  return [site.function, ...site.blockPath, site.instruction].join("/");
}

/** The first spans name sites in numeric address order. Zero-width spans index line starts. */
export function attachInfluences(
  debug: DebugFrame,
  modules: readonly ts.SourceFile[],
  graph: ReadonlyMap<
    InstructionSite,
    { location: Location; reads: readonly FlowRead[] }
  >,
): DebugFrame {
  const spans: SourceSpan[] = [...debug.spans];
  const add = (location: Location) =>
    spans.push({
      file: debug.files.indexOf(location.file),
      start: location.start.offset,
      length: location.end.offset - location.start.offset,
    }) - 1;
  const entries = [...graph].sort(([a], [b]) => compare(a, b));
  const influences = new Map<InstructionSite, Influence[]>();
  for (const [, sink] of entries) add(sink.location);
  for (const [site, sink] of entries) {
    influences.set(
      site,
      sink.reads.map((read) => ({
        span: add(read.location),
        kind: { variant: read.kind },
        callChain: read.callChain,
      })),
    );
  }
  for (const module of modules) {
    const file = debug.files.indexOf(module.fileName);
    for (const start of module.getLineStarts()) {
      spans.push({ file, start, length: 0 });
    }
  }
  return { ...debug, spans, influences };
}

function compare(a: InstructionSite, b: InstructionSite) {
  const left = [a.function, ...a.blockPath, a.instruction],
    right = [b.function, ...b.blockPath, b.instruction];
  for (let i = 0; i < Math.min(left.length, right.length); i++) {
    if (left[i] !== right[i]) return left[i] - right[i];
  }
  return left.length - right.length;
}

/** Returns a uniform refusal without even the site when the viewer lacks clearance. */
export function explainRefusal(
  debug: DebugFrame,
  site: InstructionSite,
  viewerMayReadInfluences: boolean,
) {
  if (viewerMayReadInfluences !== true) return { message: "Refused" } as const;
  const entries = [...debug.influences].sort(([a], [b]) => compare(a, b));
  const location = (index: number): Location => {
    const { file, start, length } = debug.spans[index];
    const lines = debug.spans.filter((span) =>
      span.file === file && span.length === 0
    ).map((s) => s.start);
    const position = (offset: number) => {
      const line = lines.findLastIndex((value) => value <= offset);
      return {
        offset,
        line: line + 1,
        column: offset - (lines[line] ?? 0) + 1,
      };
    };
    return {
      file: debug.files[file],
      start: position(start),
      end: position(start + length),
    };
  };
  const index = entries.findIndex(([id]) => key(id) === key(site));
  if (index < 0) return { message: "Refused" } as const;
  return {
    message: "Refused",
    write: location(debug.diagnostics.length + index),
    reads: entries[index][1].map((read) => ({
      kind: read.kind.variant,
      location: location(read.span),
      calls: read.callChain.map((call) =>
        entries.findIndex(([id]) => key(id) === key(call))
      ).filter((i) => i >= 0).map((i) =>
        location(debug.diagnostics.length + i)
      ),
    })),
  };
}
