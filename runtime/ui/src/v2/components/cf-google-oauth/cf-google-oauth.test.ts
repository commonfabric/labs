// First, so that the document it installs is there when Lit loads.
import { mount } from "../../test-utils/dom.ts";

import { expect } from "@std/expect";
import type { RuntimeClient } from "@commonfabric/runtime-client";

import { createMockCellHandle } from "../../test-utils/mock-cell-handle.ts";
import { type AuthData, CFGoogleOAuth } from "./index.ts";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

/** A mounted component whose auth cell holds `auth`, sending through `runtime`. */
function googleOAuth(
  auth: AuthData,
  runtime?: RuntimeClient,
): Promise<CFGoogleOAuth> {
  const element = new CFGoogleOAuth();
  element.auth = createMockCellHandle(auth);
  element.scopes = ["email"];
  element.runtime = runtime;
  return mount(element);
}

/** The component's one button. */
function button(element: CFGoogleOAuth): HTMLButtonElement {
  return element.shadowRoot!.querySelector("button")!;
}

describe("CFGoogleOAuth", () => {
  afterEach(() => {
    document.body.replaceChildren();
  });

  it("renders a button in Google's color that offers to authenticate with Google", async () => {
    const element = await googleOAuth({});

    expect(button(element).textContent!.trim()).toBe(
      "Authenticate with Google",
    );
    expect(button(element).getAttribute("style")).toContain("#4285f4");
  });

  it("reads the access token from the `token` field, not `accessToken`", async () => {
    const signedIn = await googleOAuth({ token: "ya29.token" });
    const elsewhere = await googleOAuth({ accessToken: "ya29.token" });

    expect(button(signedIn).textContent!.trim()).toBe("Logout");
    expect(button(elsewhere).textContent!.trim()).toBe(
      "Authenticate with Google",
    );
  });

  it("starts the flow at Google's login endpoint when clicked", async () => {
    const { promise: sent, resolve } = Promise.withResolvers<
      { path: string; method?: string; body: string }
    >();
    // The response never arrives, so the flow stops at the request.
    const runtime = {
      async fetchToolshed(
        path: string,
        options: { method?: string; content?: Blob } = {},
      ) {
        resolve({
          path,
          method: options.method,
          body: await options.content?.text() ?? "",
        });
        return await new Promise<Response>(() => {});
      },
    } as unknown as RuntimeClient;
    const element = await googleOAuth({}, runtime);

    button(element).click();

    const { path, method, body } = await sent;
    expect([path, method]).toEqual([
      "/api/integrations/google-oauth/login",
      "POST",
    ]);
    expect(JSON.parse(body).scopes).toEqual(["email"]);
  });
});
