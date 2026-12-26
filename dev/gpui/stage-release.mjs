import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { constants, createReadStream } from "node:fs";
import { copyFile, mkdir, readdir, lstat, writeFile } from "node:fs/promises";
import { basename, join } from "node:path";
import { fileURLToPath } from "node:url";

async function singleFile(dir, suffix) {
  const files = (await readdir(dir, { withFileTypes: true }))
    .filter((entry) => entry.isFile() && entry.name.endsWith(suffix));
  if (files.length !== 1) {
    throw new Error(`expected one ${suffix} file in ${dir}, found ${files.length}`);
  }
  return join(dir, files[0].name);
}

async function stage(source, dest, name = basename(source)) {
  const info = await lstat(source);
  if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(name) || !info.isFile() || !info.size) {
    throw new Error(`invalid release asset: ${source}`);
  }
  await copyFile(source, join(dest, name), constants.COPYFILE_EXCL);
}

async function checksum(path) {
  const hash = createHash("sha256");
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return hash.digest("hex");
}

async function main([source, dest, tag, repo, signed, ...extra]) {
  if (!source || !dest || !/^v\d+\.\d+\.\d+(?:-rc\.\d+)?$/.test(tag) ||
      !/^[\w.-]+\/[\w.-]+$/.test(repo) || !["true", "false"].includes(signed) || extra.length) {
    throw new Error("usage: stage-release.mjs <artifacts> <output> <vVERSION> <owner/repo> <true|false>");
  }

  const mac = join(source, "gpui-package-macos-aarch64");
  const windows = join(source, "gpui-package-windows-x86_64");
  const linux = join(source, "gpui-package-linux-x86_64");
  const installer = await singleFile(windows, ".exe");
  const appimage = await singleFile(linux, ".AppImage");
  const version = tag.slice(1);
  if (basename(installer) !== `k7s-gpui_${version}_x64-setup.exe` ||
      basename(appimage) !== `k7s-gpui_${version}_x86_64.AppImage`) {
    throw new Error(`installer or AppImage filename does not match ${tag}`);
  }
  await mkdir(dest);
  await stage(await singleFile(mac, ".zip"), dest, "k7s-gpui-macos-arm64.zip");
  await stage(installer, dest);
  await stage(appimage, dest);

  if (signed === "true") {
    const macUpdate = await singleFile(mac, ".app.tar.gz");
    const macName = "k7s-gpui-macos-arm64.app.tar.gz";
    await stage(macUpdate, dest, macName);
    await stage(`${macUpdate}.sig`, dest, `${macName}.sig`);
    await stage(`${installer}.sig`, dest);
    await stage(`${appimage}.sig`, dest);
    execFileSync(process.execPath, [
      fileURLToPath(new URL("../updater-manifest.mjs", import.meta.url)),
      "--version", version, "--tag", tag, "--repo", repo, "--sig-dir", dest,
      "--map", `macos-aarch64:app=${macName}`,
      "--map", `windows-x86_64:nsis=${basename(installer)}`,
      "--map", `linux-x86_64:appimage=${basename(appimage)}`,
      "-o", join(dest, "gpui-latest.json"),
    ], { stdio: "inherit" });
  }

  const files = (await readdir(dest)).sort();
  const sums = await Promise.all(files.map(async (file) => `${await checksum(join(dest, file))}  ${file}\n`));
  await writeFile(join(dest, "SHA256SUMS"), sums.join(""));
}

try {
  await main(process.argv.slice(2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
