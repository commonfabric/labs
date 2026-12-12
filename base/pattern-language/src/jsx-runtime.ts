/** TypeScript JSX declarations for compiled-row views. */

import type { JSXElement } from "@commonfabric/api";

import type { InstanceRef } from "./authoring.ts";

type ViewChild<Native> =
  | Native
  | InstanceRef<object>
  | readonly ViewChild<Native>[];

type NativeProps<Props> =
  & Omit<Props, "key" | "children">
  & { key?: string | number }
  & ("children" extends keyof Props
    ? { children?: ViewChild<Props["children"]> }
    : unknown);

type NativeIntrinsic = {
  [Tag in keyof globalThis.JSX.IntrinsicElements]: NativeProps<
    globalThis.JSX.IntrinsicElements[Tag]
  >;
};

export declare namespace JSX {
  type Element = JSXElement;
  interface IntrinsicElements
    extends Omit<NativeIntrinsic, "form" | "textarea"> {
    form: NativeIntrinsic["form"] & { onSubmit?: () => void };
    textarea: NativeIntrinsic["textarea"] & {
      onInput?: (event: Event) => void;
    };
  }
  type ElementType =
    | keyof IntrinsicElements
    | ((props: never) => Element | InstanceRef<object> | null);
}

export declare const Fragment: unique symbol;
export declare function jsx(type: unknown, props: unknown): JSX.Element;
export declare const jsxs: typeof jsx;
