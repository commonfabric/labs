/** The capabilities one browsing role can receive from its job. */
import type { JSONSchema } from "@commonfabric/api";

import type { BrowsingAccess } from "../browsing/access.ts";
import type { RunBrowsingAgent } from "../browsing/agents.ts";
import type { RunReadingRun } from "../browsing/reading.ts";
import type { BrowsingStartContext } from "../browsing/starter.ts";
import type { IFCLabel } from "../labels.ts";
import type { HarnessLoomCommandsConfig } from "../loom-commands.ts";

export interface HarnessToolContext {
  runId: string;
  signal?: AbortSignal;
  now(): string;
  nextOutputId(tool: string): string;
  toolInputCfcLabel: IFCLabel;
  cfcLabelAssumed(): boolean;
  browsing?: BrowsingAccess;
  browsingStart?: BrowsingStartContext;
  loomCommands?: HarnessLoomCommandsConfig;
  runReadingRun?: RunReadingRun;
  runBrowsingAgent?: RunBrowsingAgent;
  browsingCheckerModels?: readonly string[];
}

/** The host projects the input schema and description into a tool descriptor. */
export interface Descriptor {
  toolId: string;
  title: string;
  description: string;
  effectClass: string;
  inputSchema: JSONSchema;
  outputSchema?: JSONSchema;
  tags: string[];
}

export interface HarnessToolDefinition<I, O> {
  descriptor: Descriptor;
  invoke(context: HarnessToolContext, input: I): Promise<O> | O;
}
