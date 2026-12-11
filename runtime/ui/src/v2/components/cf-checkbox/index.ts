import { booleanSchema } from "@commonfabric/runner/schemas";
import { type CellHandle, isCellHandle } from "@commonfabric/runtime-client";
import { createBooleanCellController } from "../../core/cell-controller.ts";
import { CFCheckbox, configureCFCheckbox } from "./cf-checkbox.ts";

declare module "./checked-handle.ts" {
  interface CheckboxValueSources {
    cell: CellHandle<boolean>;
  }
}

if (!customElements.get("cf-checkbox")) {
  configureCFCheckbox((host, changed) => {
    const controller = createBooleanCellController(host, {
      timing: { strategy: "immediate", delay: 0 },
      onChange: changed,
    });
    return {
      bind(value) {
        if (typeof value !== "boolean" && !isCellHandle<boolean>(value)) {
          throw new TypeError("Expected a boolean or checkbox cell");
        }
        controller.bind(value, booleanSchema);
      },
      isBound: isCellHandle,
      getValue: () => controller.getValue(),
      setValue: (next) => controller.setValue(next),
      toggle: () => controller.toggle(),
      getCell: () => controller.getCell(),
      flush: () => controller.flush(),
    };
  });
  customElements.define("cf-checkbox", CFCheckbox);
}

export type { CFCheckbox as CFCheckboxElement } from "./cf-checkbox.ts";

export { CFCheckbox };
