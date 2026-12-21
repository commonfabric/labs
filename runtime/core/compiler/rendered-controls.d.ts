/** Types the native test compiler's reads of the delivered UI projection. */

import type { InstanceRef, Principal } from "@commonfabric/pattern-language";
import type { test } from "@commonfabric/pattern-language/test";

declare module "@commonfabric/pattern-language/test" {
  /** The test actor also supports reviews of rendered buttons. */
  function controlTest(
    name: string,
    fn: (
      t: {
        [K in keyof Principals]: (name: string) => ControlActor & TestActor;
      },
    ) => readonly ReturnType<TestActor["fills"]>[],
  ): void;

  interface ControlActor {
    /** Activates a rendered control and signs its reviewed binding, if any. */
    presses(target: Selector): Press;

    /** Checks the selected button's declaration before signing its binding. */
    reviews(
      target: Selector,
      action: string,
      trustedPattern: string,
      requiredEventIntegrity: readonly [string, ...string[]],
    ): Press;
  }

  /** Scalar fields that a rendered element or component can supply. */
  interface RenderedProperties {
    /** Projected child text, independent of the accessible name. */
    readonly textContent: string;
    /** The serialized class attribute. */
    readonly className: string;
    /** Inline style text and the individual declarations by JSX property. */
    readonly style:
      & string
      & {
        readonly [
          K in keyof CSSStyleDeclaration as CSSStyleDeclaration[K] extends
            string ? K : never
        ]: string;
      };
    /** Text of an empty state. */
    readonly message: string;
    /** Destination of a link preview. */
    readonly url: string;
    /** Projected input value. */
    readonly value: string | number;
    /** Whether the control is disabled. */
    readonly disabled: boolean;
    /** The element's title attribute. */
    readonly title: string;
    /** The component's appearance variant. */
    readonly variant: string;
    /** The structured text claim submitted to the authorship component. */
    readonly requiredTextIntegrity: {
      kind: "authored-by";
      subject: string | Principal;
    };
    /** A static public render boundary. */
    readonly maxConfidentiality: readonly [];
    /** Whether the claim applies to each descendant text binding. */
    readonly verifyTextIntegrity: boolean;
    /** Whether unbound text can satisfy the claim. */
    readonly allowLiteralText: boolean;
    /** Verdict from the projected value and text labels. */
    readonly authorshipState: "verified" | "unverified" | "unknown";
    /** Explicit accessibility and data attributes. */
    readonly [attribute: `aria-${string}` | `data-${string}`]: string;
  }

  /** Single reads require a unique match. Collections follow template order. */
  type RenderedControl = Selector & RenderedProperties & {
    readonly count: number;
    readonly all: {
      readonly [K in keyof RenderedProperties]:
        readonly RenderedProperties[K][];
    };
  };

  /** Selects a rendered role or tag in one pattern's visible projection. */
  function control(
    role: string,
    name: string,
    instance?: InstanceRef<object>,
  ): RenderedControl;

  /** Selects a visible button by its accessible name. */
  function button(
    name: string,
    instance?: InstanceRef<object>,
  ): RenderedControl;

  /** Selects a visible textbox by its accessible name. */
  function field(name: string, instance?: InstanceRef<object>): RenderedControl;
}

type Principals = Parameters<Parameters<typeof test>[1]>[0];
type TestActor = ReturnType<Principals["owner"]>;
type Selector = Parameters<TestActor["fills"]>[0];
type Sent = ReturnType<TestActor["sends"]>;
type Press = ReturnType<TestActor["fills"]> & Pick<Sent, "refused">;
