// Browser bundle entry for the original Common UI input.

export { bindComponentEvent } from "@commonfabric/component-host";
import { CFInput } from "../../../ui/src/v2/components/cf-input/cf-input.ts";

if (!customElements.get("cf-input")) {
  customElements.define("cf-input", CFInput);
}

export { CFInput };
