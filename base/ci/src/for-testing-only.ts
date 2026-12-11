/**
 * What this package offers only to tests: the fixtures the test-selection
 * tooling's own tests are written against, and a zip builder for the tests
 * of code that reads zips.
 */

export {
  sampleEntry as sampleEntryForTestingOnly,
  sampleManifest as sampleManifestForTestingOnly,
} from "./test-selection/testing.ts";
export { buildZip as buildZipForTestingOnly } from "./zip-testing.ts";
