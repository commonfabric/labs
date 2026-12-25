/** Measures the start of both pages once, as their tests do. */
import { measure } from "./screen.ts";

for (const page of ["Lunch Poll", "Topics"] as const) {
  await measure(page, false).catch(console.error);
}
