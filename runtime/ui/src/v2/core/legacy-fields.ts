/** Supplies the schemas and ordered writes used by the cell renderer. */

import { booleanSchema, stringSchema } from "@commonfabric/runner/schemas";
import {
  createBooleanCellController,
  createCellController,
  createStringCellController,
} from "./cell-controller.ts";
import type { FieldFactory } from "./field.ts";

/** Adapts the text controller to the field contract. */
export const textField: FieldFactory<string> = (host, options) => {
  const field = createStringCellController(host, options);
  const bind = field.bind.bind(field);
  field.bind = (value) => bind(value, stringSchema);
  return field;
};

/** Keeps toggles in the cell's update order. */
export const checkField: FieldFactory<boolean> = (host, options) => {
  const field = createBooleanCellController(host, options);
  const bind = field.bind.bind(field);
  field.bind = (value) => bind(value, booleanSchema);
  return field;
};

/** A selection's schema is carried on the supplied binding. */
export const selectField: FieldFactory<unknown> = createCellController;
