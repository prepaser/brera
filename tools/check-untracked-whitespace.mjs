import { spawnSync } from "node:child_process";
import { lstatSync } from "node:fs";
import { resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

export function checkUntrackedWhitespace(directory = process.cwd(), environment = process.env) {
  const env = { ...environment, LC_ALL: "C" };
  const files = spawnSync("git", ["ls-files", "--others", "--exclude-standard", "-z"], {
    cwd: directory, env,
  });
  if (files.status !== 0) throw files.error ?? new Error(files.stderr || "git ls-files failed");
  let valid = true;
  let start = 0;
  for (let end = files.stdout.indexOf(0); end !== -1; end = files.stdout.indexOf(0, start)) {
    const bytes = files.stdout.subarray(start, end);
    start = end + 1;
    if (!bytes.length) continue;
    const path = Buffer.concat([Buffer.from(resolve(directory) + sep), bytes]);
    if (!lstatSync(path).isFile()) continue;
    const file = bytes.toString("utf8");
    const validUtf8 = Buffer.from(file).equals(bytes);
    let result;
    if (validUtf8) {
      result = spawnSync("git", ["diff", "--no-index", "--check", "--", "/dev/null", `./${file}`], {
        cwd: directory, env, encoding: "utf8",
      });
    } else {
      result = spawnSync("sh", ["-c", 'path=$(cat; printf x); path=${path%x}; exec git diff --no-index --check -- /dev/null "./$path"'], {
        cwd: directory, env, encoding: "utf8", input: bytes,
      });
    }
    if ((result.status === 0 || result.status === 1) && !/^(?:error|fatal):/mu.test(result.stderr)) continue;
    valid = false;
    if (!validUtf8) process.stderr.write(`untracked path bytes: ${bytes.toString("hex")}\n`);
    if (result.stdout) process.stderr.write(result.stdout);
    if (result.stderr) process.stderr.write(result.stderr);
    if (result.error) throw result.error;
  }
  return valid;
}

if (resolve(process.argv[1] ?? "") === resolve(fileURLToPath(import.meta.url))) {
  if (!checkUntrackedWhitespace()) process.exitCode = 1;
}
