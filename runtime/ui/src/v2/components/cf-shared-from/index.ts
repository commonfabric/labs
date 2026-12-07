import { CFSharedFrom } from "./cf-shared-from.ts";

if (!customElements.get("cf-shared-from")) {
  customElements.define("cf-shared-from", CFSharedFrom);
}

export type {
  CFSharedFrom as CFSharedFromElement,
  CFSharedFromDensity,
  CFSharedFromState,
} from "./cf-shared-from.ts";

export { CFSharedFrom };
