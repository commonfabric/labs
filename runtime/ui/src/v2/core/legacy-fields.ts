/** Supplies the schemas and ordered writes used by the cell renderer. */

import {
  BooleanCellController,
  createCellController,
  StringCellController,
} from "./cell-controller.ts";
import { booleanSchema, stringSchema } from "@commonfabric/runner/schemas";
import type { FieldFactory, FieldValue } from "./field.ts";

/** A text binding reads through the schema used for string edits. */
class TextField extends StringCellController {
  override bind(value: FieldValue<string>) {
    super.bind(value, stringSchema);
  }
}

/** A toggle reads and writes through the same boolean schema. */
class CheckField extends BooleanCellController {
  override bind(value: FieldValue<boolean>) {
    super.bind(value, booleanSchema);
  }
}

/** Creates a schema-bound text field. */
export const textField: FieldFactory<string> = (host, options) =>
  new TextField(host, options);

/** Creates a schema-bound toggle. */
export const checkField: FieldFactory<boolean> = (host, options) =>
  new CheckField(host, options);

/** A selection's schema is carried on the supplied binding. */
export const selectField: FieldFactory<unknown> = createCellController;
