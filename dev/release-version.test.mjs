import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const source = fileURLToPath(new URL("../", import.meta.url));
const files = [
  "dev/bump.sh", "dev/check-version.sh", "dev/release-version.mjs", "package.json", "package-lock.json",
  "pnpm-lock.yaml", "src-tauri/tauri.conf.json", "src-tauri/Cargo.toml", "src-tauri/Cargo.lock",
  "crates/k7s-core/Cargo.toml", "crates/k7s-core/Cargo.lock", "crates/k7s-gpui/Cargo.toml", "crates/k7s-gpui/Cargo.lock",
];
const initialChangelog = "# Changelog\n\n## [Unreleased]\n\n- Keep these notes.\n\n## [0.6.0] - 2026-08-18\n\n- Earlier release.\n";

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), "k7s-release-test-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  for (const file of files) {
    mkdirSync(dirname(join(cwd, file)), { recursive: true });
    cpSync(join(source, file), join(cwd, file));
  }
  writeFileSync(join(cwd, "CHANGELOG.md"), initialChangelog);
  return cwd;
}

function run(cwd, script, args = [], extraEnv = {}) {
  return spawnSync("bash", [script, ...args], {
    cwd,
    encoding: "utf-8",
    env: { ...process.env, GITHUB_REF_TYPE: "", GITHUB_REF_NAME: "", GITHUB_OUTPUT: "", ...extraEnv },
  });
}

function expectTag(cwd, version, prerelease) {
  const output = join(cwd, "github-output");
  writeFileSync(output, "");
  const check = run(cwd, "dev/check-version.sh", [], {
    GITHUB_REF_TYPE: "tag", GITHUB_REF_NAME: `v${version}`, GITHUB_OUTPUT: output,
  });
  assert.equal(check.status, 0, check.stderr);
  assert.equal(readFileSync(output, "utf8"), `prerelease=${prerelease}\n`);
}

test("two RCs and a stable cut update local package versions and preserve final release notes", (t) => {
  const cwd = fixture(t);
  const changelog = join(cwd, "CHANGELOG.md");
  for (const version of ["4.23.11-rc.1", "4.23.11-rc.2"]) {
    const bump = run(cwd, "dev/bump.sh", [version]);
    assert.equal(bump.status, 0, bump.stderr);
    expectTag(cwd, version, true);
    assert.equal(readFileSync(changelog, "utf8"), initialChangelog);
  }
  for (let i = 0; i < 2; i++) {
    const bump = run(cwd, "dev/bump.sh", ["4.23.11"]);
    assert.equal(bump.status, 0, bump.stderr);
  }
  expectTag(cwd, "4.23.11", false);
  assert.match(readFileSync(changelog, "utf8"), /## \[4\.23\.11\] - \d{4}-\d{2}-\d{2}\n\n- Keep these notes\./);
  assert.equal(readFileSync(changelog, "utf8").match(/^## \[4\.23\.11\]/gm).length, 1);
  assert.equal(readFileSync(join(cwd, "pnpm-lock.yaml"), "utf8"), readFileSync(join(source, "pnpm-lock.yaml"), "utf8"));
});

test("a mismatched tag and stale Cargo lock fail the release gate", (t) => {
  const cwd = fixture(t);
  const output = join(cwd, "github-output");
  writeFileSync(output, "");
  const mismatch = run(cwd, "dev/check-version.sh", [], {
    GITHUB_REF_TYPE: "tag", GITHUB_REF_NAME: "v4.23.11-rc.2", GITHUB_OUTPUT: output,
  });
  assert.equal(mismatch.status, 1);
  assert.match(mismatch.stderr, /tag v4\.23\.11-rc\.2 disagrees/);
  assert.equal(readFileSync(output, "utf8"), "");

  const lock = join(cwd, "src-tauri/Cargo.lock");
  writeFileSync(lock, readFileSync(lock, "utf8").replace(/(name = "k7s-core"\nversion = ")[^"]+/, "$1wrong"));
  const stale = run(cwd, "dev/check-version.sh");
  assert.equal(stale.status, 1);
  assert.match(stale.stderr, /src-tauri\/Cargo\.lock has version 'wrong'/);
});

test("invalid prerelease versions fail before editing files", (t) => {
  const cwd = fixture(t);
  for (const version of ["v4.23.11", "4.23.11-rc", "4.23.11-rc.02", "4.23.11-beta.1"]) {
    assert.equal(run(cwd, "dev/bump.sh", [version]).status, 1);
  }
  assert.equal(readFileSync(join(cwd, "package.json"), "utf8"), readFileSync(join(source, "package.json"), "utf8"));
});
