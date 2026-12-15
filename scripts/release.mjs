// Builds the installer and makes sure nothing about the computer it was built
// on is inside: `npm run release`. Rust keeps the full path of every source
// file in the programs (user folder included), so those paths are replaced
// here and the result is searched before calling it good.
// `npm run release -- --check` only searches what is already built.
import { execSync, spawnSync } from "node:child_process";
import { readdirSync, readFileSync, rmSync } from "node:fs";
import { homedir, hostname, userInfo } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const target = join(root, "src-tauri", "target", "release");
const win = process.platform === "win32";

const flags = [`--remap-path-prefix=${homedir()}=/home`, `--remap-path-prefix=${root}=/donguri`];
if (win) flags.push("-Clink-arg=/PDBALTPATH:%_PDB%");

// Libraries written in C (the TLS one) do the same through their own compiler.
const c = win
  ? [`/d1trimfile:${homedir()}\\`]
  : [`-ffile-prefix-map=${homedir()}=/home`];
const cflags = [process.env.CFLAGS, ...c].filter(Boolean).join(" ");

if (!process.argv.includes("--check")) {
  rmSync(join(target, "bundle"), { recursive: true, force: true });
  const done = spawnSync("npm", ["run", "tauri", "build"], {
    cwd: root,
    stdio: "inherit",
    shell: win,
    env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f"), CFLAGS: cflags, CXXFLAGS: cflags },
  });
  if (done.status !== 0) process.exit(done.status ?? 1);
}

function email() {
  try {
    return execSync("git config --global user.email", { encoding: "utf8" }).trim();
  } catch {
    return "";
  }
}
const home = homedir();
const words = [home, home.replaceAll("\\", "/"), userInfo().username, hostname(), email()]
  .filter((w) => w.length >= 4)
  // Whole words: "ana" must not match "banana".
  .map((w) => new RegExp(`(?<![a-z0-9])${w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}(?![a-z0-9])`, "i"));

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true, recursive: true })
    .filter((e) => e.isFile())
    .map((e) => join(e.parentPath, e.name));
}
const programs = readdirSync(target).filter((f) => f.startsWith("donguri") && (win ? f.endsWith(".exe") : !f.includes(".")));
const tracked = execSync("git ls-files -co --exclude-standard", { cwd: root, encoding: "utf8" }).split("\n").filter(Boolean);
const files = [
  ...programs.map((f) => join(target, f)),
  ...walk(join(target, "bundle")),
  ...walk(join(root, "build")),
  ...tracked.map((f) => join(root, f)),
];

let bad = 0;
for (const file of files) {
  let data;
  try {
    data = readFileSync(file);
  } catch {
    continue; // deleted but not committed yet
  }
  // Text is stored as UTF-8 or, for Windows, as UTF-16 (at either offset).
  const views = [data.toString("latin1"), data.toString("utf16le"), data.subarray(1).toString("utf16le")];
  if (views.some((v) => words.some((w) => w.test(v)))) {
    console.error(`Personal data in ${file.slice(root.length + 1)}`);
    bad++;
  }
}
console.log(`${files.length} files checked (${programs.join(", ")}): ${bad ? `${bad} with personal data` : "clean"}`);
process.exit(bad ? 1 : 0);
