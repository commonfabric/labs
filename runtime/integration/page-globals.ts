/** Page properties inspected by the integration driver. */
import type { DID, Identity } from "@commonfabric/identity";
import type { AppView } from "@commonfabric/navigation";
import type { PatternCoverageData } from "@commonfabric/runner";

export type SerializedIdentity = string;

export interface AppStateSerialized {
  view: AppView;
  identityDid?: DID;
  apiUrl: string;
  config: Record<string, boolean>;
}

interface ShellApp {
  state(): { identity?: Identity };
  serialize(): AppStateSerialized;
  setIdentity(identity: SerializedIdentity | undefined): Promise<void>;
}

declare global {
  var app: ShellApp;
  var commonfabric: {
    rt?: {
      getHomeSpaceCell?(): Promise<{ ref(): { space: string } }>;
      idle?(): Promise<void>;
      dispose(): Promise<void>;
      getPatternCoverage?(): Promise<PatternCoverageData | null>;
    };
  };
}
