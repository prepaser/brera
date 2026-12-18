import { spawnSync } from "node:child_process";

const separator = process.argv.indexOf("--", 2);
if (separator < 3 || separator === process.argv.length - 1) {
  throw new Error("usage: node tools/with-env.mjs NAME=VALUE [NAME=VALUE ...] -- command [args ...]");
}
const env = { ...process.env };
for (const assignment of process.argv.slice(2, separator)) {
  const match = /^([A-Za-z_][A-Za-z0-9_]*)=(.*)$/su.exec(assignment);
  if (!match) throw new Error(`invalid environment assignment: ${assignment}`);
  env[match[1]] = match[2];
}
const [command, ...args] = process.argv.slice(separator + 1);
const result = spawnSync(command, args, { env, stdio: "inherit" });
if (result.error) throw result.error;
if (result.signal) process.kill(process.pid, result.signal);
else process.exitCode = result.status ?? 1;
