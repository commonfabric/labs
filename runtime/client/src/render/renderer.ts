import { parseDid } from "@commonfabric/identity/peer";
import { takeActivation } from "@commonfabric/ui-handles";

import { accessActs } from "./access.ts";
import type { Act } from "../trusted/interaction.ts";
import { eventPlace } from "./place.ts";
import {
  ownsActivationPath,
  type PressRefusal,
  ReviewPresses,
} from "./review-press.ts";
import { PendingDisplays } from "./pending.ts";
import { SentTexts } from "./sent-texts.ts";
import { PendingSigns } from "./signs.ts";
import { PendingEdits } from "./editing.ts";
import { bindLink } from "./links.ts";
import {
  bindGuest,
  type GuestSession,
  type SubmitGuest,
} from "../guest/compiled.ts";
import type {
  Change,
  InstanceId,
  InstanceRef,
  ListKey,
  ListRef,
  MountParent,
  RenderEvent,
  RenderIssue,
} from "./change.ts";
import type { Parts } from "../host/parts.ts";
import type { PatternStep } from "../protocol/collaborative.ts";
import type { Reason } from "../protocol/outcome.ts";
import { observeTransitions } from "./css.ts";
import { describeControl } from "./described.ts";
import type {
  DomContainer,
  DomElement,
  DomHost,
  DomNode,
  DomSelection,
} from "./dom.ts";
import { bindPicker, type FileSession, fileWriter } from "./files.ts";
import type { HoleId, TemplateDef, TemplateKey, ValueShape } from "./ir.ts";
import { namedWriter, restoreNames } from "./names.ts";
import {
  type ComponentBindingRegistry,
  makeWriter,
  UnavailableValue,
} from "./sinks.ts";
import { svgNamespace } from "./svg.ts";
import { atPath, compileTemplate, TemplateCompileError } from "./template.ts";
import { type UrlParameters, urlParameterWriter } from "./url-parameter.ts";
import { isClosed, withholding } from "./withheld.ts";

type Blueprint = ReturnType<typeof compileTemplate>;
type SinkIssue = Extract<RenderIssue, { kind: "sink-violation" }>;
type Report = (
  issue:
    | Omit<SinkIssue, "changeIndex">
    | Omit<Extract<RenderIssue, { kind: "invalid-template" }>, "changeIndex">,
) => void;
type Fault = "unknown-target" | "invalid-change";

const TEXT_EVENTS = new Map<string, readonly string[]>([
  ["cf-input", ["value"]],
  ["cf-change", ["value"]],
  ["cf-submit", ["value"]],
  ["cf-keydown", ["key", "shiftKey", "ctrlKey", "metaKey", "altKey"]],
]);

const SELECTION = ["from", "to", "version", "hasUnconfirmedBefore"];

/**
 * Scalar fields a control can supply under CLIENT-30. Keep this in step with
 * the compiler's `sent_data`. Omitted events carry no data. In particular,
 * focus, blur and key presses can echo text the pattern put in the editor.
 * Never add a property that `runtime/core/verify/src/plan/viewer.rs` lists as
 * drawn, because it can hold a private value.
 */
const EVENT_DATA = new Map<string, Map<string, readonly string[]>>([
  ["cf-checkbox", new Map([["cf-change", ["checked"]]])],
  [
    "cf-code-editor",
    new Map([["cf-change", SELECTION], ["cf-selection-change", SELECTION]]),
  ],
  ["cf-collapsible", new Map([["cf-toggle", ["open"]]])],
  ["cf-image-input", new Map([["cf-change", ["value"]]])],
  ["cf-input", TEXT_EVENTS],
  [
    "cf-keybind",
    new Map([[
      "cf-keybind",
      ["code", "key", "alt", "ctrl", "meta", "shift", "repeat"],
    ]]),
  ],
  ["cf-list-item", new Map([["cf-expand", ["expanded"]]])],
  [
    "cf-map",
    new Map([
      ["cf-marker-click", ["index"]],
      ["cf-click", ["lat", "lng"]],
      ["cf-bounds-change", ["lat", "lng", "zoom"]],
    ]),
  ],
  ["cf-markdown", new Map([["cf-checkbox-change", ["checked", "index"]]])],
  ["cf-message-input", new Map([["cf-send", ["message"]]])],
  [
    "cf-person-input",
    new Map([["cf-pick-address", ["address"]], ["cf-pick-principal", [
      "value",
    ]]]),
  ],
  ["cf-principal-input", new Map([["cf-change", ["value"]]])],
  ["cf-select", new Map([["cf-change", ["value"]], ["change", ["value"]]])],
  ["cf-submit-input", new Map([["submit", ["text", "value"]]])],
  ["cf-tabs", new Map([["cf-change", ["value"]]])],
  ["cf-textarea", TEXT_EVENTS],
  [
    "cf-vscroll",
    new Map([["cf-scroll", ["scrollTop", "scrollHeight", "clientHeight"]]]),
  ],
]);

const EDITING_EVENTS = new Set([
  "beforeinput",
  "cf-change",
  "cf-input",
  "cf-keydown",
  "cf-keypress",
  "cf-submit",
  "change",
  "input",
  "keydown",
  "keypress",
  "submit",
]);

interface TemplateEntry {
  readonly definition: TemplateDef;
  readonly constants: ReadonlyMap<number, unknown>;

  /** The blueprint, or why there is none, outside and inside a drawing. */
  readonly blueprints: Map<boolean, Blueprint | string>;
}

interface MountSlot {
  readonly anchor: DomNode;

  /** Whether the content is part of a drawing. */
  readonly drawing: boolean;

  child?: Mounted;
}

interface Slot extends MountSlot {
  minimum?: DomNode;
  readonly kind: "slot";
}

interface Region extends MountSlot {
  readonly kind: "region";
  readonly arms: ReadonlyMap<number, number>;
  readonly fallback?: number;
  selection?: { readonly arm: number | undefined };
}

/**
 * Stands in the place of a list that could not be computed (VIEW-79). A drawing
 * and a selection show text only in an element of their own.
 */
function failedList(host: DomHost, parent: DomNode, drawing: boolean): DomNode {
  const text = host.createTextNode("This list is not available.");
  const { localName } = parent as Partial<DomElement>;
  const choices = localName === "select" || localName === "optgroup";
  if (!choices && (!drawing || localName === "text" || localName === "tspan")) {
    return text;
  }
  const element = choices
    ? host.createElement("option")
    : host.createElementNS(svgNamespace, "text");
  if (choices) element.setAttribute("disabled", "");
  else element.setAttribute("y", "1em");
  element.insertBefore(text, null);
  return element;
}

interface List {
  readonly windowId: number;
  readonly anchor: DomNode;

  /** Whether the items are parts of a drawing. */
  readonly drawing: boolean;

  readonly items: Map<ListKey, Mounted>;

  /** What the page shows in the place of a list that failed. */
  notice?: DomNode;
}

interface Mounted {
  readonly subId: number;
  readonly path: readonly PatternStep[];
  readonly shown: Map<HoleId, string | number | bigint | boolean>;

  /** Tells a screen reader what each reviewed control discloses. */
  readonly describe: readonly (() => void)[];

  readonly instance: InstanceRef;
  readonly templateKey: TemplateKey;
  readonly first: DomNode;
  readonly last: DomNode;
  readonly holes: Map<HoleId, readonly HoleWriter[]>;
  readonly regions: readonly Region[];
  readonly slots: readonly Slot[];
  readonly lists: readonly List[];
  readonly cleanups: readonly (() => void)[];
  readonly children: Set<Mounted>;
  owner?: Mounted;
  slot?: Slot | Region;
  list?: List;
  item?: { key: ListKey; readonly inserted: number };
}

interface HoleWriter {
  readonly node: DomNode;
  readonly editingValue: boolean;
  readonly write: (value: unknown) => boolean;

  /** The latest value from the core for a control that a person can edit. */
  latest?: unknown;

  /** Names that `write` restores before its component receives the value. */
  readonly shape?: ValueShape;

  /** Names the declaration a style sink refuses in a value. */
  readonly refused?: ReturnType<typeof makeWriter>["refused"];
}

const activations = new WeakMap<RenderEvent, () => boolean>();
const boundClicks = new WeakSet<Event>();
const reviewedClicks = new WeakSet<DomElement>();

function repeatedEnter(event: Event) {
  return typeof KeyboardEvent !== "undefined" &&
    event instanceof KeyboardEvent &&
    event.key === "Enter" && event.repeat;
}

/** Holding Enter must not generate another click on a reviewed control. */
function preventRepeatedEnter(event: Event) {
  if (repeatedEnter(event)) event.preventDefault();
}

/** Enter in an input can click its form's first submitter, a sibling. */
function preventRepeatedSubmit(event: Event) {
  if (
    !repeatedEnter(event) || !(event.target instanceof HTMLInputElement) ||
    !event.target.form
  ) return;
  for (const control of event.target.form.elements) {
    if (
      (control instanceof HTMLButtonElement ||
        control instanceof HTMLInputElement) &&
      control.type === "submit"
    ) {
      if (reviewedClicks.has(control)) event.preventDefault();
      return;
    }
  }
}

/** Even an ordinary binding owns its click. Bubbling cannot authorize an ancestor. */
function ownsClick(element: DomElement, event: Event) {
  if (boundClicks.has(event)) return false;
  boundClicks.add(event);
  return ownsActivationPath(element, event);
}

function controlName(element: DomElement) {
  const text = (nodes: DomElement["labels"]) =>
    Array.from(nodes ?? [], (node) => node.textContent?.trim()).filter(Boolean)
      .join(" ");
  const controlName = text(element.ariaLabelledByElements) ||
    element.getAttribute("aria-label")?.trim() || text(element.labels) ||
    element.getAttribute("label")?.trim() ||
    element.getAttribute("placeholder")?.trim() ||
    (element.localName === "button" || element.localName === "cf-button"
      ? element.textContent?.trim()
      : undefined);
  return controlName ? { controlName } : {};
}

/** Returns a local mount check only for an original browser activation. */
export function activation(event: RenderEvent) {
  return activations.get(event);
}

/** A write that waits until it can no longer replace text a person enters. */
interface DeferredWrite {
  /** Latest core value for the writer, including resets. */
  readonly value: unknown;

  /** Address of the command that supplied the deferred value. */
  readonly issue: SinkIssue;

  /** Gesture whose immediate result supplied the value, if one did. */
  readonly gesture?: RenderEvent;
}

/** A bound instance whose nodes are still staged in a fragment. */
interface Prepared {
  /** The instance to link into the renderer's mount tree. */
  readonly mounted: Mounted;

  /** The detached range to insert. */
  readonly fragment: DomNode;
}

interface Destination {
  readonly place?: DomNode;
  readonly subId: number;
  readonly step?: PatternStep;
  readonly owner?: Mounted;
  readonly slot?: Slot | Region;
  readonly list?: List;
}

/** A template on the page, which the core can find by `instance`. */
export interface PaintedTemplate {
  readonly instance: InstanceRef;
  readonly key: TemplateKey;

  /** Whether it is the template of the page itself, inside no other one. */
  readonly top: boolean;
}

/** A mounted control that asks for a review, with the values that it shows. */
export interface ReviewTarget {
  /** The delivery stream that owns the control. */
  readonly subId: number;

  /** The application sites from that subscription to the control. */
  readonly path: readonly PatternStep[];

  planHash: string;
  templateHash: string;

  /** Projection slot of the owning list, or zero for the subscription. */
  windowId: number;

  handler: number;
  node: number;

  /** Surface name from the signed template's constants. */
  pattern: string;

  /** Action name on this control. */
  action: string;

  /** Evidence names declared on the surface, in order. */
  integrity: readonly string[];

  /** Key of the owning row. The server's answer can replace one made here. */
  readonly owningRow: string | undefined;

  /** Membership changes drawn by this control. */
  readonly acts?: Act[];

  /** What the page showed for each hole when it made this target. */
  disclosed: Record<string, string>;

  view: number;
  columns: ReadonlyMap<string, number>;

  /** Names of the disclosed string literal unions, by hole and tag. */
  cases: ReadonlyMap<string, ReadonlyMap<number, string>>;

  /** A challenge protocol can prepare the binding before activation. */
  onFocus: boolean;

  /** Native submit events can originate outside the submitter. */
  form: boolean;

  /**
   * Whether the field of a disclosed hole shows what a person entered, and no
   * answer can still confirm it.
   */
  settled: (hole: string) => boolean;

  /**
   * Writes the core's value into each disclosed field that still shows what a
   * person entered, although the core has made something else of it. A press
   * that such a field had refused can then succeed.
   */
  showCurrent: () => void;
}

/** Browser callbacks for declared gestures and core-side refusals. */
export interface RendererOptions {
  /** Receives a checked address and the person's new-tab preference. */
  readonly onOpenAddress?: (address: string, newTab: boolean) => void;

  /** Receives a released outside URL on trusted activation. */
  readonly onOpenExternalUrl?: (url: string) => void;

  /** Receives the mounted root's title, including resets. */
  readonly onTitleChange?: (title: string | undefined) => void;

  /** Holds the parameters of the page whose root pattern this draws. */
  readonly urlParameters?: UrlParameters;

  /** Receives only the values written to this control by its template. */
  readonly onSpaceAct?: (
    proposal: Readonly<Record<string, unknown>>,
    plan: string,
    subId: number,
  ) => Promise<void>;

  /** Removes a view's refusal before checking visibility at the start of a press. */
  readonly onPress?: () => void;

  /** Captures the confirmed disclosure while a browser control is pressed. */
  readonly onReviewPress?: (
    target: ReviewTarget,
  ) => (() => boolean) | undefined;

  readonly onReview?: (
    target: ReviewTarget,
  ) => ((event: RenderEvent) => void) | undefined;
  readonly guests?: GuestSession;

  /** Space that holds the guest files for this subscription. */
  readonly guestSpace?: (subId: number) => string | undefined;

  readonly onGuest?: SubmitGuest;

  /**
   * Receives an event. An event that the page made without a person has
   * `current`, which says whether the element that made it is still shown.
   */
  readonly onEvent?: (event: RenderEvent, current?: () => boolean) => void;

  /** Reports a view that cannot be drawn until a fresh delivery. */
  readonly onWithheld?: (subId: number) => void;

  readonly onRefused?: (refusal: Extract<Change, { kind: "Refused" }>) => void;
  /** Receives rejected writes that waited for a composition, a report or an answer. */
  readonly onDeferredIssue?: (issue: SinkIssue) => void;

  readonly components?: ComponentBindingRegistry;

  /** Uploads selections and reads files for the mounted session. */
  readonly files?: FileSession | ((subId: number) => FileSession | undefined);

  /** Opens and closes instance references at their template slots. */
  readonly parts?: Parts;

  /** Identifies the page even when a part draws its root first. */
  readonly isPage?: (subId: number) => boolean;

  /** Binds a code editor to the value hole it has in a painted template. */
  readonly bindEditor?: (
    element: DomElement,
    painted: PaintedTemplate,
    hole: HoleId,
  ) => (() => void) | undefined;
}

/** The page no longer shows what the person saw when they made a gesture. */
export const changedReview = { class: "evidence" } as const;

/** A new version of the pattern has no field for a text that a person typed. */
export const textLost = {
  class: "handler",
  detail: "This page was updated. Some of what you typed could not be kept.",
} as const;

/** A person could not see a part of what a press would have confirmed. */
export interface UnseenReview {
  readonly class: "evidence";

  /**
   * Whether something hides the part, or it was out of view and the page has
   * scrolled to the control.
   */
  readonly unseen: "covered" | "away";

  /** The text of the value. Without it, the part is the control itself. */
  readonly value?: string;
}

/** Whether a refusal says what a person could not see. */
export function isUnseenReview(reason: Reason): reason is UnseenReview {
  return "unseen" in reason;
}

function refusalOf({ reason, value }: PressRefusal): Reason | UnseenReview {
  return reason === "changed"
    ? changedReview
    : { class: "evidence", unseen: reason, value };
}

/** Applies decoded changes to reusable templates under a single DOM root. */
export class Renderer {
  readonly #presses?: ReviewPresses;

  /** Several confirmed deliveries can share the next paint. */
  validateReviewPresses() {
    this.#presses?.validate();
  }

  readonly #pendingDisplays: PendingDisplays;
  readonly #pendingEdits: PendingEdits;
  readonly #sentTexts = new SentTexts();
  readonly #pendingSigns: PendingSigns;
  readonly #document: DomHost;
  readonly #root: DomContainer;
  readonly #observeTransitions: ReturnType<typeof observeTransitions>;
  readonly #options: RendererOptions;
  readonly #templates = new Map<string, Map<number, TemplateEntry>>();
  readonly #instances = new Map<InstanceId, Mounted>();
  readonly #roots = new Set<Mounted>();
  readonly #deferredWrites = new Map<HoleWriter, DeferredWrite>();
  readonly #startComposition: EventListener;
  readonly #endComposition: EventListener;
  readonly #afterComposition: EventListener;
  readonly #leaveComposition: EventListener;
  readonly #resumeComposition: EventListener;
  #composing: DomNode | null = null;
  #insertions = 0;
  #applying = false;
  #disposed = false;

  constructor(
    document: DomHost,
    root: DomContainer,
    options: RendererOptions = {},
  ) {
    if (document === globalThis.document) options.components?.register?.();
    this.#document = document;
    this.#pendingDisplays = new PendingDisplays(document, root);
    this.#pendingSigns = new PendingSigns(document, root);
    this.#pendingEdits = new PendingEdits(
      () => this.#writeDeferred(),
      (element) => this.#text(element),
    );
    this.#observeTransitions = observeTransitions(document);
    this.#root = root;
    this.#options = options;
    if (options.onReviewPress && document === globalThis.document) {
      this.#presses = new ReviewPresses(root, (refusal) => {
        options.onRefused?.({
          kind: "Refused",
          event: undefined,
          reason: refusalOf(refusal),
        });
      }, options.onPress);
    }
    this.#startComposition = (event) => {
      this.#composing = event.target as DomNode | null;
      if (this.#composing) this.#pendingEdits.compose(this.#composing);
    };
    this.#endComposition = (event) => {
      if (event.target === this.#composing) this.#composing = null;
    };
    // The control reports the composed text between these two listeners, so
    // the value that waited cannot replace it first.
    this.#afterComposition = () => this.#writeDeferred();
    // A field can report its last change or lose focus without the input
    // method ending the composition. Finish it before the report runs.
    this.#leaveComposition = (event) => {
      const field = this.#composing;
      if (!field || !Object.is(event.target, field)) return;
      // A window switch keeps the field active. A component can also send
      // `cf-change` for each letter while the person is still composing.
      const root = field.getRootNode?.() ?? this.#document;
      if (event.type !== "change" && root.activeElement === field) return;
      event.composedPath()[0]?.dispatchEvent(
        new Event("compositionend", { bubbles: true, composed: true }),
      );
    };
    this.#resumeComposition = (event) => {
      // Some input methods keep composing after a native `change`.
      const root = this.#root.getRootNode?.() ?? this.#document;
      if (!this.#composing && Object.is(root.activeElement, event.target)) {
        event.composedPath()[0]?.dispatchEvent(
          new Event("compositionstart", { bubbles: true, composed: true }),
        );
      }
    };
    root.addEventListener("compositionupdate", this.#resumeComposition, true);
    root.addEventListener("cf-change", this.#leaveComposition, true);
    root.addEventListener("change", this.#leaveComposition, true);
    root.addEventListener("blur", this.#leaveComposition, true);
    root.addEventListener("compositionstart", this.#startComposition, true);
    root.addEventListener("compositionend", this.#endComposition, true);
    root.addEventListener("compositionend", this.#afterComposition);
  }

  /** Texts that go back to their component if an event does not take effect. */
  get sentTexts() {
    return this.#sentTexts;
  }

  /** Presentation of submitted gestures until their outcomes arrive. */
  get pendingDisplays() {
    return this.#pendingDisplays;
  }

  /** Pressed controls that the host marks until their events are answered. */
  get pendingSigns() {
    return this.#pendingSigns;
  }

  /** Text controls whose gestures the host reports as sent and answered. */
  get pendingEdits() {
    return this.#pendingEdits;
  }

  /** Registers an immutable decoded template and its plan's constant table. */
  registerTemplate(
    key: TemplateKey,
    definition: TemplateDef,
    constants: ReadonlyMap<number, unknown> = new Map(),
  ): void {
    this.#assertOpen();
    let plan = this.#templates.get(key.planHash);
    if (!plan) this.#templates.set(key.planHash, plan = new Map());
    if (!plan.has(key.templateId)) {
      plan.set(key.templateId, {
        definition,
        constants,
        blueprints: new Map(),
      });
    }
  }

  /**
   * Applies commands in order and returns the addresses of refused writes.
   *
   * @param gesture The gesture whose submission returned these commands.
   */
  apply(changes: readonly Change[], gesture?: RenderEvent): RenderIssue[] {
    this.#assertOpen();
    if (this.#applying) {
      throw new Error(
        "Renderer changes must be applied outside an active batch",
      );
    }
    const issues: RenderIssue[] = [];
    this.#applying = true;
    try {
      this.#pendingDisplays.suspend();
      for (const [changeIndex, change] of changes.entries()) {
        const fault = this.#apply(
          change,
          changeIndex,
          (issue) => issues.push({ ...issue, changeIndex }),
          gesture,
        );
        if (fault) issues.push({ kind: fault, changeIndex });
      }
    } finally {
      this.#applying = false;
      this.#pendingDisplays.resume();
      this.#presses?.validate();
    }
    return issues;
  }

  /** Removes all views and their templates, so that others can take their place. */
  clear(): void {
    this.#assertOpen();
    if (this.#applying) {
      throw new Error("Cannot clear the renderer during a batch");
    }
    // The controls of these signs are removed with the views.
    this.#pendingSigns.clear();
    for (const root of this.#roots) this.#unmount(root);
    this.#templates.clear();
  }

  /** Releases mounted content, event registrations, and template blueprints. */
  dispose(): void {
    if (this.#disposed) return;
    if (this.#applying) {
      throw new Error("Cannot dispose the renderer during a batch");
    }
    this.#disposed = true;
    this.#pendingSigns.clear();
    this.#presses?.dispose();
    this.#composing = null;
    this.#deferredWrites.clear();
    for (const root of this.#roots) this.#unmount(root);
    this.#root.removeEventListener(
      "compositionstart",
      this.#startComposition,
      true,
    );
    this.#root.removeEventListener(
      "compositionend",
      this.#endComposition,
      true,
    );
    this.#root.removeEventListener("compositionend", this.#afterComposition);
    this.#root.removeEventListener(
      "compositionupdate",
      this.#resumeComposition,
      true,
    );
    this.#root.removeEventListener("cf-change", this.#leaveComposition, true);
    this.#root.removeEventListener("change", this.#leaveComposition, true);
    this.#root.removeEventListener("blur", this.#leaveComposition, true);
    this.#templates.clear();
  }

  #assertOpen(): void {
    if (this.#disposed) throw new Error("The renderer is disposed");
  }

  #apply(
    change: Change,
    changeIndex: number,
    report: Report,
    gesture?: RenderEvent,
  ): Fault | undefined {
    switch (change.kind) {
      case "Mount":
        return this.#mount(change, report);
      case "Minimum": {
        const slot = this.#instance(change.instance)?.slots[change.slot];
        if (!slot?.anchor.parentNode) return "unknown-target";
        if (slot.child) return "invalid-change";
        slot.minimum?.parentNode?.removeChild(slot.minimum);
        slot.minimum = change.text === undefined
          ? undefined
          : this.#document.createTextNode(change.text);
        if (slot.minimum) {
          slot.anchor.parentNode.insertBefore(slot.minimum, slot.anchor);
        }
        return;
      }
      case "ViewRefused":
        if (!this.#options.parts?.withheld(change.subId)) {
          this.#options.onWithheld?.(change.subId);
        }
        return;
      case "Ended":
        return;
      case "Refused":
        this.#options.onRefused?.(change);
        return;
      case "Baseline":
      case "Unreturned":
        return;
      case "Unmount":
      case "SetHole":
      case "SetRegion": {
        const mounted = this.#instance(change.instance);
        if (!mounted) return "unknown-target";
        if (change.kind === "Unmount") {
          this.#unmount(mounted);
          return;
        }
        if (change.kind === "SetRegion") {
          return this.#setRegion(mounted, change, report);
        }
        return this.#setHole(
          mounted,
          change,
          changeIndex,
          report,
          gesture,
        );
      }
      case "ListReason": {
        const list = this.#list(change.list);
        const parent = list?.anchor.parentNode;
        if (!list || !parent) return "unknown-target";
        list.notice?.parentNode?.removeChild(list.notice);
        list.notice = undefined;
        if (change.reason === "failed") {
          list.notice = failedList(this.#document, parent, list.drawing);
          parent.insertBefore(list.notice, list.anchor);
        }
        return;
      }
      case "ListInsert":
      case "ListMove":
      case "ListRemove":
      case "Rekey":
        return this.#changeList(change, report);
    }
  }

  /** The number of list items inserted so far, including those since removed. */
  get insertions(): number {
    return this.#insertions;
  }

  /** When the enclosing list item appeared, also for a control inside a part. */
  insertedAt(ref: InstanceRef): number | undefined {
    let at = this.#instance(ref);
    while (at && !at.item) at = at.owner;
    return at?.item?.inserted;
  }

  #instance(ref: InstanceRef): Mounted | undefined {
    if (typeof ref === "number") return this.#instances.get(ref);
    return this.#instance(ref.instance)?.regions[ref.region]?.child;
  }

  /**
   * Names the template of an instance and the rows that this template and the
   * ones around it show. Returns nothing if the page does not show the instance
   * or if it is in an embedded view, whose row the page does not know.
   */
  place(ref: InstanceRef): string | undefined {
    let mounted = this.#instance(ref);
    if (!mounted) return;
    let place = String(mounted.subId);
    for (; mounted; mounted = mounted.owner) {
      const { templateKey: key, owner, slot, list, item } = mounted;
      if (slot?.kind === "slot") return;
      const part = slot
        ? owner!.regions.indexOf(slot)
        : list && owner!.lists.indexOf(list);
      // A row key can be a bigint. Its type distinguishes it from a text
      // or number with the same digits.
      const row = item && [typeof item.key, String(item.key)];
      place += JSON.stringify([key.planHash, key.templateId, part, row]);
    }
    return place;
  }

  /** Returns the instance at a place if there is exactly one. */
  find(place: string | undefined): InstanceRef | undefined {
    const found: InstanceRef[] = [];
    const visit = (all: Iterable<Mounted>) => {
      for (const { instance, children } of all) {
        if (this.place(instance) === place) found.push(instance);
        visit(children);
      }
    };
    if (place) visit(this.#roots);
    return found.length === 1 ? found[0] : undefined;
  }

  #list(ref: ListRef): List | undefined {
    return this.#instance(ref.instance)?.lists[ref.list];
  }

  #destination(parent: MountParent): Destination | undefined {
    if (parent.kind === "root") {
      return {
        subId: parent.subId,
        place: this.#options.parts?.destination(parent.subId),
      };
    }
    if (parent.kind === "list-item") {
      const owner = this.#instance(parent.list.instance);
      const list = owner?.lists[parent.list.list];
      if (list && owner) return { owner, list, subId: owner.subId };
      return;
    }
    const owner = this.#instance(parent.instance);
    const slot = parent.kind === "region"
      ? owner?.regions[parent.region]
      : owner?.slots[parent.slot];
    if (slot && owner) {
      return {
        owner,
        slot,
        subId: owner.subId,
        step: parent.kind === "slot" ? parent.step : undefined,
      };
    }
  }

  #mount(
    change: Extract<Change, { kind: "Mount" }>,
    report: Report,
  ): Fault | undefined {
    if (this.#instances.has(change.instance)) return "invalid-change";
    const destination = this.#destination(change.parent);
    if (!destination) return "unknown-target";
    if (
      destination.slot?.child ||
      (destination.slot?.kind === "slot" && destination.slot.minimum)
    ) {
      return "invalid-change";
    }
    const prepared = this.#prepare(
      change.instance,
      change.templateKey,
      destination,
      report,
    );
    if (typeof prepared === "string") return prepared;
    if (prepared) this.#attach(prepared, destination, report);
  }

  /** Clones a blueprint and binds instance-local targets before insertion. */
  #prepare(
    instance: InstanceRef,
    templateKey: TemplateKey,
    destination: Destination,
    report: Report,
  ): Prepared | Fault | undefined {
    const entry = this.#templates.get(templateKey.planHash)?.get(
      templateKey.templateId,
    );
    if (!entry) return "unknown-target";
    const { drawing = false } = destination.slot ?? destination.list ?? {};
    let blueprint = entry.blueprints.get(drawing);
    if (blueprint === undefined) {
      try {
        blueprint = compileTemplate(
          this.#document,
          entry.definition,
          entry.constants,
          drawing,
        );
      } catch (error) {
        blueprint = error instanceof TemplateCompileError
          ? error.message
          : "Could not compile template";
      }
      entry.blueprints.set(drawing, blueprint);
    }
    if (typeof blueprint === "string") {
      report({ kind: "invalid-template", templateKey, message: blueprint });
      return;
    }
    const cleanups: (() => void)[] = [];
    try {
      return this.#bindTemplate(
        blueprint,
        entry.definition,
        entry.constants,
        instance,
        templateKey,
        destination,
        cleanups,
        report,
      );
    } catch {
      runCleanups(cleanups);
      report({
        kind: "invalid-template",
        templateKey,
        message: "Could not bind template",
      });
    }
  }

  /** Binds the clone and records each resource as soon as it is acquired. */
  #bindTemplate(
    blueprint: Blueprint,
    definition: TemplateDef,
    constants: ReadonlyMap<number, unknown>,
    instance: InstanceRef,
    templateKey: TemplateKey,
    destination: Destination,
    cleanups: (() => void)[],
    report: Report,
  ): Prepared {
    const { subId, step } = destination;
    const fileSource = this.#options.files;
    const files = typeof fileSource === "function"
      ? fileSource(subId)
      : fileSource;
    const { view } = definition;
    const fragment = this.#document.importNode?.(blueprint.tree, true) ??
      blueprint.tree.cloneNode(true);
    const holes = new Map<HoleId, readonly HoleWriter[]>();
    const components = this.#options.components;
    const styleChanged = (element: DomElement) =>
      this.#observeTransitions?.(element, cleanups);
    for (const path of blueprint.transitions) {
      styleChanged(atPath(fragment, path) as DomElement);
    }
    const live = (node: DomNode) =>
      !this.#disposed && !this.#applying && this.#root.contains(node);
    const open = this.#options.onOpenAddress;
    if (open) {
      for (const path of blueprint.cellLinks) {
        const node = atPath(fragment, path);
        Reflect.set(node, "openAddress", (address: string, newTab: boolean) => {
          if (live(node)) open(address, newTab);
        });
        cleanups.push(() => Reflect.set(node, "openAddress", undefined));
      }
    }
    const prepareLinks: (() => void)[] = [];
    const proposals = new Map<DomNode, Record<string, unknown>>();
    for (const path of blueprint.spaceActs) {
      const element = atPath(fragment, path) as DomElement;
      const proposal: Record<string, unknown> = Object.create(null);
      proposals.set(element, proposal);
      const act = this.#options.onSpaceAct;
      if (!act) continue;
      Reflect.set(element, "active", true);
      let pending = false;
      const invoke: EventListener = (event) => {
        if (
          !event.isTrusted || pending || this.#disposed || this.#applying ||
          !this.#root.contains(element)
        ) return;
        pending = true;
        element.setAttribute("aria-busy", "true");
        void act(structuredClone(proposal), templateKey.planHash, subId)
          .finally(
            () => {
              pending = false;
              element.setAttribute("aria-busy", "false");
            },
          );
      };
      element.addEventListener("click", invoke);
      cleanups.push(() => element.removeEventListener("click", invoke));
    }
    function proposed(node: DomNode, name?: string) {
      const values = proposals.get(node);
      if (!values || !name) return;
      return {
        dispose: undefined,
        write(value: unknown) {
          values[name] = value;
          if (name === "act") Reflect.set(node, name, value);
          return true;
        },
      };
    }

    const urlValues = new Map<DomNode, (value: unknown) => boolean>();
    for (const { path, name, change } of blueprint.urlParameters) {
      const element = atPath(fragment, path);
      const { eventType, handles, payload } = blueprint.events[change];
      const inputs = (names: readonly string[], value: string) =>
        Object.fromEntries(names.map((key) => [key, value]));
      urlValues.set(
        element,
        urlParameterWriter(
          name,
          () => this.#page(mounted) ? this.#options.urlParameters : undefined,
          (value) =>
            // An event cannot be sent while a delivery is being applied.
            queueMicrotask(() => {
              const current = () =>
                !this.#disposed && this.#root.contains(element);
              if (!current()) return;
              this.#options.onEvent?.({
                instance,
                subId,
                bindingIndex: change,
                eventType,
                handles: inputs(handles, value),
                payload: inputs(payload, value),
              }, current);
            }),
        ),
      );
    }
    const urlValue = (node: DomNode, name?: string) => {
      const write = name === "value" ? urlValues.get(node) : undefined;
      return write && { write, dispose: undefined };
    };

    if (this.#options.bindEditor) {
      for (const [hole, targets] of blueprint.holes) {
        for (const { path, component, name } of targets) {
          if (!component || name !== "value") continue;
          const element = atPath(fragment, path) as DomElement;
          if (element.localName !== "cf-code-editor") continue;
          const release = this.#options.bindEditor(
            element,
            {
              instance,
              key: templateKey,
              top: destination.owner === undefined,
            },
            hole,
          );
          if (release) cleanups.push(release);
        }
      }
    }
    const fileLocation = (hole: number) => {
      let owner = this.#instance(instance);
      // An applied pattern inherits the nearest list row for file reads.
      while (owner && !owner.item) owner = owner.owner;
      const row = owner?.item ? String(owner.item.key) : "0".repeat(64);
      return { view, row, column: definition.holes.get(hole)!.field };
    };
    for (const [hole, targets] of blueprint.holes) {
      holes.set(
        hole,
        targets.map(({ path, name, sink, component, shape }) => {
          const node = atPath(fragment, path);
          if ((node as DomElement).localName === "cf-access") {
            Reflect.set(node, "accessHere", this.#options.guestSpace?.(subId));
          }
          const { write, dispose, refused }: ReturnType<typeof makeWriter> =
            (sink.kind === "InsideLink" || sink.kind === "OutsideLink") &&
              name === "href"
              ? bindLink(
                node as DomElement,
                sink.kind,
                this.#options,
                prepareLinks,
                () => live(node),
              )
              : sink.kind === "BlobSource"
              ? fileWriter(
                node,
                name,
                files,
                () => fileLocation(hole),
              )
              : proposed(node, name) ?? urlValue(node, name) ?? makeWriter(
                node,
                name,
                sink,
                components,
                component,
                styleChanged,
              );
          if (dispose) cleanups.push(dispose);
          const named = shape ? namedWriter(shape, write) : write;
          return {
            node,
            editingValue: sink.kind === "ComponentProperty"
              ? sink.property === "value"
              : name?.toLowerCase() === "value",
            shape,
            write: sink.kind === "ComponentProperty"
              ? withholding(node, sink.property, named)
              : named,
            refused,
          };
        }),
      );
    }
    for (const { path, node, index } of blueprint.guests) {
      const element = atPath(fragment, path);
      const { guests, onGuest } = this.#options;
      const space = this.#options.guestSpace?.(subId);
      // The first paint has no authenticated transport. Keep the frame
      // inert until the live renderer takes ownership.
      if (!guests || !space || !onGuest || !(element instanceof HTMLElement)) {
        for (const { hole } of node.bindings) {
          if (hole !== undefined) holes.set(hole, []);
        }
        continue;
      }
      const guest = bindGuest(
        guests,
        space,
        element,
        node,
        templateKey.planHash,
        instance,
        index,
        (event, signal) => onGuest({ ...event, subId }, signal),
        files,
        fileLocation,
      );
      cleanups.push(guest.close);
      for (const { hole } of node.bindings) {
        if (hole === undefined) continue;
        holes.set(hole, [...holes.get(hole) ?? [], {
          node: element,
          editingValue: false,
          write: (value) => guest.write(hole, value),
        }]);
      }
    }
    const regions = blueprint.regions.map((
      { path, arms, fallback, drawing },
    ): Region => ({
      kind: "region",
      anchor: atPath(fragment, path),
      drawing,
      arms,
      fallback,
    }));
    const lists = blueprint.lists.map(({ path, windowId, drawing }) => ({
      windowId,
      anchor: atPath(fragment, path),
      drawing,
      items: new Map<ListKey, Mounted>(),
    }));
    const describe: (() => void)[] = [];
    const slots = blueprint.slots.map(({ path, member }): Slot => {
      const anchor = atPath(fragment, path);
      const parts = this.#options.parts;
      if (member !== undefined && parts) {
        let remove: (() => boolean) | undefined;
        cleanups.push(() => remove?.());
        holes.set(member, [{
          node: anchor,
          editingValue: false,
          write(value) {
            const focused = remove?.();
            remove = parts.show(
              anchor,
              subId,
              mounted.path.length,
              value,
              focused,
            );
            return true;
          },
        }]);
      }
      return { kind: "slot", anchor, drawing: false };
    });
    for (
      const [bindingIndex, { path, eventType, handles, payload, review, guest }]
        of blueprint
          .events
          .entries()
    ) {
      if (guest) continue;
      const element = atPath(fragment, path) as DomElement;
      if (urlValues.has(element)) continue;
      if (
        element.localName === "cf-file" && eventType === "cf-files" &&
        payload.includes("files")
      ) {
        cleanups.push(bindPicker(element, files, (files) => {
          if (this.#disposed || !this.#root.contains(element)) return;
          const gesture: RenderEvent = {
            ...controlName(element),
            subId,
            instance,
            bindingIndex,
            eventType,
            handles: {},
            payload: { files },
          };
          this.#pendingSigns.capture(gesture, element, { type: eventType });
          this.#options.onEvent?.(gesture);
        }));
        continue;
      }
      this.#pendingEdits.bind(element, eventType, cleanups, !review);
      let challenge: ((event: RenderEvent) => void) | undefined;
      const target = (onFocus: boolean) => {
        if (!review || this.#disposed || this.#applying) return;
        let owner: Mounted | undefined = mounted;
        while (owner && !owner.item && owner.slot?.kind !== "slot") {
          owner = owner.owner;
        }
        const disclosed: Record<string, string> = {};
        const columns = new Map<string, number>();
        const cases = new Map<string, ReadonlyMap<number, string>>();
        for (const id of review.discloses) {
          const hole = definition.holes.get(id)!;
          columns.set(String(id), hole.field);
          if (hole.cases) cases.set(String(id), hole.cases);
          const value = this.#displayed(mounted, id, element);
          if (value === undefined) return;
          disclosed[id] = String(value);
        }
        return {
          ...review,
          subId,
          path: mounted.path,
          onFocus,
          form: element.localName === "form",
          windowId: owner?.list?.windowId ?? 0,
          planHash: templateKey.planHash,
          get owningRow() {
            return owner?.item?.key.toString() ?? mounted.path.at(-1)?.row;
          },
          acts: typeof Element !== "undefined" && element instanceof Element
            ? accessActs(
              element,
              new Set(
                review.discloses.flatMap((id) =>
                  (holes.get(id) ?? []).flatMap(({ node }) =>
                    node instanceof Element ? [node] : []
                  )
                ),
              ),
            )
            : [],
          disclosed,
          view,
          columns,
          cases,
          settled: (hole: string) =>
            this.#entries(mounted, [Number(hole)], element)
              .some(({ node }) => this.#pendingEdits.settled(node)),
          showCurrent: () =>
            this.#showCurrent(
              this.#entries(mounted, review.discloses, element),
            ),
        };
      };
      const focus = (focusEvent?: Event) => {
        if (challenge) return;
        const current = target(!!focusEvent);
        if (current) challenge = this.#options.onReview?.(current);
      };
      if (review) {
        for (const id of review.discloses) {
          for (const { node, editingValue } of holes.get(id) ?? []) {
            if (editingValue) {
              this.#pendingEdits.follow(node as DomElement, cleanups);
            }
          }
        }
        if (this.#presses && element instanceof Element) {
          cleanups.push(this.#presses.bind(element, eventType, () => {
            const start = target(false);
            if (!start) return () => false;
            const sameDelivery = this.#options.onReviewPress?.(start);
            if (!sameDelivery) return;
            return () => {
              const now = target(false);
              return !!now && now.owningRow === start.owningRow &&
                now.windowId === start.windowId &&
                review.discloses.every((id) =>
                  now.disclosed[id] === start.disclosed[id]
                ) &&
                sameDelivery();
            };
          }, () => ({
            nodes: review.discloses.map((id) =>
              // Only a real document has controls that a person can press.
              mounted.holes.get(id)!.map(({ node }) => node as unknown as Node)
            ),
            texts: review.discloses.map((id) =>
              String(mounted.shown.get(id) ?? "")
            ),
          })));
          describe.push(
            describeControl(element, () =>
              review.discloses.flatMap((id) => {
                const text = String(mounted.shown.get(id) ?? "").trim();
                const nodes = mounted.holes.get(id)!
                  .map(({ node }) => node as unknown as Node)
                  .filter((node) => element.contains(node));
                return text && nodes.length ? [{ text, nodes }] : [];
              })),
          );
        }
        if (eventType === "click") reviewedClicks.add(element);
        element.addEventListener("keydown", preventRepeatedEnter, true);
        cleanups.push(() => {
          reviewedClicks.delete(element);
          element.removeEventListener("keydown", preventRepeatedEnter, true);
        });
        element.addEventListener("focusin", focus);
        cleanups.push(() => element.removeEventListener("focusin", focus));
      }
      const listener: EventListener = (event) => {
        this.#dispatch(
          instance,
          element,
          bindingIndex,
          event,
          handles,
          payload,
          !!review,
          review
            ? (event) => {
              // A nested click that fails dispatch cannot pin a review
              // for the next activation of its ancestor.
              focus();
              const send = challenge;
              challenge = undefined;
              if (send) send(event);
              else this.#sentTexts.failed(event);
            }
            : this.#options.onEvent,
        );
      };
      element.addEventListener(eventType, listener);
      cleanups.push(() => element.removeEventListener(eventType, listener));
    }
    for (const path of blueprint.busy) {
      this.#pendingSigns.exclude(atPath(fragment, path) as DomElement);
    }
    for (const path of blueprint.forms) {
      const form = atPath(fragment, path) as DomElement;
      const preventSubmit: EventListener = (event) => event.preventDefault();
      form.addEventListener("submit", preventSubmit);
      form.addEventListener("keydown", preventRepeatedSubmit, true);
      cleanups.push(() => {
        form.removeEventListener("submit", preventSubmit);
        form.removeEventListener("keydown", preventRepeatedSubmit, true);
      });
    }
    for (const { path, name, sink, component, value } of blueprint.constants) {
      const url = urlValue(atPath(fragment, path), name);
      if (url && typeof value === "string") {
        // Whether this template is the page's root is known once it is mounted.
        queueMicrotask(() => {
          if (!this.#disposed && this.#root.contains(mounted.first)) {
            url.write(value);
          }
        });
        continue;
      }
      const { write, dispose, refused }: ReturnType<typeof makeWriter> =
        proposed(atPath(fragment, path), name) ??
          makeWriter(
            atPath(fragment, path),
            name,
            sink,
            components,
            component,
            styleChanged,
          );
      if (dispose) cleanups.push(dispose);
      if (!write(value)) {
        report({
          kind: "sink-violation",
          templateKey,
          ...naming(refused?.(value, true)),
        });
      }
    }
    for (const declaration of blueprint.rejectedConstants) {
      report({ kind: "sink-violation", templateKey, ...naming(declaration) });
    }

    for (const { path, output, attributes } of blueprint.displays) {
      const element = atPath(fragment, path) as DomElement;
      const boundary = attributes.get("data-pending-scope");
      const perItem = boundary?.kind === "Constant" &&
        constants.get(boundary.value) === "item";
      cleanups.push(this.#pendingDisplays.bind(
        element,
        () => {
          let scope = mounted;
          while (scope.owner && scope.slot?.kind !== "slot") {
            if (perItem && scope.list) return scope;
            scope = scope.owner;
          }
          // A scoped control without its list item cannot match an output.
          return boundary ? element : scope;
        },
        output,
        (name) => {
          const attr = attributes.get(name);
          if (!attr) return;
          if (attr.kind === "Hole") {
            const value = mounted.shown.get(attr.hole);
            return value === undefined ? undefined : String(value);
          }
          const value = constants.get(attr.value);
          if (
            typeof value === "string" || typeof value === "boolean"
          ) return String(value);
        },
      ));
    }
    // Moving children changes the paths in the blueprint.
    for (const prepare of prepareLinks) prepare();
    const first = this.#document.createComment("");
    for (const [hole, def] of definition.holes) {
      if (def.sink.kind !== "Title") continue;
      holes.set(hole, [{
        node: first,
        editingValue: false,
        write: (value: unknown): boolean => {
          const title = typeof value === "string" && value ? value : undefined;
          if (this.#page(mounted)) this.#options.onTitleChange?.(title);
          else if (!mounted.owner) this.#options.parts?.title(subId, title);
          return true;
        },
      }]);
    }
    const last = this.#document.createComment("");
    fragment.insertBefore(first, fragment.childNodes[0] ?? null);
    fragment.insertBefore(last, null);
    const around = destination.owner?.path ?? [];
    const mounted: Mounted = {
      subId,
      path: step ? [...around, step] : around,
      shown: new Map(),
      describe,
      instance,
      templateKey,
      first,
      last,
      holes,
      regions,
      slots,
      lists,
      cleanups,
      children: new Set<Mounted>(),
    };
    return { mounted, fragment };
  }

  #attach(
    { mounted, fragment }: Prepared,
    { owner, slot, list, place }: Destination,
    report: Report,
  ): boolean {
    if (!list) {
      const anchor = slot?.anchor ?? null;
      const parent = anchor ? anchor.parentNode! : place ?? this.#root;
      const nodes = Array.from(fragment.childNodes);
      try {
        parent.insertBefore(fragment, anchor);
      } catch {
        runCleanups(mounted.cleanups);
        for (const node of nodes) node.parentNode?.removeChild(node);
        report({
          kind: "invalid-template",
          templateKey: mounted.templateKey,
          message: "Could not insert template",
        });
        return false;
      }
    }

    if (slot?.child) this.#unmount(slot.child);
    mounted.owner = owner;
    mounted.slot = slot;
    mounted.list = list;
    (owner?.children ?? this.#roots).add(mounted);
    if (slot) slot.child = mounted;
    if (typeof mounted.instance === "number") {
      this.#instances.set(mounted.instance, mounted);
    }
    return true;
  }

  /** The subscription root that owns the document title and URL. */
  #page(mounted: Mounted): boolean {
    return !mounted.owner && (this.#options.isPage?.(mounted.subId) ?? true);
  }

  /** Unlinks an instance and releases its listeners, bindings, and children. */
  #unmount(mounted: Mounted, rollbackNodes?: readonly DomNode[]): void {
    if (typeof mounted.instance === "number") {
      this.#instances.delete(mounted.instance);
    }
    if (this.#page(mounted)) this.#options.onTitleChange?.(undefined);
    else if (!mounted.owner) this.#options.parts?.removing(mounted.subId);
    (mounted.owner?.children ?? this.#roots).delete(mounted);
    if (mounted.slot) {
      mounted.slot.child = undefined;
      if (mounted.slot.kind === "region") mounted.slot.selection = undefined;
    }
    if (mounted.item) mounted.list!.items.delete(mounted.item.key);
    runCleanups(mounted.cleanups);
    for (const writers of mounted.holes.values()) {
      for (const writer of writers) this.#deferredWrites.delete(writer);
    }
    for (const child of mounted.children) this.#unmount(child, rollbackNodes);
    // A failed placement can leave sibling ranges split between two parents.
    const first = rollbackNodes?.indexOf(mounted.first) ?? -1;
    const nodes = rollbackNodes && first >= 0
      ? rollbackNodes.slice(first, rollbackNodes.indexOf(mounted.last) + 1)
      : range(mounted);
    for (const node of nodes) {
      if (this.#composing && node.contains(this.#composing)) {
        this.#composing = null;
      }
      node.parentNode?.removeChild(node);
    }
  }

  #setHole(
    mounted: Mounted,
    change: Extract<Change, { kind: "SetHole" }>,
    changeIndex: number,
    report: Report,
    gesture?: RenderEvent,
  ): Fault | undefined {
    const { hole, value } = change;
    const writers = mounted.holes.get(hole);
    if (!writers) return "unknown-target";
    const issue = {
      kind: "sink-violation",
      templateKey: mounted.templateKey,
      hole,
    } as const;
    const deferredIssue = { ...issue, changeIndex };
    let accepted = true;
    let declaration: string | undefined;
    for (const writer of writers) {
      const { node, editingValue, refused } = writer;
      if (editingValue) writer.latest = value;
      // Other destinations of this hole still show the value. A withheld value
      // does not wait, because the control takes no more text.
      if (
        !(value instanceof UnavailableValue) &&
        (this.#isOlder(writer, gesture) || this.#isComposing(writer))
      ) {
        this.#deferredWrites.set(writer, {
          value,
          issue: deferredIssue,
          gesture,
        });
        continue;
      }
      this.#deferredWrites.delete(writer);
      if (!writer.write(value)) {
        accepted = false;
        declaration ??= refused?.(value, false);
      }
      if (editingValue) this.#pendingEdits.written(node, gesture);
    }
    if (!accepted) report({ ...issue, ...naming(declaration) });
    // A review discloses the name that the component received.
    const shape = writers.find((writer) => writer.shape)?.shape;
    const shown = accepted && shape && !(value instanceof UnavailableValue)
      ? restoreNames(shape, value)
      : value;
    const next = accepted &&
        (typeof shown === "boolean" || typeof shown === "string" ||
          typeof shown === "number" || typeof shown === "bigint")
      ? shown
      : undefined;
    if (next === undefined) mounted.shown.delete(hole);
    else mounted.shown.set(hole, next);
    for (const describe of mounted.describe) describe();
  }

  /**
   * Returns the fields that show something else than the core's value for one
   * of the holes. The text of the pressed control itself is its input, unless
   * a handler also receives its edits.
   */
  #entries(
    mounted: Mounted,
    holes: readonly HoleId[],
    pressed: DomNode,
  ): HoleWriter[] {
    const edits = this.#pendingEdits;
    return holes.flatMap((id) => mounted.holes.get(id) ?? []).filter((writer) =>
      writer.editingValue &&
      (edits.entered(writer.node) || this.#deferredWrites.has(writer)) &&
      (writer.node !== pressed || edits.reported(pressed))
    );
  }

  /** Returns the value that the page shows for a hole at a press. */
  #displayed(mounted: Mounted, hole: HoleId, pressed: DomNode): unknown {
    const [edited] = this.#entries(mounted, [hole], pressed);
    if (!edited) return mounted.shown.get(hole);
    return this.#text(edited.node as DomElement);
  }

  /** Reads the text or value that a control shows. */
  #text(element: DomElement): unknown {
    return this.#options.components?.readText?.(element) ??
      Reflect.get(element, "value");
  }

  /** Writes the core's value into each control that shows a superseded one. */
  #showCurrent(writers: readonly HoleWriter[]): void {
    for (const writer of writers) {
      const { node, latest } = writer;
      if (this.#isComposing(writer) || !this.#pendingEdits.yields(node)) {
        continue;
      }
      writer.write(latest);
      this.#pendingEdits.written(node);
    }
  }

  /** Returns whether a value could replace text that only the page knows. */
  #isOlder(writer: HoleWriter, gesture?: RenderEvent): boolean {
    const waiting = this.#deferredWrites.has(writer);
    return writer.editingValue &&
      this.#pendingEdits.holds(writer.node, waiting, gesture);
  }

  /** Returns whether a write would replace text that a person composes. */
  #isComposing({ node, editingValue }: HoleWriter): boolean {
    return editingValue && this.#composing !== null &&
      node.contains(this.#composing);
  }

  /** Applies the latest value of each destination that need not wait. */
  #writeDeferred(): void {
    const writes = [...this.#deferredWrites].filter(([writer, write]) =>
      !this.#isOlder(writer, write.gesture) && !this.#isComposing(writer)
    );
    if (!writes.length) return;
    for (const [writer] of writes) this.#deferredWrites.delete(writer);
    const rejected = new Set<SinkIssue>();
    const wasApplying = this.#applying;
    this.#applying = true;
    try {
      for (const [writer, { value, issue, gesture }] of writes) {
        if (!writer.write(value)) rejected.add(issue);
        this.#pendingEdits.written(writer.node, gesture);
      }
    } finally {
      this.#applying = wasApplying;
    }
    for (const issue of rejected) this.#options.onDeferredIssue?.(issue);
  }

  #setRegion(
    mounted: Mounted,
    change: Extract<Change, { kind: "SetRegion" }>,
    report: Report,
  ): Fault | undefined {
    const region = mounted.regions[change.region];
    if (!region) return "unknown-target";
    const arm = change.arm !== undefined && region.arms.has(change.arm)
      ? change.arm
      : undefined;
    if (region.selection && region.selection.arm === arm) return;
    const templateId = arm === undefined
      ? region.fallback
      : region.arms.get(arm);
    if (templateId === undefined) {
      if (region.child) this.#unmount(region.child);
    } else {
      const destination = {
        owner: mounted,
        slot: region,
        subId: mounted.subId,
      };
      const prepared = this.#prepare(
        { instance: mounted.instance, region: change.region },
        { planHash: mounted.templateKey.planHash, templateId },
        destination,
        report,
      );
      if (typeof prepared === "string") return prepared;
      if (!prepared || !this.#attach(prepared, destination, report)) {
        return;
      }
    }
    region.selection = { arm };
  }

  #changeList(
    change: Extract<
      Change,
      { kind: "ListInsert" | "ListMove" | "ListRemove" | "Rekey" }
    >,
    report: Report,
  ): Fault | undefined {
    const list = this.#list(change.list);
    if (!list) return "unknown-target";
    if (change.kind === "Rekey") {
      const item = list.items.get(change.from);
      if (!item) return "unknown-target";
      const target = list.items.get(change.to);
      if (item === target) return;
      if (target) return "invalid-change";
      list.items.delete(change.from);
      item.item!.key = change.to;
      list.items.set(change.to, item);
      return;
    }
    if (change.kind === "ListRemove") {
      const item = list.items.get(change.key);
      if (!item) return "unknown-target";
      this.#unmount(item);
      return;
    }

    const before = change.before === undefined
      ? list.anchor
      : list.items.get(change.before)?.first;
    if (!before) return "unknown-target";
    if (change.kind === "ListInsert") {
      const item = this.#instances.get(change.item);
      if (!item) return "unknown-target";
      if (item.list !== list || item.item || list.items.has(change.key)) {
        return "invalid-change";
      }
      const fragment = item.first.parentNode!;
      const nodes = Array.from(fragment.childNodes);
      try {
        before.parentNode!.insertBefore(fragment, before);
      } catch {
        this.#unmount(item, nodes);
        report({
          kind: "invalid-template",
          templateKey: item.templateKey,
          message: "Could not insert list item",
        });
        return;
      }
      list.items.set(change.key, item);
      item.item = { key: change.key, inserted: ++this.#insertions };
      return;
    }
    const item = list.items.get(change.key);
    if (!item) return "unknown-target";
    this.#move(item, before, list.anchor);
  }

  /** Moves a range while retaining focus, IME state, and live selection. */
  #move(item: Mounted, before: DomNode, anchor: DomNode): void {
    const after = item.last.nextSibling!;
    if (before === item.first || before === after) return;
    const parent = before.parentNode!;
    const root = this.#root.getRootNode?.();
    let nodes = range(item);
    // Lifecycle-sensitive custom elements opt into state-preserving moves
    // with `connectedMoveCallback`. See the package README.
    if (!parent.moveBefore) {
      // Rotate the siblings around an edited item to keep it connected.
      const active = root?.activeElement ?? this.#document.activeElement;
      if (
        nodes.some((node) =>
          node.contains(active) || node.contains(this.#composing)
        )
      ) {
        const following: DomNode[] = [];
        let cursor = after;
        while (cursor !== before && cursor !== anchor) {
          following.push(cursor);
          cursor = cursor.nextSibling!;
        }
        if (cursor === before) {
          nodes = following;
          before = item.first;
        } else {
          nodes = siblings(before, item.first);
          before = after;
        }
      }
    }

    const selection = root?.getSelection?.() ?? this.#document.getSelection?.();
    const restore = selection ? preserveSelection(selection, nodes) : undefined;
    for (let index = nodes.length - 1; index >= 0; index--) {
      const node = nodes[index];
      if (node.nextSibling !== before) {
        if (parent.moveBefore) parent.moveBefore(node, before);
        else parent.insertBefore(node, before);
      }
      before = node;
    }
    restore?.();
  }

  #dispatch(
    instance: InstanceRef,
    element: DomElement,
    bindingIndex: number,
    event: Event,
    handleNames: readonly string[],
    payloadNames: readonly string[],
    reviewed: boolean,
    send: RendererOptions["onEvent"],
  ): void {
    if (
      this.#disposed || this.#applying || isClosed(element) ||
      !this.#root.contains(element)
    ) return;
    // A surrounding element can run its own click handler. It cannot
    // collect the part's key strokes or use a click inside as a press.
    const insidePart = this.#options.parts?.crosses(event, element);
    if (insidePart && (event.type !== "click" || reviewed)) return;
    if (event.type === "click") {
      const owns = ownsClick(element, event);
      if (reviewed && (!owns || element.localName === "label")) return;
    }
    // A nested control owns its edits. Ordinary clicks can still activate
    // a button through a child such as an icon.
    if (
      !Object.is(event.target, element) &&
      (event.type.startsWith("cf-") || event.type === "input" ||
        event.type === "change" || event.type === "submit")
    ) return;
    if (event.type === "submit") event.preventDefault();
    if (
      Reflect.get(event, "isComposing") === true ||
      (this.#composing && (EDITING_EVENTS.has(event.type) ||
        ((handleNames.includes("value") || payloadNames.includes("value")) &&
          element.contains(this.#composing))))
    ) {
      if (event.type === "cf-submit") event.preventDefault();
      return;
    }
    if (this.#pendingEdits.repeats(element, event.type)) return;

    const handles = Object.fromEntries(handleNames.map((name) => {
      const result = this.#options.components?.readHandle?.(
        element,
        event,
        name,
      );
      return [
        name,
        result?.handled ? result.value : handleValue(element, event, name),
      ];
    }));
    // The core makes the record for a handler that takes the whole `detail`.
    const names = event.type === "cf-selection-change"
      ? payloadNames.flatMap((name) => name === "detail" ? SELECTION : name)
      : payloadNames;
    const drop = event.type === "cf-drop" &&
      element.localName === "cf-drop-zone" &&
      Object.is(event.target, element) && event instanceof CustomEvent;
    const place = (drop || !element.localName.includes("-")) &&
        names.some((name) => name === "fractionX" || name === "fractionY")
      ? eventPlace(element, event)
      : undefined;
    const payload = Object.fromEntries(names.flatMap((name) => {
      if (place && (name === "fractionX" || name === "fractionY")) {
        return [[name, place[name]] as const];
      }
      const value = payloadValue(
        this.#options.components,
        element,
        event,
        name,
      );
      return value === undefined ? [] : [[name, value] as const];
    }));
    if (
      element.localName === "cf-principal-input" &&
      (event.type !== "cf-change" || !Object.is(event.target, element) ||
        typeof payload.value !== "string" || !parseDid(payload.value))
    ) return;
    // A finder's pick is one reference and nothing else: a principal, or
    // the address the viewer matched or typed.
    // It is read from the event, not from what the handler takes of it: a
    // handler that takes nothing is still called for a pick, and only one.
    if (element.localName === "cf-person-input") {
      const principal = event.type === "cf-pick-principal";
      const picked = payloadValue(
        this.#options.components,
        element,
        event,
        principal ? "value" : "address",
      );
      if (
        typeof picked !== "string" ||
        !(principal ? parseDid(picked) : picked)
      ) return;
    }
    const origin = this.#instance(instance);
    if (!origin) return;
    const gesture: RenderEvent = {
      ...controlName(element),
      subId: origin.subId,
      instance,
      bindingIndex,
      eventType: event.type,
      handles,
      ...(payloadNames.length > 0 ? { payload } : {}),
    };
    this.#pendingEdits.capture(gesture, element);
    this.#sentTexts.capture(gesture, event);
    if (
      reviewed ? takeActivation(event) : !insidePart && event.isTrusted &&
        ["click", "keydown", "keyup", "submit"].includes(event.type)
    ) {
      if (reviewed) this.#presses?.activated();
      const origin = this.#instance(instance);
      if (origin) {
        activations.set(
          gesture,
          () =>
            !this.#disposed && this.#instance(instance) === origin &&
            this.#root.contains(origin.first),
        );
      }
    }
    if (event.type === "click" || event.type === "cf-submit") {
      this.#pendingDisplays.capture(gesture, element);
    }
    this.#pendingSigns.capture(gesture, element, event);
    send?.(gesture);
  }
}

/** Captures the inclusive DOM range of an instance, including nested mounts. */
function range(mounted: Mounted): DomNode[] {
  return siblings(mounted.first, mounted.last.nextSibling);
}

/** Collects siblings up to the exclusive boundary. */
function siblings(start: DomNode, end: DomNode | null): DomNode[] {
  const nodes: DomNode[] = [];
  for (let node = start; node !== end; node = node.nextSibling!) {
    nodes.push(node);
  }
  return nodes;
}

/** Saves boundary points that the DOM can relocate when a node moves. */
function preserveSelection(
  selection: DomSelection,
  nodes: readonly DomNode[],
): () => void {
  const restorers: (() => void)[] = [];
  for (let index = 0; index < selection.rangeCount; index++) {
    const range = selection.getRangeAt(index);
    const { startContainer, startOffset, endContainer, endOffset } = range;
    const restoreStart = nodes.some((node) => node.contains(startContainer));
    const restoreEnd = nodes.some((node) => node.contains(endContainer));
    if (!restoreStart && !restoreEnd) continue;
    const backwards = selection.anchorNode === endContainer &&
      selection.anchorOffset === endOffset &&
      (startContainer !== endContainer || startOffset !== endOffset);
    restorers.push(() => {
      // A component's move callback can replace the current selection.
      if (
        index >= selection.rangeCount || selection.getRangeAt(index) !== range
      ) {
        return;
      }
      const start = restoreStart ? startContainer : range.startContainer;
      const from = restoreStart ? startOffset : range.startOffset;
      const end = restoreEnd ? endContainer : range.endContainer;
      const to = restoreEnd ? endOffset : range.endOffset;
      try {
        const [rangeStart, rangeStartOffset, rangeEnd, rangeEndOffset] =
          pointFollows(start, from, end, to)
            ? [end, to, start, from] as const
            : [start, from, end, to] as const;
        if (
          rangeStart !== range.startContainer ||
          rangeStartOffset !== range.startOffset ||
          rangeEnd !== range.endContainer || rangeEndOffset !== range.endOffset
        ) {
          // Directional selection APIs can replace the selected range.
          range.setStart(rangeStart, rangeStartOffset);
          range.setEnd(rangeEnd, rangeEndOffset);
        }

        if (selection.rangeCount !== 1) return;
        const anchor = backwards ? end : start;
        const anchorOffset = backwards ? to : from;
        const focus = backwards ? start : end;
        const focusOffset = backwards ? from : to;
        if (
          selection.anchorNode === anchor &&
          selection.anchorOffset === anchorOffset &&
          selection.focusNode === focus &&
          selection.focusOffset === focusOffset
        ) {
          return;
        }

        if (selection.setBaseAndExtent) {
          selection.setBaseAndExtent(anchor, anchorOffset, focus, focusOffset);
        } else if (selection.collapse && selection.extend) {
          selection.collapse(anchor, anchorOffset);
          selection.extend(focus, focusOffset);
        }
      } catch {
        // A component's lifecycle callback can also replace the selected text.
      }
    });
  }
  return () => {
    for (const restore of restorers) restore();
  };
}

/** Compares live boundary points, including offsets into ancestor containers. */
function pointFollows(
  node: DomNode,
  offset: number,
  other: DomNode,
  otherOffset: number,
): boolean {
  if (node === other) return offset > otherOffset;
  if (node.contains(other)) {
    let child = other;
    while (child.parentNode !== node) child = child.parentNode!;
    return Array.from(node.childNodes).indexOf(child) < offset;
  }
  if (other.contains(node)) {
    return !pointFollows(other, otherOffset, node, offset);
  }
  const DOCUMENT_POSITION_PRECEDING = 2;
  return (node.compareDocumentPosition(other) & DOCUMENT_POSITION_PRECEDING) !==
    0;
}

/** Runs each teardown even if another host callback throws. */
function runCleanups(cleanups: readonly (() => void)[]): void {
  for (const cleanup of cleanups) {
    try {
      cleanup();
    } catch (error) {
      globalThis.reportError(error);
    }
  }
}

/** The part of an issue that names a refused declaration, when there is one. */
function naming(declaration: string | undefined) {
  return declaration === undefined ? {} : { declaration };
}

/** Reads a declared event argument without consulting other DOM properties. */
function payloadValue(
  components: ComponentBindingRegistry | undefined,
  element: DomElement,
  event: Event,
  name: string,
) {
  if (!element.localName.includes("-")) {
    return enteredValue(element, event, name);
  }
  if (!Object.is(event.target, element) || !(event instanceof CustomEvent)) {
    return;
  }
  // The core wraps a scalar for a handler taking { detail: { value } }.
  const field = name === "detail" ? "value" : name;
  if (!EVENT_DATA.get(element.localName)?.get(event.type)?.includes(field)) {
    return;
  }
  const supplied = components?.readPayload?.(element, event, field);
  if (supplied !== undefined) return scalarEventValue(supplied);
  const detail: unknown = event.detail;
  if (detail !== null && typeof detail === "object") {
    return scalarEventValue(
      Object.getOwnPropertyDescriptor(detail, field)?.value,
    );
  }
}

/** Reads only a native control's own edit. DOM adapters have no HTML classes. */
function enteredValue(element: DomElement, event: Event, name: string) {
  if (
    (event.type !== "input" && event.type !== "change") ||
    !Object.is(event.target, element)
  ) return;
  const tag = element.localName;
  if (tag !== "input" && tag !== "textarea" && tag !== "select") return;
  if (
    typeof HTMLInputElement !== "undefined" &&
    !(element instanceof HTMLInputElement ||
      element instanceof HTMLTextAreaElement ||
      element instanceof HTMLSelectElement)
  ) return;
  if (name === "type") return event.type;
  const type = element.getAttribute("type")?.toLowerCase();
  const checkable = tag === "input" &&
    (type === "checkbox" || type === "radio");
  if (name === (checkable ? "checked" : "value")) {
    return scalarEventValue(Reflect.get(element, name));
  }
}

/** Uses the same native edit boundary for unregistered scalar handles. */
function handleValue(element: DomElement, event: Event, name: string) {
  if (
    name === "key" &&
    ["keydown", "keypress", "cf-keydown", "cf-keypress"].includes(event.type)
  ) {
    return scalarEventValue(Reflect.get(event, name));
  }
  return enteredValue(element, event, name);
}

/** Copies only scalar data into an event argument. */
function scalarEventValue(value: unknown) {
  if (value instanceof Uint8Array) return new Uint8Array(value);
  switch (typeof value) {
    case "string":
    case "boolean":
    case "number":
    case "bigint":
      return value;
  }
}
