import type { GuestGrant } from "@commonfabric/pattern-language/guest";

import type { GuestFile } from "../guest/document.ts";

/** One checked type tree in plan field order. */
export interface ValueShape {
  readonly kind: string;
  readonly name: string;
  readonly fields: readonly ValueShape[];
}

/** A plan-addressed guest and its arguments in the enclosing view. */
export interface GuestNode {
  readonly kind: "Guest";
  readonly version: number;
  readonly document: GuestFile;
  readonly script: GuestFile;
  readonly assets: ReadonlyMap<string, GuestFile>;
  readonly grants: readonly GuestGrant[];
  readonly bindings: readonly {
    kind: string;
    name: string;
    shape: ValueShape;
    hole?: number;
  }[];
  readonly events: ReadonlyMap<string, EventBinding>;
}

/** A hole number within a template. */
export type HoleId = number;

/** The plan and template numbers that identify a reusable blueprint. */
export interface TemplateKey {
  readonly planHash: string;
  readonly templateId: number;
}

/** The decoded browser representation of the Rust template definition. */
export interface TemplateDef {
  readonly view: number;
  readonly root: TemplateNode;
  readonly holes: ReadonlyMap<HoleId, Hole>;
}

/** A declarative node from the template IR. */
export type TemplateNode =
  | GuestNode
  | {
    readonly kind: "Element";
    readonly tag: string;
    readonly attributes: ReadonlyMap<string, Attribute>;
    readonly children: readonly TemplateNode[];
    readonly events: ReadonlyMap<string, EventBinding>;
  }
  | { readonly kind: "Text"; readonly value: string }
  | { readonly kind: "Hole"; readonly hole: HoleId }
  | {
    readonly kind: "Region";
    readonly selector: HoleId;
    readonly arms: ReadonlyMap<number, number>;
    readonly default?: number;
  }
  | {
    readonly kind: "List";
    readonly view: number;

    /** Positive projection slot assigned by the core. */
    readonly windowId: number;

    readonly item: number;
    readonly key: unknown;
  }
  | {
    readonly kind: "Application";
    readonly sub_plan: number;
    readonly bindings: ReadonlyMap<number, unknown>;
  }
  | { readonly kind: "Fragment"; readonly children: readonly TemplateNode[] }
  | {
    readonly kind: "Component";
    readonly component: string;
    readonly properties: ReadonlyMap<string, Attribute>;
    readonly events: ReadonlyMap<string, EventBinding>;
    readonly children: readonly TemplateNode[];
  }
  | {
    readonly kind: "MemberView";
    readonly member: HoleId;
    readonly interface: number;
    readonly view: number;
  };

/** An element attribute or component property bound to a constant or hole. */
export type Attribute =
  | { readonly kind: "Constant"; readonly value: number }
  | {
    readonly kind: "Hole";
    readonly hole: HoleId;

    /** Names for a component property that holds records or enum cases. */
    readonly shape?: ValueShape;
  };

/** A view column and the sink to which the core may deliver its value. */
export interface Hole {
  readonly field: number;
  readonly ty: number;

  /** The names of a string literal union, by the tag its stored value holds. */
  readonly cases?: ReadonlyMap<number, string>;

  readonly sink: SinkClass;
}

/** The browser operation permitted for a hole. */
export type SinkClass =
  | {
    readonly kind:
      | "Text"
      | "Attribute"
      | "Url"
      | "Style"
      | "BlobSource"
      | "InsideLink"
      | "OutsideLink"
      | "Title";
  }
  | { readonly kind: "Trusted"; readonly policy: number }
  | { readonly kind: "ComponentProperty"; readonly property: string };

/** A declared gesture and the core's description of its arguments. */
export interface EventBinding {
  readonly target: EventBindingTarget;
  readonly argument_row_type: number;
  readonly arguments: ReadonlyMap<number, EventArgument>;
  readonly lookups: readonly EventLookup[];
  readonly session_reads: ReadonlySet<unknown>;
  readonly prediction: Prediction;
}

/** The core-side destination of a gesture. */
export type EventBindingTarget =
  | { readonly kind: "Handler"; readonly handler: number }
  | {
    readonly kind: "Reviewed";
    readonly handler: number;
    readonly node: number;
    readonly templateHash: string;
    readonly discloses: readonly number[];
  }
  | { readonly kind: "VerbRef" | "FieldRef"; readonly reference: unknown };

/** One argument to a declared gesture. The host supplies handles and payloads. */
export type EventArgument =
  | { readonly kind: "Column"; readonly field: number }
  | { readonly kind: "Compute"; readonly function: number }
  | { readonly kind: "Handle"; readonly name: string }
  | { readonly kind: "Constant"; readonly value: number }
  | { readonly kind: "Payload"; readonly name: string };

/** An event's core-side lookup. */
export interface EventLookup {
  readonly query: number;
  readonly parameters: ReadonlyMap<number, EventArgument>;
}

/** The core's prediction mode for an event binding. */
export type Prediction =
  | { readonly kind: "ConfirmedOnly" | "SessionLocal" }
  | { readonly kind: "Predict"; readonly holes: ReadonlySet<HoleId> };
