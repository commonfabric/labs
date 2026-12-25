const root = Deno.cwd();
const out = Deno.args[0]!;
const t = (unit: string, pkg: string, kind: string, name: string) => ({ unit: `runtime/core/${unit}`, package: pkg, kind, name, harness: true });
const targets = [
  t("compiler/tests/cli.rs", "commonfabric-core-compiler", "test", "cli"),
  t("server/tests/compile.rs", "commonfabric-core-server", "test", "compile"),
  t("exec/tests/follow_upgrade.rs", "commonfabric-core-exec", "test", "follow_upgrade"),
  t("workloads/tests/production.rs", "commonfabric-core-workloads", "test", "production"),
];
await Deno.mkdir(out, { recursive: true });
await Deno.writeTextFile(`${out}/plan.json`, JSON.stringify({
  root, workspace: `${root}/runtime/core`, cargoArgs: ["--locked"], features: [], env: {}, builds: [], prepares: [], ignored: "skip",
  targets, coverage: [{ directory: `${out}/cov`, units: ["runtime/core/compiler/tests/cli.rs"] }], jobs: 2,
}));
