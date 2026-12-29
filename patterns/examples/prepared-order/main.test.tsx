/** Only a press on the prepared order confirms it. */
import { button, test } from "@commonfabric/pattern-language/test";
import Order from "./main.tsx";

export const confirm = test("A press places the displayed order", (t) => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const order = Order({});
  return [
    ada.sends(order.prepare, { title: "   " }),
    ada.sees(order.title, ""),
    ada.sees(order.done, false),
    ada.sends(order.prepare, { title: " 2 rye loaves " }),
    ada.sees(order.title, "2 rye loaves"),
    ada.sees(order.done, false),
    ben.sees(order.title, ""),
    ada.presses(button("Order 2 rye loaves", order)),
    ada.sees(order.done, true),
  ];
});
