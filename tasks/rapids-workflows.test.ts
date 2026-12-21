/**
 * Executes workflow shell steps with local command doubles and checks the
 * trust boundaries around the cross-repository Rapids deployment protocol.
 */

import { expect } from "@std/expect";
import { parse } from "@std/yaml";

import { z } from "zod";

import { describe, it } from "@commonfabric/test-support/test";

const stepSchema = z.object({
  id: z.string().optional(),
  uses: z.string().optional(),
  run: z.string().optional(),
  shell: z.string().optional(),
  if: z.string().optional(),
  "continue-on-error": z.unknown().optional(),
  "working-directory": z.string().optional(),
  env: z.record(z.string(), z.string()).default({}),
  with: z.record(z.string(), z.unknown()).default({}),
});

const jobSchema = z.object({
  if: z.string().optional(),
  needs: z.union([z.string(), z.array(z.string())]).optional(),
  environment: z.string().optional(),
  "timeout-minutes": z.number().optional(),
  permissions: z.record(z.string(), z.string()).optional(),
  env: z.record(z.string(), z.string()).default({}),
  steps: z.array(stepSchema),
});

const workflowSchema = z.object({
  name: z.string(),
  "run-name": z.string().optional(),
  on: z.record(z.string(), z.unknown()),
  permissions: z.record(z.string(), z.string()).optional(),
  concurrency: z.unknown().optional(),
  jobs: z.record(z.string(), jobSchema),
});

/** Fields of a workflow step that these protocol checks consume. */
type Step = z.infer<typeof stepSchema>;

/** Reads the committed workflow and validates the fields these tests consume. */
async function workflow(name: string) {
  return workflowSchema.parse(parse(
    await Deno.readTextFile(
      new URL(`../.github/workflows/${name}`, import.meta.url),
    ),
  ));
}

/** Returns the single step satisfying a protocol role, failing if ambiguous. */
function oneStep(steps: Step[], matches: (step: Step) => boolean): Step {
  const found = steps.filter(matches);
  expect(found).toHaveLength(1);
  return found[0]!;
}

/** Runs the workflow's own shell with command doubles, recording their calls. */
async function runStep(
  step: Step,
  env: Record<string, string>,
  commands: Record<string, string>,
) {
  const dir = await Deno.makeTempDir({ prefix: "rapids-workflow-" });
  try {
    for (const [name, body] of Object.entries(commands)) {
      await Deno.writeTextFile(`${dir}/${name}`, `#!/bin/bash\n${body}\n`, {
        mode: 0o755,
      });
    }
    const run = z.string().parse(step.run);
    expect(step.shell).toBeUndefined();
    // Values must enter the shell through its environment, not source expansion.
    expect(run).not.toContain("${{");
    await Deno.writeTextFile(`${dir}/calls`, "");
    const result = await new Deno.Command("bash", {
      args: ["-e", "-c", run],
      cwd: dir,
      env: {
        PATH: `${dir}:${Deno.env.get("PATH")}`,
        CALLS: `${dir}/calls`,
        RUNNER_TEMP: dir,
        ...env,
      },
    }).output();
    return {
      code: result.code,
      calls: (await Deno.readTextFile(`${dir}/calls`)).trim(),
      stdout: new TextDecoder().decode(result.stdout),
      stderr: new TextDecoder().decode(result.stderr),
    };
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/**
 * Runs a step that calls the bastion with an `ssh` double, which answers with
 * a receipt, and returns the script the bastion's shell would read. The step
 * fails when the call does.
 */
async function bastionCall(step: Step, env: Record<string, string>) {
  const ssh = [
    'printf "%s\\n" "$*" > "$CALLS"',
    'cat >> "$CALLS"',
    'printf "noise\\nRAPIDS_RECEIPT:proof\\n"',
    'exit "$SSH_EXIT"',
  ].join("\n");
  const run = (SSH_EXIT: string) =>
    runStep(step, { ...env, SSH_EXIT, GITHUB_OUTPUT: "/dev/stdout" }, { ssh });
  expect((await run("255")).code).not.toBe(0);
  const result = await run("0");
  expect(result.code).toBe(0);
  const [command, ...script] = result.calls.split("\n");
  expect(command).toMatch(/^-F \S+\/bastion\/config bastion bash -s$/);
  return { script: script.join("\n"), stdout: result.stdout };
}

/**
 * Runs the script a step sends the bastion's shell, with a double in place of
 * the wrapper, where each variable `sent` names holds another value. Returns
 * the wrapper's arguments followed by the values it saw for those variables.
 */
async function wrapperCall(
  script: string,
  wrapper: string,
  sent: Record<string, string>,
) {
  expect(script.split(wrapper)).toHaveLength(2);
  const names = Object.keys(sent);
  const result = await runStep(
    { run: script.replace(wrapper, "wrapper"), env: {}, with: {} },
    Object.fromEntries(names.map((name) => [name, "unsent"])),
    {
      wrapper: `printf "%s\\n" "$@" ${
        names.map((name) => `"$${name}"`).join(" ")
      } > "$CALLS"`,
    },
  );
  expect(result.code).toBe(0);
  return result.calls.split("\n");
}

const infraSha = "1234567890abcdef1234567890abcdef12345678";
const readerToken = "${{ steps.reader.outputs.token }}";

describe("rapids-workflows", () => {
  it("validates an exact main commit before environment approval", async () => {
    const production = await workflow("deploy-production.yml");
    expect(production.name).toBe("Manual Production Deployment");
    expect(production.permissions).toEqual({ contents: "read" });
    expect(production.concurrency).toEqual({
      group: "estuary-production-deployment",
      "cancel-in-progress": false,
    });
    const validate = production.jobs.validate;
    const deploy = production.jobs["deploy-estuary"];
    expect(deploy.needs).toBe("validate");
    expect(deploy.environment).toBe("estuary");
    const deployment = oneStep(
      deploy.steps,
      (step) => step.id === "deployment",
    );
    expect(deployment.if).toBe("${{ !inputs.verify_only }}");
    const deno = oneStep(
      deploy.steps,
      (step) => step.uses === "./.github/actions/deno-setup",
    );
    expect(deno.if).toBe("${{ !inputs.verify_only }}");
    const guard = oneStep(validate.steps, (step) => step.id === "resolve");
    const check = (env: Record<string, string>) =>
      runStep(guard, {
        DEPLOY_SHA: infraSha,
        WORKFLOW_REF: "refs/heads/main",
        GITHUB_REPOSITORY: "commonfabric/labs",
        GITHUB_OUTPUT: "/dev/stdout",
        ...env,
      }, { gh: 'printf "%s\\n" "$@" > "$CALLS"\nprintf "%s\\n" "$STATUS"' });
    for (
      const STATUS of ["ahead", "identical", "behind", "diverged", "", "null"]
    ) {
      const result = await check({ STATUS });
      expect(result.code === 0).toBe(["ahead", "identical"].includes(STATUS));
      expect(result.calls).toContain(`compare/${infraSha}...main`);
    }
    for (
      const env of [
        ...["refs/heads/feature", "refs/pull/1/merge", ""].map((
          WORKFLOW_REF,
        ) => ({ WORKFLOW_REF })),
        ...[
          "",
          "main",
          infraSha.slice(1),
          infraSha.toUpperCase(),
          `${infraSha}\n`,
          "$(exit 0)",
        ].map((DEPLOY_SHA) => ({ DEPLOY_SHA })),
      ]
    ) {
      const result = await check({ ...env, STATUS: "ahead" });
      expect(result.code).not.toBe(0);
      expect(result.calls).toBe("");
    }
    expect(
      (await runStep(guard, {
        DEPLOY_SHA: infraSha,
        WORKFLOW_REF: "refs/heads/main",
        GITHUB_REPOSITORY: "commonfabric/labs",
      }, { gh: "exit 42" })).code,
    ).not.toBe(0);
  });

  it("collects the workers of the host's recorded Toolshed layout and HTTPS and uploads only a complete bound Estuary receipt", async () => {
    const { steps } =
      (await workflow("deploy-production.yml")).jobs["deploy-estuary"];
    const remote = oneStep(steps, (step) => step.id === "evidence");
    expect(remote.env).toEqual({
      DEPLOY_SHA: "${{ steps.resolve.outputs.sha }}",
    });
    const script = z.string().parse(remote.run);
    // The step hands the SHA to the bastion's shell, which hands it to
    // Estuary's Python, and keeps the bastion's standard output as `stdout`.
    // The double for the bastion runs the remote command as sshd does: its
    // words joined with spaces and parsed again by a shell.
    const relayed = await runStep(remote, {
      DEPLOY_SHA: infraSha,
      GITHUB_OUTPUT: "/dev/stdout",
    }, {
      ssh: [
        'if [ "$3" = bastion ]; then shift 3; exec bash -c "$*"; fi',
        'printf "%s\\n" "$*" >> "$CALLS"',
        "cat > /dev/null",
        'echo "ESTUARY_RECEIPT:proof"',
        'exit "${ESTUARY_EXIT:-0}"',
      ].join("\n"),
    });
    expect(relayed.code).toBe(0);
    expect(relayed.calls).toBe(
      "-o BatchMode=yes " +
        `deploy@estuary.saga-castor.ts.net python3 - ${infraSha}`,
    );
    expect(relayed.stdout).toMatch(
      /^ESTUARY_RECEIPT:proof\nstdout<<([0-9a-f]{32})\nESTUARY_RECEIPT:proof\n\1\n$/,
    );
    expect(
      (await runStep(remote, {
        DEPLOY_SHA: infraSha,
        GITHUB_OUTPUT: "/dev/stdout",
        ESTUARY_EXIT: "1",
      }, {
        ssh:
          'if [ "$3" = bastion ]; then shift 3; exec bash -c "$*"; fi\nexit "$ESTUARY_EXIT"',
      })).code,
    ).not.toBe(0);
    const python = script.split("<<'PY'\n")[1].split("\nPY")[0];
    // The script reads the marker infra writes on the host; `undefined` stands
    // for a host that has none.
    const collect = (fault: string, marker?: string) =>
      runStep(
        {
          ...remote,
          run: `python3 - <<'PY'\n${
            `import builtins, io, json, sys, urllib.request\nsys.argv = ["verify", "${infraSha}"]\n` +
            `def open(path, *args, **kwargs):\n` +
            `    if path != "/opt/cf/releases/toolshed-capacity.json": return builtins.open(path, *args, **kwargs)\n` +
            `    if ${
              marker === undefined ? "True" : "False"
            }: raise FileNotFoundError(path)\n` +
            `    return io.StringIO(${JSON.stringify(marker ?? "")})\n` +
            `class Response(io.StringIO):\n` +
            `    status = 200\n` +
            `    def __init__(self, url):\n` +
            `        self.url = url\n` +
            `        super().__init__(json.dumps({"gitSha": "wrong" if "${fault}" == "sha" and ":8013/" in url else sys.argv[1]}))\n` +
            `        if "${fault}" == "https" and url.startswith("https:"): self.status = 503\n` +
            `    def geturl(self): return "https://wrong.invalid" if "${fault}" == "redirect" else self.url\n` +
            `urllib.request.urlopen = Response\n`
          }${python}\nPY`,
        },
        {},
        {},
      );
    const collected = await collect("");
    expect(collected.code).toBe(0);
    for (const fault of ["sha", "https", "redirect"]) {
      expect((await collect(fault)).code).not.toBe(0);
    }
    for (
      const marker of [
        '{"api": 5, "storage": 12}\n',
        '{"api": 4, "storage": 12, "spare": 1}\n',
        "[]\n",
      ]
    ) {
      const refused = await collect("", marker);
      expect(refused.code).not.toBe(0);
      expect(refused.stderr).toContain(
        "records an unsupported Toolshed layout",
      );
    }
    expect((await collect("", "not json")).code).not.toBe(0);
    const save = oneStep(
      steps,
      (step) => step.run?.includes("base64.b64decode") ?? false,
    );
    const run = {
      ...save,
      run: `${save.run}\ncat "$RUNNER_TEMP/receipt.json"`,
    };
    const env = {
      REMOTE_OUTPUT: collected.stdout,
      DEPLOY_SHA: infraSha,
      VERIFY_ONLY: "true",
      GITHUB_REPOSITORY: "commonfabric/labs",
      GITHUB_SHA: infraSha,
      GITHUB_RUN_ID: "123",
      GITHUB_RUN_ATTEMPT: "2",
    };
    const ports = (count: number) =>
      Array.from({ length: count }, (_, index) => 8001 + index);
    for (
      const [marker, capacity] of [
        [undefined, { api: 5, storage: 16 }],
        ['{"api": 5, "storage": 16}\n', { api: 5, storage: 16 }],
        ['{\n  "api": 4,\n  "storage": 12\n}\n', { api: 4, storage: 12 }],
      ] as const
    ) {
      const layout = await collect("", marker);
      expect(layout.code).toBe(0);
      const saved = await runStep(
        run,
        { ...env, REMOTE_OUTPUT: layout.stdout },
        {},
      );
      expect(saved.code).toBe(0);
      const receipt = JSON.parse(saved.stdout);
      const expected = ports(capacity.api + capacity.storage);
      expect(receipt.capacity).toEqual(capacity);
      expect(receipt.expected_workers).toEqual({
        "estuary.saga-castor.ts.net": expected,
      });
      expect(receipt.workers.map((worker: { port: number }) => worker.port))
        .toEqual(expected);
    }
    const saved = await runStep(run, env, {});
    expect(saved.code).toBe(0);
    const receipt = JSON.parse(saved.stdout);
    expect(receipt.workers).toHaveLength(21);
    expect(receipt).toMatchObject({
      repository: "commonfabric/labs",
      workflow_sha: infraSha,
      run_id: "123",
      run_attempt: "2",
      verify_only: true,
    });
    for (
      const REMOTE_OUTPUT of [
        "",
        collected.stdout.repeat(2),
        "ESTUARY_RECEIPT:bad-base64",
      ]
    ) {
      expect((await runStep(run, { ...env, REMOTE_OUTPUT }, {})).code).not.toBe(
        0,
      );
    }
    for (
      const workers of [receipt.workers.slice(1), [
        ...receipt.workers.slice(1),
        receipt.workers[1],
      ]]
    ) {
      const REMOTE_OUTPUT = "ESTUARY_RECEIPT:" +
        btoa(JSON.stringify({ ...receipt, workers }));
      expect((await runStep(run, { ...env, REMOTE_OUTPUT }, {})).code).not.toBe(
        0,
      );
    }
    // A receipt is held to the layout it records, and only to a known one.
    const mismatched = "ESTUARY_RECEIPT:" +
      btoa(JSON.stringify({ ...receipt, capacity: { api: 4, storage: 12 } }));
    expect(
      (await runStep(run, { ...env, REMOTE_OUTPUT: mismatched }, {})).code,
    ).not.toBe(0);
    const unknown = ports(17);
    const REMOTE_OUTPUT = "ESTUARY_RECEIPT:" + btoa(JSON.stringify({
      ...receipt,
      capacity: { api: 5, storage: 12 },
      expected_workers: { "estuary.saga-castor.ts.net": unknown },
      workers: unknown.map((port) => ({ ...receipt.workers[0], port })),
    }));
    const refused = await runStep(run, { ...env, REMOTE_OUTPUT }, {});
    expect(refused.code).not.toBe(0);
    expect(refused.stderr).toContain(
      "Receipt records an unsupported Toolshed layout",
    );
    const upload = oneStep(
      steps,
      (step) => step.uses?.startsWith("actions/upload-artifact@") ?? false,
    );
    expect(steps.indexOf(upload)).toBeGreaterThan(steps.indexOf(save));
    expect(upload.if).toBeUndefined();
    expect(upload.with.name).toBe(
      "estuary-deployment-${{ github.run_id }}-${{ github.run_attempt }}",
    );
  });

  it("publishes Labs binaries from CI without independently deploying a server", async () => {
    const ci = await workflow("deno.yml");
    expect(ci.jobs["attest-binaries"]).toBeDefined();
    expect(ci.jobs["build-cf"]).toBeDefined();
    expect(ci.jobs["deploy-shell-staging"]).toBeUndefined();
    expect(ci.jobs["deploy-rapids"]).toBeUndefined();
    for (const job of Object.values(ci.jobs)) {
      for (const step of job.steps) {
        expect(step.uses ?? "").not.toContain("ssh-action@");
        expect(`${step.run ?? ""} ${step.with.script ?? ""}`)
          .not.toMatch(/\/opt\/cf\/deploy/);
      }
    }
  });

  it("reaches the bastion only with its host keys pinned and a hybrid post-quantum key exchange", async () => {
    // Every job that reaches the bastion first runs the same step, which
    // writes the runner's OpenSSH a configuration of its own.
    const setups: Step[] = [];
    for (
      const name of [
        "deploy-production.yml",
        "rapids-release.yml",
        "estuary-replica-service.yml",
      ]
    ) {
      for (const { steps } of Object.values((await workflow(name)).jobs)) {
        const calls = steps.filter((step) => step.run?.includes("/opt/cf/"));
        if (calls.length === 0) continue;
        const setup = oneStep(steps, (step) => step.id === "bastion");
        setups.push(setup);
        for (const step of calls) {
          expect(steps.indexOf(step)).toBeGreaterThan(steps.indexOf(setup));
          expect(step.run).toContain(
            'ssh -F "$RUNNER_TEMP/bastion/config" bastion ',
          );
        }
        for (const step of steps) {
          expect(step.uses ?? "").not.toContain("ssh-action");
        }
      }
    }
    expect(setups).toHaveLength(3);
    for (const setup of setups) expect(setup).toEqual(setups[0]);
    const setup = setups[0]!;
    expect(setup.env).toEqual({
      BASTION_HOST: "${{ secrets.BASTION_HOST }}",
      BASTION_HOST_KEYS: "${{ vars.BASTION_HOST_KEYS }}",
      BASTION_SSH_PRIVATE_KEY: "${{ secrets.BASTION_SSH_PRIVATE_KEY }}",
    });

    // The double answers `-Q kex` as the runner's OpenSSH does, and in place
    // of connecting, resolves the configuration with the real `ssh -G` and
    // keeps the files the step wrote.
    const decode = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
    const realSsh = decode(
      (await new Deno.Command("bash", { args: ["-c", "command -v ssh"] })
        .output()).stdout,
    ).trim();
    const offered = decode(
      (await new Deno.Command(realSsh, { args: ["-Q", "kex"] }).output())
        .stdout,
    );
    const hybrid = [
      "mlkem768x25519-sha256",
      "sntrup761x25519-sha512",
      "sntrup761x25519-sha512@openssh.com",
    ].filter((method) => offered.split("\n").includes(method));
    expect(hybrid).not.toEqual([]);
    const hostKeys = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHost\n" +
      "ecdsa-sha2-nistp384 AAAAE2VjZHNhLXNoYTItbmlzdHAzODQAAAAIbmlzdHAzODQ=";
    const kept = await Deno.makeTempDir({ prefix: "bastion-setup-" });
    try {
      const pin = (env: Record<string, string>) =>
        runStep(setup, {
          BASTION_HOST: "bastion.example",
          BASTION_HOST_KEYS: hostKeys,
          BASTION_SSH_PRIVATE_KEY: "private key",
          OFFERED: offered,
          REAL_SSH: realSsh,
          KEPT: kept,
          PROBE_EXIT: "0",
          ...env,
        }, {
          ssh: [
            'if [ "$1" = -Q ]; then printf "%s\\n" "$OFFERED"; exit; fi',
            'printf "%s\\n" "$*" > "$CALLS"',
            'cp -R "$(dirname "$2")/." "$KEPT"',
            '"$REAL_SSH" -G "$@" >> "$CALLS"',
            'printf "debug1: Connecting to bastion.example\\n" >&2',
            `printf "debug1: kex: algorithm: ${hybrid[0]}\\n" >&2`,
            'printf "debug1: kex: host key algorithm: ssh-ed25519\\n" >&2',
            'printf "debug1: Server host key: ssh-ed25519 SHA256:pinned\\n" >&2',
            'exit "$PROBE_EXIT"',
          ].join("\n"),
        });
      const pinned = await pin({});
      expect(pinned.code).toBe(0);
      const [probe, ...resolved] = pinned.calls.split("\n");
      expect(probe).toMatch(/^-F \S+\/bastion\/config -v bastion true$/);
      const config = new Map(
        resolved.map((line) => [line.split(" ")[0], line.split(" ")[1]]),
      );
      expect(Object.fromEntries(
        [
          "hostname",
          "user",
          "hostkeyalias",
          "stricthostkeychecking",
          "batchmode",
          "identitiesonly",
          "globalknownhostsfile",
          "updatehostkeys",
          "kexalgorithms",
        ].map((key) => [key, config.get(key)]),
      )).toEqual({
        hostname: "bastion.example",
        user: "bastion",
        hostkeyalias: "bastion",
        stricthostkeychecking: "true",
        batchmode: "yes",
        identitiesonly: "yes",
        globalknownhostsfile: "/dev/null",
        updatehostkeys: "false",
        kexalgorithms: hybrid.join(","),
      });
      expect(await Deno.readTextFile(`${kept}/known_hosts`)).toBe(
        hostKeys.split("\n").map((key) => `bastion ${key}\n`).join(""),
      );
      expect(await Deno.readTextFile(`${kept}/key`)).toBe("private key\n");
      expect(((await Deno.stat(`${kept}/key`)).mode ?? 0o777) & 0o077).toBe(0);
      // The log shows the negotiated key exchange and host key, and nothing
      // else the connection logged.
      expect(pinned.stdout).toBe(
        `debug1: kex: algorithm: ${hybrid[0]}\n` +
          "debug1: kex: host key algorithm: ssh-ed25519\n" +
          "debug1: Server host key: ssh-ed25519 SHA256:pinned\n",
      );

      const failed = await pin({ PROBE_EXIT: "255" });
      expect(failed.code).not.toBe(0);
      expect(failed.stdout).toContain("debug1: Connecting to bastion.example");
      const refusals: Record<string, string>[] = [
        { OFFERED: "curve25519-sha256\necdh-sha2-nistp256" },
        { BASTION_HOST_KEYS: "" },
      ];
      for (const env of refusals) {
        const refused = await pin(env);
        expect(refused.code).not.toBe(0);
        expect(refused.stdout).toContain("::error::");
        expect(refused.calls).toBe("");
      }
    } finally {
      await Deno.remove(kept, { recursive: true });
    }
  });

  it("accepts only an infra revision on main and serializes deployments", async () => {
    const release = await workflow("rapids-release.yml");
    expect(release.name).toBe("Deploy Rapids release");
    expect(release["run-name"]).toBe("Deploy Rapids ${{ inputs.infra_sha }}");
    expect(Object.keys(release.on)).toEqual(["workflow_dispatch"]);
    const dispatch = z.object({
      inputs: z.record(
        z.string(),
        z.object({
          type: z.string(),
          required: z.boolean(),
        }),
      ),
    }).parse(release.on.workflow_dispatch);
    expect(dispatch.inputs).toEqual({
      infra_sha: { type: "string", required: true },
    });
    expect(release.concurrency).toEqual({
      group: "rapids-release-deploy",
      "cancel-in-progress": false,
    });
    expect(release.permissions).toEqual({ contents: "read" });
    expect(Object.keys(release.jobs)).toEqual(["deploy"]);
    const job = release.jobs.deploy;
    expect(job.if).toBe("github.ref == 'refs/heads/main'");
    expect(job.environment).toBe("toolshed");
    expect(job["timeout-minutes"]).toBe(60);
    expect(job.permissions).toEqual({ contents: "read", "id-token": "write" });
    expect(job.env).toEqual({
      INFRA_SHA: "${{ inputs.infra_sha }}",
      PYTHONDONTWRITEBYTECODE: "1",
    });
  });

  it("fails malformed revisions before creating credentials or reading checkout code", async () => {
    const { steps } = (await workflow("rapids-release.yml")).jobs.deploy;
    const guard = oneStep(steps, (step) => step.id === "validate-input");
    const reader = oneStep(steps, (step) => step.id === "reader");
    expect(steps.indexOf(guard)).toBeLessThan(steps.indexOf(reader));
    expect((await runStep(guard, { INFRA_SHA: infraSha }, {})).code).toBe(0);
    for (
      const sha of [
        "",
        "main",
        infraSha.slice(1),
        `${infraSha}0`,
        infraSha.toUpperCase(),
        `${infraSha}\n`,
        `${infraSha}^`,
        "$(exit 0)",
        `${infraSha}; true`,
      ]
    ) {
      expect((await runStep(guard, { INFRA_SHA: sha }, {})).code).not.toBe(0);
    }
  });

  it("executes infra code only after GitHub confirms the exact commit is on main", async () => {
    const { steps } = (await workflow("rapids-release.yml")).jobs.deploy;
    const guard = oneStep(steps, (step) => step.id === "validate-ancestry");
    const checkout = oneStep(
      steps,
      (step) => step.uses?.startsWith("actions/checkout@") ?? false,
    );
    expect(steps.indexOf(guard)).toBeLessThan(steps.indexOf(checkout));
    expect(guard.env.GH_TOKEN).toBe(readerToken);
    expect(checkout.with).toEqual({
      repository: "commonfabric/infra",
      ref: "${{ inputs.infra_sha }}",
      token: readerToken,
      path: "infra",
      "fetch-depth": 0,
      "persist-credentials": false,
    });
    const check = (status: string, code = "0") =>
      runStep(guard, {
        INFRA_SHA: infraSha,
        STATUS: status,
        GH_EXIT: code,
      }, {
        gh:
          'printf "%s\\n" "$@" > "$CALLS"\nprintf "%s\\n" "$STATUS"\nexit "$GH_EXIT"',
      });
    for (const status of ["ahead", "identical"]) {
      const result = await check(status);
      expect(result.code).toBe(0);
      expect(result.calls.split("\n")).toEqual([
        "api",
        `repos/commonfabric/infra/compare/${infraSha}...main`,
        "--jq",
        ".status",
      ]);
    }
    for (const status of ["behind", "diverged", "", "null", "unknown"]) {
      expect((await check(status)).code).not.toBe(0);
    }
    expect((await check("ahead", "42")).code).not.toBe(0);
  });

  it("uses a read-only evidence token and the existing bastion credentials", async () => {
    const { steps } = (await workflow("rapids-release.yml")).jobs.deploy;
    const reader = oneStep(steps, (step) => step.id === "reader");
    expect(reader.uses).toBe(
      "actions/create-github-app-token@64ab729a6294000f5aa4a4bc0b73d1f32bc45510",
    );
    expect(reader.with).toEqual({
      "app-id": "${{ vars.RAPIDS_APP_ID }}",
      "private-key": "${{ secrets.RAPIDS_APP_PRIVATE_KEY }}",
      owner: "commonfabric",
      repositories: "infra,cfs,labs,weaver,gvisor",
      "permission-contents": "read",
      "permission-actions": "read",
    });
    const deploy = oneStep(steps, (step) => step.id === "deploy");
    expect(deploy.env).toEqual({ GH_TOKEN: readerToken });
    const sent = {
      GH_TOKEN: `to ken'"$(exit 1)`,
      INFRA_SHA: infraSha,
      GITHUB_SHA: "f".repeat(40),
      GITHUB_REPOSITORY: "commonfabric/labs",
      GITHUB_RUN_ID: "123",
      GITHUB_RUN_ATTEMPT: "2",
    };
    const { script, stdout } = await bastionCall(deploy, sent);
    expect(stdout).toMatch(
      /^noise\nRAPIDS_RECEIPT:proof\nstdout<<([0-9a-f]{32})\nnoise\nRAPIDS_RECEIPT:proof\n\1\n$/,
    );
    expect(await wrapperCall(script, "/opt/cf/deploy-rapids.sh", sent)).toEqual(
      [infraSha, ...Object.values(sent)],
    );
  });

  it("installs Estuary's replica service only from an infra commit on main", async () => {
    const replica = await workflow("estuary-replica-service.yml");
    expect(replica.name).toBe("Deploy Estuary replica service");
    expect(Object.keys(replica.on)).toEqual(["workflow_dispatch"]);
    const dispatch = z.object({
      inputs: z.record(
        z.string(),
        z.object({ type: z.string(), required: z.boolean() }),
      ),
    }).parse(replica.on.workflow_dispatch);
    expect(dispatch.inputs).toEqual({
      infra_sha: { type: "string", required: true },
    });
    // A group of its own, so installs run independently. In the production
    // deployment's group, a production run waiting for approval would hold
    // the group and an install would queue behind it.
    expect(replica.concurrency).toEqual({
      group: "estuary-replica-service-deployment",
      "cancel-in-progress": false,
    });
    expect(replica.permissions).toEqual({ contents: "read" });
    expect(Object.keys(replica.jobs)).toEqual(["deploy"]);
    const job = replica.jobs.deploy;
    expect(job.if).toBe("github.ref == 'refs/heads/main'");
    // No approval while the service is being brought up: `toolshed` holds the
    // bastion credentials without reviewers, as it does for the Rapids
    // release. When the service is in use this becomes `estuary`, which holds
    // them behind a production deployment's reviewers.
    expect(job.environment).toBe("toolshed");
    expect((await workflow("rapids-release.yml")).jobs.deploy.environment)
      .toBe("toolshed");
    expect(job.permissions).toEqual({ contents: "read" });
    expect(job.env).toEqual({ INFRA_SHA: "${{ inputs.infra_sha }}" });

    const { steps } = job;
    expect(steps.map((step) => step.id)).toEqual([
      "validate-input",
      "reader",
      "validate-ancestry",
      "validate-selection",
      "bastion",
      "deploy",
    ]);
    // The runner executes no code from any repository.
    expect(steps.filter((step) => step.uses?.startsWith("actions/checkout@")))
      .toEqual([]);

    const guard = oneStep(steps, (step) => step.id === "validate-input");
    expect((await runStep(guard, { INFRA_SHA: infraSha }, {})).code).toBe(0);
    for (
      const sha of [
        "",
        "main",
        infraSha.slice(1),
        `${infraSha}0`,
        infraSha.toUpperCase(),
        `${infraSha}\n`,
        `${infraSha}^`,
        "$(exit 0)",
        `${infraSha}; true`,
      ]
    ) {
      expect((await runStep(guard, { INFRA_SHA: sha }, {})).code).not.toBe(0);
    }

    const ancestry = oneStep(steps, (step) => step.id === "validate-ancestry");
    expect(ancestry.env.GH_TOKEN).toBe(readerToken);
    const check = (status: string, code = "0") =>
      runStep(ancestry, {
        INFRA_SHA: infraSha,
        STATUS: status,
        GH_EXIT: code,
      }, {
        gh:
          'printf "%s\\n" "$@" > "$CALLS"\nprintf "%s\\n" "$STATUS"\nexit "$GH_EXIT"',
      });
    for (const status of ["ahead", "identical"]) {
      const result = await check(status);
      expect(result.code).toBe(0);
      expect(result.calls.split("\n")).toEqual([
        "api",
        `repos/commonfabric/infra/compare/${infraSha}...main`,
        "--jq",
        ".status",
      ]);
    }
    for (const status of ["behind", "diverged", "", "null", "unknown"]) {
      expect((await check(status)).code).not.toBe(0);
    }
    expect((await check("ahead", "42")).code).not.toBe(0);
  });

  it("installs only the replica service build that infra's main selects now", async () => {
    // No reviewer stands between a dispatch and the bastion, so naming an
    // older commit must not select an older build.
    const { steps } = (await workflow("estuary-replica-service.yml")).jobs
      .deploy;
    const guard = oneStep(steps, (step) => step.id === "validate-selection");
    const deploy = oneStep(steps, (step) => step.id === "deploy");
    expect(steps.indexOf(guard)).toBeLessThan(steps.indexOf(deploy));
    expect(guard.env.GH_TOKEN).toBe(readerToken);
    const selection =
      "repos/commonfabric/infra/contents/ansible/vars/replica-service-release.yml";
    const blob = "a".repeat(40);
    const check = (named: string, current: string, failOn = "") =>
      runStep(guard, {
        INFRA_SHA: infraSha,
        NAMED: named,
        CURRENT: current,
        FAIL_ON: failOn,
      }, {
        gh: [
          'printf "%s\\n" "$*" >> "$CALLS"',
          'case "$2" in',
          '  *"ref=main") answer=$CURRENT; which=main ;;',
          "  *) answer=$NAMED; which=named ;;",
          "esac",
          '[ "$FAIL_ON" = "$which" ] && exit 22',
          'printf "%s\\n" "$answer"',
        ].join("\n"),
      });
    const same = await check(blob, blob);
    expect(same.code).toBe(0);
    expect(same.calls.split("\n")).toEqual([
      `api ${selection}?ref=${infraSha} --jq .sha`,
      `api ${selection}?ref=main --jq .sha`,
    ]);
    for (
      const [named, current] of [
        [blob, "b".repeat(40)], // an older commit's selection
        ["", ""], // the file is on neither
        ["null", "null"],
        ["", blob],
        [blob, ""],
        [blob.slice(1), blob.slice(1)],
      ]
    ) {
      expect((await check(named, current)).code).not.toBe(0);
    }
    expect((await check(blob, blob, "named")).code).not.toBe(0);
    expect((await check(blob, blob, "main")).code).not.toBe(0);
  });

  it("gives the replica service's bastion run a token that only reads infra and Loom", async () => {
    const { steps } = (await workflow("estuary-replica-service.yml")).jobs
      .deploy;
    const reader = oneStep(steps, (step) => step.id === "reader");
    expect(reader.uses).toBe(
      "actions/create-github-app-token@64ab729a6294000f5aa4a4bc0b73d1f32bc45510",
    );
    expect(reader.with).toEqual({
      "app-id": "${{ vars.RAPIDS_APP_ID }}",
      "private-key": "${{ secrets.RAPIDS_APP_PRIVATE_KEY }}",
      owner: "commonfabric",
      repositories: "infra,cfs",
      "permission-contents": "read",
    });
    const deploy = oneStep(steps, (step) => step.id === "deploy");
    expect(deploy.env).toEqual({ GH_TOKEN: readerToken });
    // The wrapper takes one full infra SHA and nothing else.
    const sent = { GH_TOKEN: `to ken'"$(exit 1)`, INFRA_SHA: infraSha };
    const { script, stdout } = await bastionCall(deploy, sent);
    expect(stdout).toBe("noise\nRAPIDS_RECEIPT:proof\n");
    expect(
      await wrapperCall(script, "/opt/cf/deploy-replica-service.sh", sent),
    ).toEqual([infraSha, ...Object.values(sent)]);
    // Nothing else the repository holds reaches this workflow: no vault
    // password exists for it to take.
    const text = await Deno.readTextFile(
      new URL(
        "../.github/workflows/estuary-replica-service.yml",
        import.meta.url,
      ),
    );
    expect([...text.matchAll(/secrets\.([A-Z_]+)/g)].map((m) => m[1]).sort())
      .toEqual([
        "BASTION_HOST",
        "BASTION_SSH_PRIVATE_KEY",
        "RAPIDS_APP_PRIVATE_KEY",
      ]);
  });

  it("authenticates manifest reads after trusted checkout and confines the access token to candidate validation", async () => {
    const { steps } = (await workflow("rapids-release.yml")).jobs.deploy;
    const checkout = oneStep(
      steps,
      (step) => step.uses?.startsWith("actions/checkout@") ?? false,
    );
    const auth = oneStep(
      steps,
      (step) => step.uses?.startsWith("google-github-actions/auth@") ?? false,
    );
    const validate = oneStep(
      steps,
      (step) => step.run?.includes("--validate-only") ?? false,
    );
    expect(steps.indexOf(checkout)).toBeLessThan(steps.indexOf(auth));
    expect(steps.indexOf(auth)).toBeLessThan(steps.indexOf(validate));
    expect(auth.with).toEqual({
      workload_identity_provider:
        "${{ vars.RAPIDS_ARTIFACT_WORKLOAD_IDENTITY_PROVIDER }}",
      service_account: "${{ vars.RAPIDS_ARTIFACT_SERVICE_ACCOUNT }}",
      token_format: "access_token",
      create_credentials_file: false,
    });
    const token = `\${{ steps.${auth.id}.outputs.access_token }}`;
    expect(auth.id).toBeDefined();
    expect(validate.env.RAPIDS_ARTIFACT_ACCESS_TOKEN).toBe(token);
    for (const step of steps.filter((step) => step !== validate)) {
      expect(step.env.RAPIDS_ARTIFACT_ACCESS_TOKEN).toBeUndefined();
      expect(JSON.stringify(step)).not.toContain(token);
    }
  });

  it("uploads proof only after candidate validation, deployment, and receipt validation succeed", async () => {
    const { steps } = (await workflow("rapids-release.yml")).jobs.deploy;
    const checkout = oneStep(
      steps,
      (step) => step.uses?.startsWith("actions/checkout@") ?? false,
    );
    const validate = oneStep(
      steps,
      (step) => step.run?.includes("--validate-only") ?? false,
    );
    const deploy = oneStep(steps, (step) => step.id === "deploy");
    const receipt = oneStep(
      steps,
      (step) => step.run?.includes("--save-receipt") ?? false,
    );
    const upload = oneStep(
      steps,
      (step) => step.uses?.startsWith("actions/upload-artifact@") ?? false,
    );
    const order = [checkout, validate, deploy, receipt, upload].map((step) =>
      steps.indexOf(step)
    );
    expect(order).toEqual([...order].sort((a, b) => a - b));
    // Default success gating stops at every failed boundary, including upload.
    for (const step of steps) {
      expect(step.if).toBeUndefined();
      expect(step["continue-on-error"]).toBeUndefined();
    }
    expect(receipt.env.RAPIDS_REMOTE_OUTPUT).toBe(
      "${{ steps.deploy.outputs.stdout }}",
    );
    for (
      const [step, args] of [
        [validate, ["--validate-only"]],
        [receipt, ["--save-receipt", "/runner-temp/receipt.json"]],
      ] as const
    ) {
      expect(step["working-directory"]).toBe(checkout.with.path);
      expect(step.env.GH_TOKEN).toBe(readerToken);
      for (const code of ["0", "42"]) {
        const result = await runStep(step, {
          INFRA_SHA: infraSha,
          RUNNER_TEMP: "/runner-temp",
          VALIDATION_EXIT: code,
        }, {
          python3: 'printf "%s\\n" "$@" > "$CALLS"\nexit "$VALIDATION_EXIT"',
        });
        expect(result.calls.split("\n")).toEqual([
          "releases/rapids_deploy.py",
          infraSha,
          ...args,
        ]);
        expect(result.code).toBe(Number(code));
      }
    }
    expect(upload.with).toEqual({
      name: "rapids-deployment-${{ github.run_id }}-${{ github.run_attempt }}",
      path: "${{ runner.temp }}/receipt.json",
      "if-no-files-found": "error",
      "retention-days": 90,
    });
  });

  it("notifies infra of every main deployment outcome and cfs only of green main CI", async () => {
    const notify = await workflow("notify-rapids.yml");
    expect(notify.permissions).toEqual({});
    expect(notify.on).toEqual({
      workflow_run: {
        workflows: [
          "CI",
          "Deploy Rapids release",
        ],
        types: ["completed"],
        branches: ["main"],
      },
    });
    const green = {
      name: "CI",
      path: ".github/workflows/deno.yml",
      event: "push",
      conclusion: "success",
      head_branch: "main",
      head_repository: { full_name: "commonfabric/labs" },
    };
    for (const target of ["infra", "cfs"]) {
      const job = notify.jobs[`notify-${target}`];
      // These guards use the shared boolean/property subset of Actions and JS.
      const accepts = new Function(
        "github",
        `return (${z.string().parse(job.if)});`,
      );
      const allowed = (run: typeof green) =>
        accepts({
          repository: "commonfabric/labs",
          event: { workflow_run: run },
        });
      expect(allowed(green)).toBe(true);
      const deployed = {
        ...green,
        name: `Deploy Rapids ${infraSha}`,
        path: ".github/workflows/rapids-release.yml",
        event: "workflow_dispatch",
      };
      for (const conclusion of ["failure", "cancelled", "skipped"]) {
        expect(allowed({ ...green, conclusion })).toBe(false);
      }
      for (const conclusion of ["success", "failure", "cancelled", "skipped"]) {
        expect(allowed({
          ...deployed,
          conclusion,
        })).toBe(target === "infra");
      }
      for (
        const changes of [
          { head_branch: "feature" },
          { head_repository: { full_name: "contributor/labs" } },
          { event: "pull_request" },
          { path: ".github/workflows/test-order-tomorrow.yml" },
          { path: ".github/workflows/deploy-production.yml" },
        ]
      ) {
        expect(allowed({ ...green, ...changes })).toBe(false);
        expect(allowed({ ...deployed, ...changes })).toBe(false);
      }
      const token = oneStep(
        job.steps,
        (step) =>
          step.uses?.startsWith("actions/create-github-app-token@") ?? false,
      );
      expect(token.with.repositories).toBe(target);
      expect(token.with["permission-actions"]).toBe("write");
      expect(token.with["permission-contents"]).toBe("read");
      expect(job.steps.some((step) => step.uses?.includes("checkout@")))
        .toBe(false);
    }
  });

  it("sends paired producer hints for CI and an empty-input reconciliation for deployment", async () => {
    const notify = await workflow("notify-rapids.yml");
    for (const target of ["infra", "cfs"]) {
      const job = notify.jobs[`notify-${target}`];
      const send = oneStep(
        job.steps,
        (step) => step.run?.includes("gh api") ?? false,
      );
      expect(send.env.GH_TOKEN).toBe("${{ steps.token.outputs.token }}");
      expect(send.env.PRODUCER_RUN).toBe("${{ github.event.workflow_run.id }}");
      if (target === "infra") {
        expect(send.env.WORKFLOW_PATH).toBe(
          "${{ github.event.workflow_run.path }}",
        );
      }
      for (
        const path of target === "infra"
          ? [
            ".github/workflows/deno.yml",
            ".github/workflows/rapids-release.yml",
          ]
          : [".github/workflows/deno.yml"]
      ) {
        const result = await runStep(send, {
          WORKFLOW_PATH: path,
          PRODUCER_RUN: "2468",
        }, {
          gh: [
            'printf "%s\\n" "$@" >> "$CALLS"',
            'if [[ "$3" == "--jq" ]]; then echo active; fi',
            'if [[ "$*" == *"--input -"* ]]; then cat >> "$CALLS"; fi',
          ].join("\n"),
        });
        expect(result.code).toBe(0);
        const endpoint = target === "infra"
          ? "rapids.yml"
          : "rapids-dependencies.yml";
        const workflowPath =
          `repos/commonfabric/${target}/actions/workflows/${endpoint}`;
        const request = [
          ...(target === "cfs" ? ["api", workflowPath, "--jq", ".state"] : []),
          "api",
          "--method",
          "POST",
          `${workflowPath}/dispatches`,
        ];
        expect(result.calls.split("\n")).toEqual(
          path === ".github/workflows/deno.yml"
            ? [
              ...request,
              "-f",
              "ref=main",
              "-f",
              "inputs[producer]=commonfabric/labs",
              "-f",
              "inputs[run_id]=2468",
            ]
            : [...request, "--input", "-", '{"ref":"main","inputs":{}}'],
        );
      }
    }
  });

  it("skips only a manual CFS pause and reports notification failures", async () => {
    const notify = await workflow("notify-rapids.yml");
    const send = oneStep(
      notify.jobs["notify-cfs"].steps,
      (step) => step.run?.includes("gh api") ?? false,
    );
    const run = (state: string, lookup = 0) =>
      runStep(send, {
        PRODUCER_RUN: "2468",
        STATE: state,
        LOOKUP: String(lookup),
      }, {
        gh: [
          'if [[ "$2" == "--method" ]]; then echo dispatch > "$CALLS"; exit 1; fi',
          'echo "$STATE"',
          'exit "$LOOKUP"',
        ].join("\n"),
      });
    const paused = await run("disabled_manually");
    expect(paused.code).toBe(0);
    expect(paused.calls).toBe("");
    expect(paused.stdout).toContain("::notice::");
    expect(paused.stdout).toContain("2468");
    for (
      const failure of [
        await run("disabled_manually", 1),
        await run("disabled_inactivity"),
        await run(""),
      ]
    ) {
      expect(failure.code).not.toBe(0);
      expect(failure.calls).toBe("");
    }
    const rejected = await run("active");
    expect(rejected.calls).toBe("dispatch");
    expect(rejected.code).not.toBe(0);
  });

  it("wakes infra's image pin roller only after a push to main publishes the dashboard image", async () => {
    const notify = await workflow("notify-image-pins.yml");
    expect(notify.permissions).toEqual({});
    expect(notify.on).toEqual({
      workflow_run: {
        workflows: ["Dashboard"],
        types: ["completed"],
        branches: ["main"],
      },
    });
    const job = notify.jobs["notify-infra"];
    // These guards use the shared boolean/property subset of Actions and JS.
    const accepts = new Function(
      "github",
      `return (${z.string().parse(job.if)});`,
    );
    const published = {
      path: ".github/workflows/dashboard-image.yml",
      event: "push",
      conclusion: "success",
      head_branch: "main",
      head_repository: { full_name: "commonfabric/labs" },
    };
    const allowed = (run: typeof published) =>
      accepts({
        repository: "commonfabric/labs",
        event: { workflow_run: run },
      });
    expect(allowed(published)).toBe(true);
    for (
      const changes of [
        { conclusion: "failure" },
        { conclusion: "cancelled" },
        { conclusion: "skipped" },
        // A manual run's image is never pinned.
        { event: "workflow_dispatch" },
        { head_branch: "feature" },
        { head_repository: { full_name: "contributor/labs" } },
        { path: ".github/workflows/deno.yml" },
      ]
    ) {
      expect(allowed({ ...published, ...changes })).toBe(false);
    }
    const token = oneStep(
      job.steps,
      (step) =>
        step.uses?.startsWith("actions/create-github-app-token@") ?? false,
    );
    expect(token.with.repositories).toBe("infra");
    expect(token.with["permission-actions"]).toBe("write");
    expect(token.with["permission-contents"]).toBe("read");
    expect(job.steps.some((step) => step.uses?.includes("checkout@")))
      .toBe(false);
    const send = oneStep(
      job.steps,
      (step) => step.run?.includes("gh api") ?? false,
    );
    expect(send.env.GH_TOKEN).toBe("${{ steps.token.outputs.token }}");
    const result = await runStep(send, {}, {
      gh: 'printf "%s\\n" "$@" > "$CALLS"',
    });
    expect(result.code).toBe(0);
    expect(result.calls.split("\n")).toEqual([
      "api",
      "--method",
      "POST",
      "repos/commonfabric/infra/actions/workflows/roll-image-pins.yml/dispatches",
      "-f",
      "ref=main",
    ]);
  });
});
