import type { UploadedFile } from "../protocol/blob.ts";
import type { PatternStep } from "../protocol/collaborative.ts";
import type { EventMessage } from "../protocol/messages.ts";
import type { Reason } from "../protocol/outcome.ts";
import type { HoleId, TemplateKey } from "./ir.ts";

/** The ID assigned by the core to an explicit mount. */
export type InstanceId = number;

/** An explicit instance or the active template of a region on an instance. */
export type InstanceRef =
  | InstanceId
  | { readonly instance: InstanceRef; readonly region: number };

/** A list occurrence within a mounted template. */
export interface ListRef {
  readonly instance: InstanceRef;
  readonly list: number;
}

/** The opaque identity of a list item. */
export type ListKey = string | number | bigint;

/** The destination of a mount. List items are staged until `ListInsert`. */
export type MountParent =
  | { readonly kind: "root"; readonly subId: number }
  | {
    readonly kind: "region";
    readonly instance: InstanceRef;
    readonly region: number;
  }
  | { readonly kind: "list-item"; readonly list: ListRef }
  | {
    readonly kind: "slot";
    readonly step?: PatternStep;
    readonly instance: InstanceRef;
    readonly slot: number;
  };

/** A decoded command from the core. */
export type Change =
  | {
    readonly kind: "Mount";
    readonly instance: InstanceId;
    readonly templateKey: TemplateKey;
    readonly parent: MountParent;
  }
  | {
    /** Says why the list has no items, or that it has items again. */
    readonly kind: "ListReason";
    readonly list: ListRef;
    readonly reason: "loading" | "failed" | undefined;
  }
  | {
    readonly kind: "Minimum";
    readonly instance: InstanceRef;
    readonly slot: number;
    readonly text?: string;
  }
  | { readonly kind: "Unmount"; readonly instance: InstanceRef }
  | {
    readonly kind: "SetHole";
    readonly instance: InstanceRef;
    readonly hole: HoleId;
    readonly value: unknown;
  }
  | {
    readonly kind: "SetRegion";
    readonly instance: InstanceRef;
    readonly region: number;
    readonly arm: number | undefined;
  }
  | {
    readonly kind: "ListInsert";
    readonly list: ListRef;
    readonly key: ListKey;
    readonly before?: ListKey;
    readonly item: InstanceId;
  }
  | {
    readonly kind: "ListMove";
    readonly list: ListRef;
    readonly key: ListKey;
    readonly before?: ListKey;
  }
  | {
    readonly kind: "ListRemove";
    readonly list: ListRef;
    readonly key: ListKey;
  }
  | {
    readonly kind: "Rekey";
    readonly list: ListRef;
    readonly from: ListKey;
    readonly to: ListKey;
  }
  | {
    readonly kind: "Refused";
    readonly event: unknown;
    readonly reason: Reason;
  }
  /** The core withheld the view until it can draw it again. */
  | { readonly kind: "ViewRefused"; readonly subId: number }
  /** The subscription ended. The host reports the server's reason. */
  | { readonly kind: "Ended"; readonly subId: number }
  /** An event was saved, but the page does not know what it changed in the tab. */
  | { readonly kind: "Unreturned"; readonly event: string }
  /** An event states the values now that it left to the server before. */
  | { readonly kind: "Restated"; readonly event: EventMessage }
  /** The batch paints the new baseline of a view that the page already showed. */
  | { readonly kind: "Baseline" };

/** A guest record carries the plan's numeric field order. */
export type EventValue =
  | string
  | boolean
  | number
  | bigint
  | Uint8Array
  | ReadonlyMap<number, EventValue>;

/** The declared handles and payload of one template event. */
export interface RenderEvent {
  /** Name of the control for the local list of unsaved actions. */
  readonly controlName?: string;

  /** The subscription that drew this binding. */
  readonly subId: number;

  readonly instance: InstanceRef;
  readonly bindingIndex: number;
  readonly eventType: string;
  readonly handles: Readonly<Record<string, unknown>>;
  readonly payload?: Readonly<
    Record<
      string,
      EventValue | readonly UploadedFile[]
    >
  >;
}

/** A rejected command or sink write, with addresses in place of data values. */
export type RenderIssue =
  | {
    readonly kind: "unknown-target" | "invalid-change";
    readonly changeIndex: number;
  }
  | {
    readonly kind: "invalid-template";
    readonly changeIndex: number;
    readonly templateKey: TemplateKey;
    readonly message: string;
  }
  | {
    readonly kind: "sink-violation";
    readonly changeIndex: number;
    readonly templateKey: TemplateKey;
    readonly hole?: HoleId;

    /**
     * The first style declaration refused: its text for a template constant,
     * and for a hole only the name of a supported property. For a drawing, the
     * name of the attribute, with its limit if the value is too long.
     */
    readonly declaration?: string;
  };
