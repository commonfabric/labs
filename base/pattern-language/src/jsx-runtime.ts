/** TypeScript JSX declarations for compiled-row views. */

import type { JSXElement } from "@commonfabric/api";

export declare namespace JSX {
  type Element = JSXElement;
  interface IntrinsicElements extends globalThis.JSX.IntrinsicElements {}
  type ElementType =
    | keyof IntrinsicElements
    | ((props: never) => object | null);
}

export declare const Fragment: unique symbol;
export declare function jsx(type: unknown, props: unknown): JSX.Element;
export declare const jsxs: typeof jsx;
