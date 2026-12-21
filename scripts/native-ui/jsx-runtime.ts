/** Authoring vocabulary for the demo. The lowering pass emits records. */
import type { JSX as WebJSX, Verb } from "@commonfabric/pattern-language";

export const targets = {
  "[UI.android]": ["native_android", [
    "android-column",
    "android-title",
    "android-text",
    "android-picker",
    "android-button",
    "android-input",
    "web-view",
  ]],
  "[UI.widget]": ["native_widget", ["widget-stack", "widget-link"]],
  "[UI.gpu]": ["native_gpu", []],
  webPanel: ["webPanel", [
    "web-stack",
    "web-page",
    "web-browser",
    "web-group",
    "web-text",
    "web-heading",
    "web-button",
    "web-input",
    "web-status",
    "web-link",
  ]],
  "[UI.terminal]": ["native_terminal", [
    "tui-stack",
    "tui-split",
    "tui-pane",
    "tui-button",
    "tui-text",
    "tui-input",
  ]],
  "[UI.swiftUI]": ["native_swiftUI", [
    "swift-scroll",
    "swift-picker",
    "swift-vstack",
    "swift-hstack",
    "swift-text",
    "swift-spacer",
    "swift-button",
    "swift-divider",
    "swift-field",
    "web-view",
  ]],
} as const;

export const sceneTags = ["gpu-surface", "gpu-point"] as const;

type Tag =
  | (typeof targets)[keyof typeof targets][1][number]
  | (typeof sceneTags)[number];

interface Props {
  key?: string;
  size?: number;
  style?: string;
  text?: string;
  value?: number;
  children?: JSX.Element | readonly (JSX.Element | readonly JSX.Element[])[];
}

interface Review {
  "data-ui-pattern": string;
  "data-ui-action": string;
  "data-ui-event-integrity": string;
  action?: never;
  onClick: Verb<void>;
  title: string;
  text: string;
  disabled: boolean;
  disclosure: string;
  completed: string;
  min: number;
  max: number;
  key: string;
}

type Control = Props & {
  onClick?: never;
  action?: ((value: number) => void) | ((value: string) => void);
};

export declare namespace JSX {
  type ElementType = keyof IntrinsicElements | WebJSX.ElementType;

  // The demo authors both web and native views. Its JSX nodes must also
  // be valid stored outputs, so their props and children exclude null.
  interface Element {
    readonly type: "vnode";
    readonly name: string;
    readonly props: Record<
      string,
      string | number | boolean | object | undefined
    >;
    readonly children?: (Element | string | number | boolean)[];
  }
  type IntrinsicElements =
    & WebJSX.IntrinsicElements
    & {
      [K in Tag]: K extends "web-view"
        ? { key: "original"; size: number; text: string }
        : K extends `widget-${string}` ? Props
        : K extends `${string}-button` ? Control | Review
        : Control;
    };
}

// These expressions are evaluated by the presentation compiler and host.
export declare function cursor(initial: number): number;
export declare function select(value: number): void;
export declare function windowOf<T, K extends keyof T>(
  items: T[],
  field: K,
  selected: T[K],
  count: number,
): T[];
export declare function bundle(file: string): string;
