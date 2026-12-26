import { appendFileSync, readFileSync, writeFileSync } from "node:fs";

const versionPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-rc\.(0|[1-9]\d*))?$/;
const manifests = ["src-tauri/Cargo.toml", "crates/k7s-core/Cargo.toml", "crates/k7s-gpui/Cargo.toml"];
const locks = [
  ["src-tauri/Cargo.lock", ["k7s", "k7s-core"]],
  ["crates/k7s-core/Cargo.lock", ["k7s-core"]],
  ["crates/k7s-gpui/Cargo.lock", ["k7s-core", "k7s-gpui"]],
];
const cargoVersion = /^(version\s*=\s*")([^"\r\n]+)(")/m;

function versionFile(path, read, update) {
  const contents = readFileSync(path, "utf8");
  return { path, versions: read(contents), update: (version) => update(contents, version) };
}

function jsonVersionFile(path, versionObjects = (value) => [value]) {
  return versionFile(path,
    (contents) => versionObjects(JSON.parse(contents)).map(({ version }) => version),
    (contents, version) => {
      const json = JSON.parse(contents);
      for (const object of versionObjects(json)) object.version = version;
      return JSON.stringify(json, null, 2) + "\n";
    },
  );
}

function lockPackage(contents, name) {
  const packages = contents.split(/(?=^\[\[package\]\]\r?$)/m);
  const packageName = new RegExp(`^name = "${name}"\\r?$`, "m");
  const entry = packages.find((block) => packageName.test(block) && !/^source\s*=/m.test(block));
  if (!entry?.match(cargoVersion)) throw new Error(`missing local ${name} package version`);
  return entry;
}

function manifestPackage(contents) {
  return contents.split(/(?=^\[)/m).find((section) => /^\[package\]\r?\n/.test(section)) ?? "";
}

function releaseFiles() {
  const files = [
    jsonVersionFile("package.json"),
    jsonVersionFile("src-tauri/tauri.conf.json"),
    jsonVersionFile("package-lock.json", (value) => [value, value.packages[""]]),
  ];
  for (const path of manifests) {
    files.push(versionFile(path,
      (contents) => [manifestPackage(contents).match(cargoVersion)?.[2]],
      (contents, version) => {
        const entry = manifestPackage(contents);
        return contents.replace(entry, entry.replace(cargoVersion, (_, start, old, end) => start + version + end));
      },
    ));
  }
  for (const [path, names] of locks) {
    files.push(versionFile(path,
      (contents) => names.map((name) => lockPackage(contents, name).match(cargoVersion)[2]),
      (contents, version) => {
        for (const name of names) {
          const entry = lockPackage(contents, name);
          contents = contents.replace(entry, entry.replace(cargoVersion, (_, start, old, end) => start + version + end));
        }
        return contents;
      },
    ));
  }
  return files;
}

function check(files) {
  const version = files[0].versions[0];
  if (!versionPattern.test(version)) throw new Error(`invalid release version in package.json: ${version}`);
  for (const { path, versions } of files) {
    for (const actual of versions) {
      if (actual !== version) throw new Error(`${path} has version '${actual}', expected '${version}'`);
    }
  }
  return version;
}

function stampChangelog(contents, version) {
  const newline = contents.includes("\r\n") ? "\r\n" : "\n";
  const lines = contents.split(newline);
  if (lines.some((line) => line === `## [${version}]` || line.startsWith(`## [${version}] `))) return contents;
  const unreleased = lines.indexOf("## [Unreleased]");
  if (unreleased === -1) throw new Error("CHANGELOG.md is missing its [Unreleased] heading");
  const now = new Date();
  const date = [now.getFullYear(), now.getMonth() + 1, now.getDate()]
    .map((part) => String(part).padStart(2, "0")).join("-");
  lines.splice(unreleased + 1, 0, "", `## [${version}] - ${date}`);
  return lines.join(newline);
}

function main([mode, version, ...extra]) {
  if (mode === "check" && version === undefined) {
    const current = check(releaseFiles());
    if (process.env.GITHUB_REF_TYPE === "tag" && process.env.GITHUB_REF_NAME !== `v${current}`) {
      throw new Error(`tag ${process.env.GITHUB_REF_NAME ?? "(missing)"} disagrees with the tree's version ${current}`);
    }
    if (process.env.GITHUB_OUTPUT) {
      appendFileSync(process.env.GITHUB_OUTPUT, `prerelease=${current.includes("-rc.")}\n`);
    }
    console.log(`versions agree: ${current}`);
    if (process.env.GITHUB_REF_TYPE === "tag") console.log(`tag matches: v${current}`);
    return;
  }
  if (mode !== "bump" || extra.length || !versionPattern.test(version)) {
    throw new Error("usage: dev/bump.sh <X.Y.Z or X.Y.Z-rc.N>");
  }

  const files = releaseFiles();
  check(files);
  const updates = files.map(({ path, update }) => [path, update(version)]);
  if (!version.includes("-rc.")) {
    updates.push(["CHANGELOG.md", stampChangelog(readFileSync("CHANGELOG.md", "utf8"), version)]);
  }
  for (const [path, contents] of updates) writeFileSync(path, contents);
  check(releaseFiles());
  console.log(`bumped to ${version} — review the diff before committing and tagging v${version}`);
}

try {
  main(process.argv.slice(2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
