import {
  type Attribute,
  type Change,
  type EventArgument,
  type EventBinding,
  type Hole,
  type InstanceId,
  type InstanceRef,
  type ListRef,
  type MountParent,
  Renderer,
  type RendererOptions,
  type SinkClass,
  type TemplateDef,
  type TemplateKey,
  type TemplateNode,
} from "../src/mod.ts";
import { testDom } from "./dom.ts";

/** A template key in the fixture plan. */
export const key = (templateId: number, planHash = "plan"): TemplateKey => ({
  templateId,
  planHash,
});

/** A template rule with numbered view columns. */
export function template(
  root: TemplateNode,
  sinks: readonly SinkClass[] = [],
): TemplateDef {
  return {
    view: 1,
    root,
    holes: new Map(
      sinks.map((
        sink,
        field,
      ): [number, Hole] => [field, { field, ty: 1, sink }]),
    ),
  };
}

/** A plain HTML element in the fixture plan. */
export function element(
  tag: string,
  children: readonly TemplateNode[] = [],
  attributes: readonly (readonly [string, Attribute])[] = [],
  events: readonly (readonly [string, EventBinding])[] = [],
): TemplateNode {
  return {
    kind: "Element",
    tag,
    children,
    attributes: new Map(attributes),
    events: new Map(events),
  };
}

/** A canonical list node whose window and key are evaluated by the core. */
export const listNode: TemplateNode = {
  kind: "List",
  view: 1,
  item: 2,
  window: {
    order: [],
    anchor: { kind: "Start" },
    direction: { kind: "Ascending" },
    count: { kind: "Constant", id: 0 },
  },
  key: { kind: "Input", from: 0 },
};

/** A declared event with handle and core-side arguments. */
export function binding(...names: string[]): EventBinding {
  const arguments_ = new Map<number, EventArgument>([[0, {
    kind: "Column",
    field: 1,
  }]]);
  for (const [index, name] of names.entries()) {
    arguments_.set(index + 1, { kind: "Handle", name });
  }
  return {
    target: { kind: "Handler", handler: 3 },
    argument_row_type: 1,
    arguments: arguments_,
    lookups: [],
    session_reads: new Set(),
    prediction: { kind: "ConfirmedOnly" },
  };
}

/** A mount in the fixture plan. */
export const mount = (
  instance: InstanceId,
  templateId: number,
  parent: MountParent = { kind: "root" },
): Change => ({
  kind: "Mount",
  instance,
  templateKey: key(templateId),
  parent,
});

/** A staged item followed by its insertion into a mounted list. */
export function insert(
  list: ListRef,
  item: InstanceId,
  key: string,
  before?: string,
  templateId = 2,
): Change[] {
  return [
    mount(item, templateId, { kind: "list-item", list }),
    { kind: "ListInsert", list, key, item, before },
  ];
}

/** A numbered hole update. */
export const setHole = (
  instance: InstanceRef,
  hole: number,
  value: unknown,
): Change => ({
  kind: "SetHole",
  instance,
  hole,
  value,
});

/** A renderer backed by an isolated test document. */
export function fixture(
  options?: RendererOptions,
  atomicMoves = true,
  templateContent = true,
) {
  const { document, root } = testDom(atomicMoves, templateContent);
  return { document, root, renderer: new Renderer(document, root, options) };
}
