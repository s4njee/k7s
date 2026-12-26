import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = fileURLToPath(new URL("./stage-release.mjs", import.meta.url));
const tag = "v0.7.0-rc.1";
const installer = "k7s-gpui_0.7.0-rc.1_x64-setup.exe";
const appimage = "k7s-gpui_0.7.0-rc.1_x86_64.AppImage";
const paths = {
  zip: "gpui-package-macos-aarch64/k7s-gpui-macos-arm64.zip",
  macUpdate: "gpui-package-macos-aarch64/k7s GPUI.app.tar.gz",
  windows: `gpui-package-windows-x86_64/${installer}`,
  linux: `gpui-package-linux-x86_64/${appimage}`,
};

function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), "k7s-release-assets-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  for (const path of Object.values(paths)) {
    mkdirSync(dirname(join(cwd, path)), { recursive: true });
    writeFileSync(join(cwd, path), path);
    if (path !== paths.zip) writeFileSync(join(cwd, `${path}.sig`), `fixture signature for ${path}`);
  }
  const out = join(cwd, "staged");
  return {
    cwd,
    out,
    run: (signed) => spawnSync(process.execPath, [script, cwd, out, tag, "example/k7s", String(signed)], {
      encoding: "utf8",
    }),
  };
}

function verifyChecksums(out) {
  const files = readdirSync(out).filter((file) => file !== "SHA256SUMS").sort();
  const expected = files.map((file) => {
    const hash = createHash("sha256").update(readFileSync(join(out, file))).digest("hex");
    return `${hash}  ${file}\n`;
  });
  assert.equal(readFileSync(join(out, "SHA256SUMS"), "utf8"), expected.join(""));
}

test("stages the three GPUI downloads and checksums for a manual-install RC", (t) => {
  const { out, run } = fixture(t);
  const result = run(false);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(readdirSync(out).sort(), ["SHA256SUMS", "k7s-gpui-macos-arm64.zip", installer, appimage].sort());
  verifyChecksums(out);
});

test("signed staging names refer to the actual payload and its matching signature", (t) => {
  const { cwd, out, run } = fixture(t);
  const result = run(true);
  assert.equal(result.status, 0, result.stderr);
  const manifest = JSON.parse(readFileSync(join(out, "gpui-latest.json"), "utf8"));
  assert.equal(manifest.version, tag.slice(1));
  const platforms = [
    ["macos-aarch64", "app", "k7s-gpui-macos-arm64.app.tar.gz", paths.macUpdate],
    ["windows-x86_64", "nsis", installer, paths.windows],
    ["linux-x86_64", "appimage", appimage, paths.linux],
  ];
  assert.deepEqual(Object.keys(manifest.platforms).sort(), platforms.map(([target]) => target).sort());
  for (const [target, format, file, source] of platforms) {
    assert.deepEqual(manifest.platforms[target], {
      format,
      url: `https://github.com/example/k7s/releases/download/${tag}/${file}`,
      signature: readFileSync(join(cwd, `${source}.sig`), "utf8"),
    });
    assert.deepEqual(readFileSync(join(out, file)), readFileSync(join(cwd, source)));
    assert.deepEqual(readFileSync(join(out, `${file}.sig`)), readFileSync(join(cwd, `${source}.sig`)));
  }
  verifyChecksums(out);
});

test("rejects a missing native package", (t) => {
  const { cwd, run } = fixture(t);
  rmSync(join(cwd, paths.linux));
  const result = run(false);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /expected one \.AppImage file/);
});

test("rejects an ambiguous native package", (t) => {
  const { cwd, run } = fixture(t);
  writeFileSync(join(cwd, dirname(paths.windows), "extra.exe"), "duplicate");
  const result = run(false);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /expected one \.exe file/);
});

test("rejects an installer from a different version", (t) => {
  const { cwd, run } = fixture(t);
  renameSync(join(cwd, paths.windows), join(cwd, dirname(paths.windows), "k7s-gpui_0.6.0_x64-setup.exe"));
  const result = run(false);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /filename does not match/);
});

test("rejects a missing updater signature", (t) => {
  const { cwd, run } = fixture(t);
  rmSync(join(cwd, `${paths.macUpdate}.sig`));
  const result = run(true);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /ENOENT.*\.app\.tar\.gz\.sig/);
});
