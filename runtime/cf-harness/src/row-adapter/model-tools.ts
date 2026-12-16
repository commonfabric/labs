/** Adapts the checked exports of one pinned instance to model function calls. */

import type { JSONSchema } from "@commonfabric/api";
import type { StructuralType } from "@commonfabric/row-client/protocol";

import type { HarnessModelToolDescriptor } from "../contracts/tool-descriptor.ts";
import type { connectRowAdapter, RowTool } from "./mod.ts";

/** Describes the JSON arguments accepted by `encodeToolArguments()`. */
function inputSchema(type: StructuralType): JSONSchema {
  switch (type.kind) {
    case "record":
      return {
        type: "object",
        properties: Object.fromEntries(
          type.fields.map((field) => [field.name, inputSchema(field.type)]),
        ),
        required: type.fields.filter((field) => !field.optional).map((field) =>
          field.name
        ),
        additionalProperties: false,
      };
    case "union":
      return {
        anyOf: type.fields.map((field) =>
          field.type.kind === "scalar" && field.type.name === "unit"
            ? { type: "string", const: field.name }
            : inputSchema({
              kind: "record",
              fields: [{ ...field, optional: false }],
            })
        ),
      };
    case "instance":
      // The row adapter issues row handles only.
      return false;
    case "reference":
      return {
        type: "string",
        description: "Row handle supplied in this turn",
      };
    case "optional":
      return { anyOf: [inputSchema(type.element), { type: "null" }] };
    case "array":
      return { type: "array", items: inputSchema(type.element) };
    case "scalar":
      switch (type.name) {
        case "record":
          return { type: "object" };
        case "bool":
          return { type: "boolean" };
        case "number":
          return { type: "number" };
        case "bytes":
        case "opaque":
          return {
            type: "array",
            items: { type: "integer", minimum: 0, maximum: 255 },
          };
        case "unit":
        case "null":
          return { type: "null" };
        case "text":
        case "string":
        case "principal":
          return { type: "string" };
        default:
          return {
            anyOf: [{ type: "integer" }, {
              type: "string",
              pattern: "^-?[0-9]{1,19}$",
            }],
          };
      }
  }
}

/** Keeps the authored description and distinguishes proposals from commits. */
function descriptor(tool: RowTool): HarnessModelToolDescriptor {
  const { name, toolClass } = tool;
  return {
    toolId: name,
    title: name,
    description: [
      tool.description ?? name,
      toolClass === "proposal-required"
        ? "Proposes the action for human review."
        : "",
    ].join(" ").trim(),
    effectClass: toolClass === "read" || toolClass === "write"
      ? toolClass
      : "side-effect",
    inputSchema: inputSchema(tool.input),
  };
}

/** Keeps dispatch and discovery on the same authenticated socket. */
export function modelTools(
  client: Awaited<ReturnType<typeof connectRowAdapter>>,
  allowed: readonly string[],
  deployment: string,
  readBound: readonly string[],
) {
  const { tools, label, planHash } = client.discover();
  const offered = tools.filter((tool) =>
    !allowed.length || allowed.includes(tool.name)
  );
  const catalog = new Map(offered.map((tool) => [tool.name, descriptor(tool)]));
  if (catalog.size !== offered.length) {
    throw new Error("Ambiguous row tool name");
  }
  return {
    binding: {
      deployment,
      ...client.target,
      planHash,
      principal: client.principal,
      issuer: client.issuer,
      readBound,
      exports: [...catalog.keys()],
    },
    label,
    catalog,
    beginTurn: client.beginTurn,
    async invoke(
      tool: HarnessModelToolDescriptor,
      input: Record<string, unknown>,
      responseId: string,
      ordinal: number,
    ) {
      if (tool.effectClass === "read") {
        const { value, label } = await client.readTool(tool.toolId, input);
        return { output: value, label };
      }
      const result = await client.callTool(
        tool.toolId,
        input,
        responseId,
        ordinal,
      );
      if ("label" in result) {
        const { label, ...output } = result;
        return { output, label };
      }
      return { output: result, label };
    },
    [Symbol.asyncDispose]: client.close,
  };
}

/** Model tools owned by one batch run. */
export type RowModelTools = ReturnType<typeof modelTools>;
