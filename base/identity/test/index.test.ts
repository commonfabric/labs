import { expect } from "@std/expect";

import * as identity from "@commonfabric/identity";
import { test } from "@commonfabric/test-support/test";
import { isDID } from "../src/did.ts";
import { Identity } from "../src/identity.ts";
import { isPrincipalDID } from "../src/peer.ts";

test("the package root exports the classes and functions of the modules behind it", () => {
  expect(identity.Identity).toBe(Identity);
  expect(identity.isDID).toBe(isDID);
  expect(identity.isPrincipalDID).toBe(isPrincipalDID);
});
