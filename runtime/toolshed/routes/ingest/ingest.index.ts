import { deploymentSpaceAuthority } from "@/lib/deployment-space-authority.ts";
import { createIngestRouter } from "./ingest.handlers.ts";
import { ingestServiceSpace } from "./service-space.ts";

export default createIngestRouter({
  // Looked up on each request: the server's entry point, which that module
  // imports, loads this module while that one is still loading.
  authority: () => deploymentSpaceAuthority(),
  serviceSpace: ingestServiceSpace,
});
