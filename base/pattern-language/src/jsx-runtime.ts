/** TypeScript JSX declarations for compiled-row views. */

import type { Profile } from "../guest/contract.ts";
import type { JSXElement } from "@commonfabric/api";

import type {
  Access,
  BlobRef,
  InstanceRef,
  Presence,
  Principal,
  RowRef,
  Text,
  TextRange,
  Verb,
  Wish,
} from "./authoring.ts";

type ViewChild<Native> =
  | Native
  | InstanceRef<object>
  | Wish<unknown, "space" | "home", string>
  | readonly ViewChild<Native>[];

type NativeProps<Props> =
  & Omit<Props, "key" | "children" | "style">
  & {
    key?: string | number;
    discloses?: readonly unknown[];
    style?: string | Record<string, string | number>;
  }
  & ("children" extends keyof Props
    ? { children?: ViewChild<Props["children"]> }
    : unknown);

type NativeIntrinsic = {
  [Tag in keyof globalThis.JSX.IntrinsicElements]: Tag extends keyof SentEvents
    ?
      & Sending<
        NativeProps<globalThis.JSX.IntrinsicElements[Tag]>,
        SentEvents[Tag]
      >
      & PointerEvents<Tag>
    :
      & Omit<
        NativeProps<globalThis.JSX.IntrinsicElements[Tag]>,
        keyof PointerEvents<Tag>
      >
      & PointerEvents<Tag>;
};

/**
 * Where the person pointed, in the element that has the handler. A press with
 * the keyboard or by a screen reader has no place, and sends none of these.
 */
type SentPlace = {
  /** From 0 at the left edge of the element to 1 at the right one. */
  fractionX?: number;

  /** From 0 at the top edge of the element to 1 at the bottom one. */
  fractionY?: number;
};

/** The pointer events of a native element. A component has its own events. */
type PointerEvents<Tag> = Tag extends `${string}-${string}` ? unknown : {
  onClick?: ControlEvent<SentPlace>;
  onPointerDown?: ControlEvent<SentPlace>;
  onPointerUp?: ControlEvent<SentPlace>;
  onPointerMove?: ControlEvent<SentPlace> | Presence<SentPlace>;
};

/** Replaces the event attributes that send data to the pattern. */
type Sending<Props, Events> =
  & Omit<Props, keyof Events>
  & { [Name in keyof Events]?: ControlEvent<Events[Name]> };

/** What a text control sends. Both spellings hold the same text. */
type SentText = { value: string; detail: { value: string } };

/** What a native text field or choice sends. */
type SentValue = { value: string; type: string };

/**
 * The row of the `cf-drag-source` that a person dropped. The compiler lets it
 * go only into a handler's field for a row.
 */
type SentRow = {
  // deno-lint-ignore no-explicit-any
  sourceCell: any;
};

/** What a component sends when the person presses a key in it. */
type SentKey = {
  key: string;
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
};

/**
 * What controls send with their events, where nothing below declares it. The
 * compiler's table is `sent_data` in `runtime/core/compiler/src/types/jsx.rs`.
 */
type SentEvents = {
  select: { onInput: SentValue; onChange: SentValue };
  "cf-input": {
    "oncf-input": SentText;
    "oncf-change": SentText;
    "oncf-submit": SentText;
    "oncf-keydown": SentKey;
  };
  "cf-textarea": SentEvents["cf-input"];
  "cf-select": { "oncf-change": SentText; onChange: SentText };
  "cf-tabs": { "oncf-change": SentText };
  "cf-image-input": { "oncf-change": SentText };
  "cf-checkbox": { "oncf-change": { checked: boolean } };
  "cf-drop-zone": { "oncf-drop": SentRow & SentPlace & { detail: SentRow } };
  "cf-markdown": {
    "oncf-checkbox-change": { checked: boolean; index: number };
  };
  "cf-message-input": { "oncf-send": { message: string } };
  "cf-code-editor": { "oncf-change": Selection };
};

/** The selected range of a shared text, in one version of it. */
type Selection = {
  from: number;
  to: number;
  version: number;
  hasUnconfirmedBefore: boolean;
};

/** Presentation attributes shared by the elements of a drawing. */
type ShapeProps = NativeProps<{
  class?: string;
  role?: "img" | "none" | "presentation";
  "aria-hidden"?: boolean | "true" | "false";
  "aria-label"?: string;
  fill?: string;
  stroke?: string;
  strokeWidth?: string | number;
  strokeLinecap?: "butt" | "round" | "square";
  strokeLinejoin?: "miter" | "round" | "bevel";
  opacity?: string | number;
  fillOpacity?: string | number;
  "fill-opacity"?: string | number;
  strokeOpacity?: string | number;
  "stroke-opacity"?: string | number;
  transform?: string;
}>;

/**
 * A bound handler that reads no more than `Event`. It has the properties of a
 * `Verb` without its call signature. So a control that accepts one can still
 * say what an inline arrow's parameter is.
 */
type BoundReading<Event> = Omit<Verb<Event>, never>;

/**
 * A control's event handler: one that reads data the control sends, or one
 * that reads none of it. Only the first has a call signature with a parameter,
 * which gives the parameter of an inline arrow its type.
 */
type ControlEvent<Data> =
  | ((event: Data) => void)
  | (() => void)
  | BoundReading<undefined>;

// The native declaration includes an open string alternative. Only its
// literal names tell us whether the control sends a value or a check mark.
type InputType = Extract<NativeIntrinsic["input"]["type"], Lowercase<string>>;
type Checkable = "checkbox" | "radio";
type ValueInput = Exclude<InputType, Checkable>;
type IgnoreCase<T extends string> = T extends `${infer First}${infer Rest}`
  ? `${First | Uppercase<First>}${IgnoreCase<Rest>}`
  : "";
type InputEvents<Data, Published> = {
  onInput?: ControlEvent<Data> | Published;
  onChange?: ControlEvent<Data> | Published;
};
type InputBinding =
  | (
    & {
      type?: ValueInput | Uppercase<ValueInput> | Capitalize<ValueInput>;
    }
    & InputEvents<SentValue, Presence<string> | Presence<{ value: string }>>
  )
  | (
    & { type: IgnoreCase<Checkable> }
    & InputEvents<
      { checked: boolean; type: string },
      Presence<{ checked: boolean }>
    >
  )
  | {
    // A type that the pattern computes. Its events carry only their name.
    type?: string;
    onInput?: NamedEvent;
    onChange?: NamedEvent;
  };
type NamedEvent =
  | (() => void)
  | BoundReading<{ type: string }>
  | BoundReading<undefined>
  | Presence<{ type: string; value?: never; checked?: never }>;

/** A map location in degrees. */
type MapPosition = { lat: number; lng: number };

/** The visible center and zoom after a person moves the map. */
type MapView = MapPosition & { zoom: number };

/** A selectable pin with an optional plain text label. */
type MapMarker = { position: MapPosition; title?: string };

/** Coordinates accept either unitless values or lengths with explicit units. */
type Dimensions<Key extends string> = Partial<Record<Key, string | number>>;

/** Groups may nest other shapes, also under a condition. */
type GroupProps = ShapeProps & {
  children?: ViewChild<JSXElement | false | null | undefined>;
};

export declare namespace JSX {
  type Element = JSXElement;
  interface IntrinsicElements extends
    Omit<
      NativeIntrinsic,
      | "input"
      | "cf-access"
      | "cf-iframe"
      | "cf-chip"
      | "cf-code-editor"
      | "cf-collapsible"
      | "cf-file"
      | "cf-heading"
      | "cf-hover-reveal"
      | "cf-keybind"
      | "cf-list-item"
      | "cf-progress"
      | "cf-profile-badge"
      | "cf-map"
      | "cf-resizable-handle"
      | "cf-resizable-panel"
      | "cf-resizable-panel-group"
      | "cf-separator"
      | "cf-submit-input"
      | "cf-text"
      | "cf-vscroll"
      | "img"
      | "audio"
      | "video"
      | "a"
      | "form"
      | "textarea"
      | "time"
      | "svg"
      | "g"
      | "path"
      | "circle"
      | "rect"
      | "line"
    > {
    input:
      & Omit<NativeIntrinsic["input"], "type" | "onInput" | "onChange">
      & InputBinding;
    "cf-tones": { notes: string };
    "cf-file": {
      name?: string;
      src?: BlobRef;
      "oncf-files"?: (
        event: { files: { file: BlobRef; name: string }[] },
      ) => void;
    };
    img: Omit<NativeIntrinsic["img"], "src"> & { src: BlobRef };
    audio: Omit<NativeIntrinsic["audio"], "src"> & { src: BlobRef };
    video: Omit<NativeIntrinsic["video"], "src"> & { src: BlobRef };
    "cf-space-act": {
      act: "create" | "grant" | "revoke" | "leave" | "delete";
      verb: string;
      space?: string;
      subject?: Principal | "everyone";
      role?: string;
      root?: string;
      bindings?: readonly { id: number; value: string | number | boolean }[];
      subjects?: readonly { role: string; subject: Principal | "everyone" }[];
    };
    "cf-access": { value: Access };
    "cf-principal": { value: Principal };
    // A face of a person the pattern names and does not hold. The viewer's
    // host says who that is, and the answer stays inside the face.
    "cf-profile-badge": NativeIntrinsic["cf-profile-badge"] & {
      person?: { principal: Principal } | { address: string };
    };
    "cf-principal-input": {
      "oncf-change"?: (event: { value: Principal }) => void;
    };
    /**
     * Shares a session value with a parameter of the page's URL. The pattern
     * at the root of the page controls the URL. The element does nothing
     * elsewhere.
     */
    "cf-url-param": {
      name: string;
      value: string;
      "oncf-change": (event: { detail: { value: string } }) => void;
    };
    // A finder for one person among the viewer's people. The pattern hears
    // only a pick, as one reference: an address, or a principal. The typed
    // text and the candidates stay with the viewer's host.
    "cf-person-input": {
      placeholder?: string;
      allowAddress?: boolean;
      includeSelf?: boolean;
      excludeAddresses?: readonly { address: string }[];
      excludePrincipals?: readonly { principal: Principal }[];
      "oncf-pick-address"?: (event: { address: string }) => void;
      "oncf-pick-principal"?: (event: { value: Principal }) => void;
    };
    // A group of people, drawn as a row of faces by the viewer's host. Its
    // people are references, in one list of each kind.
    "cf-people": {
      addresses?: readonly { address: string }[];
      principals?: readonly { principal: Principal }[];
      max?: number;
    };
    // The display controls below take plain values. A view binding already
    // follows its source, so none of them accepts a cell.
    "cf-text":
      & Omit<
        NativeIntrinsic["cf-text"],
        "variant" | "tone" | "block" | "truncate"
      >
      & {
        variant?:
          | "caption"
          | "body-compact"
          | "body"
          | "body-large"
          | "heading-sm"
          | "heading-md"
          | "heading-lg";
        tone?:
          | "default"
          | "muted"
          | "tertiary"
          | "disabled"
          | "primary"
          | "success"
          | "warning"
          | "error";
        block?: boolean;
        truncate?: boolean;
      };
    "cf-heading":
      & Omit<NativeIntrinsic["cf-heading"], "level" | "noMargin">
      & { level?: number; noMargin?: boolean };
    "cf-separator":
      & Omit<NativeIntrinsic["cf-separator"], "orientation" | "decorative">
      & { orientation?: "horizontal" | "vertical"; decorative?: boolean };
    "cf-progress":
      & Omit<NativeIntrinsic["cf-progress"], "value" | "max" | "indeterminate">
      & { value?: number; max?: number; indeterminate?: boolean };
    "cf-hover-reveal":
      & Omit<NativeIntrinsic["cf-hover-reveal"], "revealed">
      & { revealed?: boolean };
    "cf-chip":
      & Omit<
        NativeIntrinsic["cf-chip"],
        | "label"
        | "color"
        | "variant"
        | "size"
        | "removable"
        | "interactive"
        | "oncf-remove"
        | "oncf-click"
      >
      & {
        label?: string;
        color?: "neutral" | "primary" | "accent" | "danger";
        size?: "xs" | "sm" | "md" | "lg" | "xl";
        removable?: boolean;
        interactive?: boolean;
        "oncf-remove"?: ControlEvent<Record<string, never>>;
        "oncf-click"?: ControlEvent<Record<string, never>>;
      };
    "cf-list-item":
      & Omit<
        NativeIntrinsic["cf-list-item"],
        "label" | "description" | "expandable" | "expanded" | "disabled"
      >
      & {
        label?: string;
        description?: string;
        expandable?: boolean;
        expanded?: boolean;
        disabled?: boolean;
        "oncf-click"?: ControlEvent<Record<string, never>>;
        "oncf-expand"?: ControlEvent<{ expanded: boolean }>;
      };
    "cf-keybind":
      & Omit<
        NativeIntrinsic["cf-keybind"],
        | "key"
        | "name"
        | "code"
        | "ctrl"
        | "meta"
        | "alt"
        | "shift"
        | "ignoreEditable"
        | "preventDefault"
        | "stopPropagation"
        | "allowRepeat"
        | "oncf-keybind"
      >
      & {
        name?: string;
        code?: string;
        ctrl?: boolean;
        meta?: boolean;
        alt?: boolean;
        shift?: boolean;
        ignoreEditable?: boolean;
        preventDefault?: boolean;
        stopPropagation?: boolean;
        allowRepeat?: boolean;
        "oncf-keybind"?: ControlEvent<{
          code: string;
          key: string;
          alt: boolean;
          ctrl: boolean;
          meta: boolean;
          shift: boolean;
          repeat: boolean;
        }>;
      };
    "cf-map":
      & NativeProps<
        { class?: string; className?: string; title?: string; id?: string }
      >
      & {
        markers?: readonly MapMarker[];
        center?: MapPosition;
        zoom?: number;
        selection?: number;
        fitToBounds?: boolean;
        interactive?: boolean;
        "oncf-marker-click"?: ControlEvent<{ index: number }>;
        "oncf-click"?: ControlEvent<MapPosition>;
        "oncf-bounds-change"?: ControlEvent<MapView>;
      };
    "cf-collapsible":
      & Omit<
        NativeIntrinsic["cf-collapsible"],
        "open" | "disabled" | "oncf-toggle"
      >
      & {
        open?: boolean;
        disabled?: boolean;
        "oncf-toggle"?: ControlEvent<{ open: boolean }>;
      };
    "cf-vscroll":
      & Omit<
        NativeIntrinsic["cf-vscroll"],
        "flex" | "showScrollbar" | "fadeEdges" | "snapToBottom" | "oncf-scroll"
      >
      & {
        flex?: boolean;
        showScrollbar?: boolean;
        fadeEdges?: boolean;
        snapToBottom?: boolean;
        "oncf-scroll"?: ControlEvent<{
          scrollTop: number;
          scrollHeight: number;
          clientHeight: number;
        }>;
      };
    "cf-resizable-panel-group":
      & Omit<
        NativeIntrinsic["cf-resizable-panel-group"],
        "direction" | "stackBelow" | "oncf-resize"
      >
      & { direction?: "horizontal" | "vertical"; stackBelow?: number };
    "cf-resizable-panel":
      & Omit<
        NativeIntrinsic["cf-resizable-panel"],
        | "minSize"
        | "defaultSize"
        | "maxSize"
        | "collapsible"
        | "hideWhenStacked"
      >
      & {
        minSize?: number;
        defaultSize?: number;
        maxSize?: number;
        collapsible?: boolean;
        hideWhenStacked?: boolean;
      };
    "cf-resizable-handle":
      & Omit<NativeIntrinsic["cf-resizable-handle"], "withHandle">
      & { withHandle?: boolean };
    "cf-code-editor":
      & Omit<
        NativeIntrinsic["cf-code-editor"],
        "$value" | "highlights" | "oncf-selection-change"
      >
      & {
        $value?: Text;
        "oncf-selection-change"?: (event: { detail: Selection }) => void;
        profiles?: readonly Profile[];
        highlights?: readonly { range: TextRange; active: boolean }[];
      };
    a:
      & Omit<
        NativeIntrinsic["a"],
        "href" | "rel" | "target" | "download" | "ping"
      >
      & {
        href?: string | InstanceRef<object> | RowRef | undefined;
      };
    time: NativeIntrinsic["time"] & { datetime?: string };
    svg: GroupProps & Dimensions<"width" | "height"> & {
      viewBox?: string;
      preserveAspectRatio?: string;
      xmlns?: string;
    };
    g: GroupProps;
    path: ShapeProps & { d?: string };
    circle: ShapeProps & Dimensions<"cx" | "cy" | "r">;
    rect: ShapeProps & Dimensions<"x" | "y" | "width" | "height" | "rx" | "ry">;
    line: ShapeProps & Dimensions<"x1" | "y1" | "x2" | "y2">;
    ellipse: ShapeProps & Dimensions<"cx" | "cy" | "rx" | "ry">;
    polyline: ShapeProps & { points?: string };
    polygon: ShapeProps & { points?: string };
    "cf-submit-input": NativeIntrinsic["cf-submit-input"] & {
      onSubmit?: (event: {
        text: string;
        value: string;
        detail: { value: string };
      }) => void;
    };
    form: Omit<NativeIntrinsic["form"], "action"> & { onSubmit?: () => void };
    textarea:
      & Omit<NativeIntrinsic["textarea"], "onInput" | "onChange">
      & InputEvents<SentValue, Presence<string> | Presence<{ value: string }>>;
  }
  type ElementType =
    | keyof IntrinsicElements
    | ((props: never) => Element | InstanceRef<object> | null);
}

export declare const Fragment: unique symbol;
export declare function jsx(type: unknown, props: unknown): JSX.Element;
export declare const jsxs: typeof jsx;
