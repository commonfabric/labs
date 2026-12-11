import { stringSchema } from "@commonfabric/runner/schemas";
import { isCellHandle } from "@commonfabric/runtime-client";
import { createStringCellController } from "../../core/cell-controller.ts";
import { CFInput, type InputType, registerCFInput } from "./cf-input.ts";

registerCFInput((host, options) => {
  const controller = createStringCellController(host, options);
  return {
    bind(value) {
      controller.bind(
        typeof value === "string" || isCellHandle<string>(value) ? value : "",
        stringSchema,
      );
    },
    getValue: () => controller.getValue(),
    setValue: (value) => controller.setValue(value),
    flush: () => controller.flush(),
    getCell: () => controller.getCell(),
    updateTimingOptions: (timing) => controller.updateTimingOptions(timing),
    onBlur: () => controller.onBlur(),
  };
});

export type { CFInput as CFInputElement } from "./cf-input.ts";
export { INPUT_PATTERNS } from "./cf-input.ts";

export { CFInput };
export type { InputType };
