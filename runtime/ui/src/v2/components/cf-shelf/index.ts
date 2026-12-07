import { CFShelf } from "./cf-shelf.ts";

if (!customElements.get("cf-shelf")) {
  customElements.define("cf-shelf", CFShelf);
}

export type { CFShelf as CFShelfElement, CFShelfDensity } from "./cf-shelf.ts";

export { CFShelf };
