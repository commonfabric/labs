/** Measures one start of the Lunch Poll page, as its test does. */
import { measure } from "./screen.ts";

await measure("Lunch Poll", false).catch(console.error);
