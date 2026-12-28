import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

// The bundled coturn relay. Coolify does not start profiled services, so the
// Coolify file runs it unprofiled and shares a generated secret with `setup`.
// Both files keep it off the host's private networks and avoid the options
// coturn 4.18 removed (it exits on them).

const dockerDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const read = (file) => readFileSync(join(dockerDir, file), "utf8");

function serviceBlock(file, name) {
  const lines = read(file).split("\n");
  const start = lines.indexOf(`  ${name}:`);
  assert.notEqual(start, -1, `${name} is missing from ${file}`);
  const block = [];
  for (const line of lines.slice(start + 1)) {
    if (/^ {2}[A-Za-z0-9_.-]+:/.test(line) || /^[A-Za-z]/.test(line)) break;
    block.push(line);
  }
  return block.join("\n");
}

const DENIED_RANGES = [
  "10.0.0.0-10.255.255.255",
  "100.64.0.0-100.127.255.255",
  "127.0.0.0-127.255.255.255",
  "169.254.0.0-169.254.255.255",
  "172.16.0.0-172.31.255.255",
  "192.168.0.0-192.168.255.255",
];

for (const file of ["docker-compose.yml", "docker-compose.coolify.yml"]) {
  test(`coturn in ${file} is hardened and avoids removed 4.18 options`, () => {
    const block = serviceBlock(file, "coturn");
    assert.match(block, /^ {4}image: coturn\/coturn:4\.18\.0-r0$/m);
    for (const removed of ["--no-cli", "--no-dtls", "--no-loopback-peers"]) {
      assert.equal(block.includes(`"${removed}"`), false, `${removed} makes coturn 4.18 exit`);
    }
    for (const range of DENIED_RANGES) {
      assert.ok(block.includes(`"--denied-peer-ip=${range}"`), `${range} must be denied`);
    }
    assert.ok(block.includes('"--no-tcp-relay"'));
    assert.ok(block.includes('"--min-port=49160"'));
    assert.ok(block.includes('"--max-port=49200"'));
    assert.match(block, /^ {6}- "49160-49200:49160-49200\/udp"$/m);
    assert.doesNotMatch(block, /49160-49200\/tcp/);
    assert.ok(block.includes('"--external-ip=$$(detect-external-ip)"'));
    // Only the relay's own address, never a range. coturn/test/relay.sh runs it.
    const exceptions = block.match(/--allowed-peer-ip=.*/g);
    assert.equal(exceptions?.length, 1);
    assert.ok(exceptions[0].startsWith("--allowed-peer-ip=$$(hostname -i "));
    assert.match(block, /^ {6}REAL_EXTERNAL_IP: \$\{TURN_EXTERNAL_IP:-\}$/m);
    // The image runs its arguments through a shell, so no setting may be part of one.
    const command = block.slice(block.indexOf("    command:"), block.indexOf("    ports:"));
    assert.ok(command.includes(`'--realm="$$TURN_REALM"'`));
    assert.doesNotMatch(command, /(?<!\$)\$\{/);
  });
}

test("plain compose keeps coturn behind the turn profile", () => {
  assert.match(serviceBlock("docker-compose.yml", "coturn"), /^ {4}profiles: \["turn"\]$/m);
});

test("Coolify runs coturn unprofiled and shares its secret with setup", () => {
  const coturn = serviceBlock("docker-compose.coolify.yml", "coturn");
  const setup = serviceBlock("docker-compose.coolify.yml", "setup");
  assert.doesNotMatch(coturn, /^\s+profiles:/m);
  assert.match(coturn, /^ {4}restart: unless-stopped$/m);
  assert.match(coturn, /^ {4}logging: \*logging$/m);
  for (const block of [coturn, setup]) {
    assert.match(block, /^ {6}TURN_SECRET: \$\{TURN_SECRET:-\}$/m);
    assert.match(block, /^ {6}TURN_GENERATED_SECRET: \$\{SERVICE_PASSWORD_64_TURN:-\}$/m);
  }
  // The explicit secret wins, expanded in the container, not by Compose.
  assert.ok(coturn.includes(`'--static-auth-secret="$\${TURN_SECRET:-$$TURN_GENERATED_SECRET}"'`));
  assert.match(coturn, /^ {6}- "3478:3478\/udp"$/m);
  assert.match(coturn, /^ {6}- "3478:3478\/tcp"$/m);
});

test("the Coolify file avoids nested Compose interpolation", () => {
  assert.doesNotMatch(
    read("docker-compose.coolify.yml"),
    /(?<!\$)\$\{[A-Z0-9_]+:-[^}]*(?<!\$)\$\{/,
  );
});

test("setup falls back to the generated TURN secret", () => {
  const entrypoint = read("setup/entrypoint.sh");
  assert.match(entrypoint, /^TURN_SECRET_VALUE="\$\(host_value TURN_SECRET\)"$/m);
  assert.match(
    entrypoint,
    /^set_env_if_present TURN_SECRET "\$\{TURN_SECRET_VALUE:-\$\{TURN_GENERATED_SECRET:-\}\}" 1$/m,
  );
});
