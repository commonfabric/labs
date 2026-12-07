import { runtime } from "@/index.ts";
import { deploymentSpaceAuthority } from "@/lib/deployment-space-authority.ts";
import { createWebhooksRouter } from "./webhooks.handlers.ts";

export default createWebhooksRouter({
  runtime: () => runtime,
  // Looked up on each request: the server's entry point, which that module
  // imports, loads this module while that one is still loading.
  authority: () => deploymentSpaceAuthority(),
});
