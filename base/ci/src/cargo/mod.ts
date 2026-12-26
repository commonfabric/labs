/** Suites of Rust tests, and what they are built from and need. */

export { cargoCapability } from "./capability.ts";
export { type CrateReach, crateReach, type Reached } from "./reach.ts";
export { type SourceReads, sourceReads } from "./reads.ts";
export { cargoSuite } from "./suite.ts";
export type {
  CargoBuild,
  CargoPreparation,
  CargoSuiteOptions,
} from "./suite.ts";
export { cargoCrates, cargoTargets, featuresOff } from "./targets.ts";
export type { CargoCrate, CargoTarget, CargoTargetKind } from "./targets.ts";
