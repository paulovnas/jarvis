import { execFile, execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { constants } from "node:fs";
import { access, chmod, mkdir, mkdtemp, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";

// Universal macOS release used by OpenBot. Keep the vendor's executable signature.
const version = "0.69.1";
const tag = `cua-driver-rs-v${version}`;
const asset = `cua-driver-rs-${version}-darwin-universal-binary.tar.gz`;
const checksums = {
  archive: "c939810611df5f59b8c6eea485785856437cc727dceec588a97eab3794b5e76d",
  binary: "df37ce1c8aa5c4bf2030aa3f5604a2721650a2cb03705bf794da13752b556d1b",
  license: "c0779290c1d4783169aa3dbfb55feb505e563ef8a004bbf55298ceffcfbda8d9",
};

async function sha256(path: string) {
  return createHash("sha256").update(await readFile(path)).digest("hex");
}

async function download(url: string, output: string) {
  await promisify(execFile)("/usr/bin/curl", [
    "--fail", "--silent", "--show-error", "--location", "--retry", "2",
    "--max-time", "60", "--output", output, url,
  ]);
}

export async function prepareCuaDriver(projectRoot: string) {
  const resources = join(projectRoot, "src-tauri", "resources");
  const destination = join(resources, "cua-driver");
  try {
    const binary = join(destination, "cua-driver");
    await access(binary, constants.X_OK);
    if (await sha256(binary) === checksums.binary &&
        await sha256(join(destination, "LICENSE.md")) === checksums.license) return;
  } catch {
    // An absent or incomplete resource is installed below.
  }

  await mkdir(resources, { recursive: true });
  const staging = await mkdtemp(join(resources, ".cua-driver-"));
  try {
    const archive = join(staging, asset);
    const license = join(staging, "LICENSE.md");
    const downloads = await Promise.allSettled([
      download(`https://github.com/trycua/cua/releases/download/${tag}/${asset}`, archive),
      download(`https://raw.githubusercontent.com/trycua/cua/${tag}/LICENSE.md`, license),
    ]);
    const failed = downloads.find(result => result.status === "rejected");
    if (failed) throw failed.reason;
    if (await sha256(archive) !== checksums.archive || await sha256(license) !== checksums.license) {
      throw new Error("Os arquivos baixados do cua-driver não correspondem à versão esperada.");
    }
    const binary = join(staging, "cua-driver");
    await writeFile(binary, execFileSync("/usr/bin/tar", ["-xOf", archive, "cua-driver"], { maxBuffer: 64 * 1024 * 1024 }));
    if (await sha256(binary) !== checksums.binary) throw new Error("O executável do cua-driver não corresponde à versão esperada.");
    await chmod(binary, 0o755);
    await mkdir(destination, { recursive: true });
    await rename(license, join(destination, "LICENSE.md"));
    await rename(binary, join(destination, "cua-driver"));
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}
