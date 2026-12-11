/** TypeScript JSX declarations for compiled-row views. */

import type { JSXElement } from "@commonfabric/api";

type NativeIntrinsic = {
  [Tag in keyof globalThis.JSX.IntrinsicElements]:
    & Omit<globalThis.JSX.IntrinsicElements[Tag], "key">
    & { key?: string | number };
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
    | ((props: never) => object | null);
}

export declare const Fragment: unique symbol;
export declare function jsx(type: unknown, props: unknown): JSX.Element;
export declare const jsxs: typeof jsx;
