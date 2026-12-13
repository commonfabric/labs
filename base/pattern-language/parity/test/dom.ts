/** Reflects inline declarations in the row client's headless DOM, including template clones. */

import { testDom as createDom } from "../../../../runtime/row-client/test/dom.ts";

/** Supplies the renderer with the browser's inline style lookup on each test element. */
export function testDom() {
  const dom = createDom();
  const { document } = dom;
  const reflect = (node: typeof dom.root) => {
    const style = node.style;
    const read = style.getPropertyValue;
    style.getPropertyValue = (key) => {
      const value = read(key);
      if (value) return value;
      const inline = node.getAttribute("style") ?? "";
      for (const declaration of inline.split(";").reverse()) {
        const colon = declaration.indexOf(":");
        if (colon > 0 && declaration.slice(0, colon).trim() === key) {
          return declaration.slice(colon + 1).trim();
        }
      }
      return "";
    };
    const copy = node.copy.bind(node);
    node.copy = () => reflect(copy());
    return node;
  };
  const create = document.createElement.bind(document);
  document.createElement = (name) => reflect(create(name));
  return dom;
}
