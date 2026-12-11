import { assert, assertEquals } from "@std/assert";
import {
  type BuiltinToolId,
  DEFAULT_PARENT_TOOL_IDS,
} from "../src/contracts/tool-descriptor.ts";
import {
  BUILTIN_TOOL_REGISTRY,
  BUILTIN_TOOLS,
  getBuiltinTool,
} from "../src/tools/registry.ts";
import { WRITE_FILE_MODES } from "../src/tools/write-file.ts";
import { test } from "@commonfabric/test-support/test";

test("builtin tool registry includes the agreed first-pass tool floor", () => {
  assertEquals(BUILTIN_TOOLS.map((tool) => tool.descriptor.toolId), [
    "bash",
    "browser",
    "read_file",
    "view_image",
    "web_fetch",
    "read_skill_resource",
    "run_skill_script",
    "edit_file",
    "write_file",
    "delegate_task",
    "run_pattern",
    "read_piece_source",
    "revise_piece",
    "assign_slug",
    "resolve_piece",
    "describe_handle",
    "call_verb",
    "read_value",
    "finish_task",
    "weaver_action",
    "search_patterns",
    "record_feedback",
    "search_skills",
    "acquire_skill",
    "research",
    "loom_compose",
    "loom_inspect",
    "loom_authoring_context",
    "loom_search",
    "loom_page_discover",
    "loom_page_inspect",
    "loom_page_read",
    "loom_people",
    "loom_calendar_list",
    "loom_context",
    "loom_profile",
    "list_commands",
    "run_command",
    "pattern_preview",
    "report_progress",
    "submit_result",
    "start_browsing",
  ]);
  assertEquals(BUILTIN_TOOL_REGISTRY.size, 42);
  assertEquals(
    [...DEFAULT_PARENT_TOOL_IDS],
    [
      "bash",
      "read_file",
      "view_image",
      "read_skill_resource",
      "edit_file",
      "write_file",
      "delegate_task",
      "describe_handle",
      "finish_task",
    ] satisfies BuiltinToolId[],
  );
});

test("edit_file descriptor exposes exact replacement edits", () => {
  const editFileTool = getBuiltinTool("edit_file");
  assert(editFileTool);
  assertEquals(editFileTool.descriptor.effectClass, "write");
  assertEquals(
    (editFileTool.descriptor.inputSchema as {
      properties: {
        edits: {
          items: {
            required: string[];
            properties: { expectedReplacements: { minimum: number } };
          };
        };
      };
    }).properties.edits.items.required,
    ["oldText", "newText"],
  );
  assertEquals(
    (editFileTool.descriptor.inputSchema as {
      properties: {
        edits: {
          items: {
            required: string[];
            properties: { expectedReplacements: { minimum: number } };
          };
        };
      };
    }).properties.edits.items.properties.expectedReplacements.minimum,
    1,
  );
});

test("builtin tool registry exposes invoke functions for all built-ins", () => {
  for (const tool of BUILTIN_TOOLS) {
    assertEquals(typeof tool.invoke, "function");
  }
});

test("write_file descriptor includes append support", () => {
  const writeFileTool = getBuiltinTool("write_file");
  assert(writeFileTool);
  assertEquals(WRITE_FILE_MODES, ["replace", "append"]);
  assertEquals(writeFileTool.descriptor.effectClass, "write");
  assertEquals(
    (writeFileTool.descriptor.inputSchema as {
      properties: { mode: { enum: string[] } };
    }).properties.mode.enum,
    ["replace", "append"],
  );
});

test("builtin tool registry registers each tool under its own descriptor's id", () => {
  for (const [toolId, tool] of BUILTIN_TOOL_REGISTRY) {
    assertEquals(tool.descriptor.toolId, toolId);
  }
  assertEquals(getBuiltinTool("bash")?.descriptor.toolId, "bash");
  assertEquals(getBuiltinTool("not_a_tool"), undefined);
});
