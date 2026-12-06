import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { artifactNames } from "./release-plan";
import { verifyReleaseArtifacts } from "./release-artifacts";

const state = vi.hoisted(() => ({ root: "", command: vi.fn(), optionalRelease: vi.fn<() => { isDraft: boolean; body: string } | null>() }));
vi.mock("./release-common", () => ({
  get root() { return state.root; }, command: state.command, optionalRelease: state.optionalRelease,
  configuration: () => ({ config: { version: "1.4.0", productName: "Jarvis", plugins: { updater: { pubkey: "test-public-key" } } } }),
}));
vi.mock("./release-artifacts", () => ({ verifyReleaseArtifacts: vi.fn() }));
const target = "aarch64-apple-darwin";
const originalArgv = process.argv;
const originalExit = process.exitCode;
const sha = "c".repeat(40);
const signingIdentity = "a".repeat(40);
let bundle: string;
beforeEach(() => {
  vi.resetModules();
  state.root = mkdtempSync(path.join(tmpdir(), "jarvis-macos-release-"));
  bundle = path.join(state.root, "src-tauri/target", target, "release/bundle");
  mkdirSync(path.join(bundle, "macos/Jarvis.app"), { recursive: true });
  mkdirSync(path.join(bundle, "dmg"), { recursive: true });
  writeFileSync(path.join(bundle, "macos/Jarvis.app.tar.gz"), "signed-app");
  writeFileSync(path.join(bundle, "macos/jarvis.app.tar.gz.sig"), "signature");
  writeFileSync(path.join(bundle, "dmg/Jarvis_1.4.0_aarch64.dmg"), "dmg-installer");
  state.command.mockReset().mockImplementation(program => program === "openssl" ? `sha1 Fingerprint=${signingIdentity}` : sha);
  state.optionalRelease.mockReset().mockReturnValue(null);
  vi.mocked(verifyReleaseArtifacts).mockReset();
  vi.stubEnv("RELEASE_TARGET", target);
  vi.stubEnv("RELEASE_TAG", "");
  vi.stubEnv("RELEASE_SHA", sha);
  vi.stubEnv("RELEASE_PUBLISH", "false");
  vi.stubEnv("RELEASE_SELECTION", undefined);
  vi.stubEnv("APPLE_SIGNING_IDENTITY", signingIdentity);
  vi.spyOn(console, "info").mockImplementation(() => {});
  vi.spyOn(console, "error").mockImplementation(() => {});
  process.argv = ["bun", "scripts/release-ci.ts", "stage"];
  process.exitCode = 0;
});
afterEach(() => {
  process.argv = originalArgv; process.exitCode = originalExit;
  vi.unstubAllEnvs(); vi.restoreAllMocks();
  rmSync(state.root, { recursive: true, force: true });
});

it("stages the signed Mac installer and updater for the validated commit", async () => {
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  const output = path.join(state.root, "release-artifacts");
  const names = artifactNames("1.4.0");
  expect(readFileSync(path.join(output, names.archive), "utf8")).toBe("signed-app");
  expect(readFileSync(path.join(output, names.signature), "utf8")).toBe("signature");
  expect(readFileSync(path.join(output, names.dmg), "utf8")).toBe("dmg-installer");
  expect(JSON.parse(readFileSync(path.join(output, `build-${target}.json`), "utf8"))).toEqual({ version: "1.4.0", sha, target });
  expect(verifyReleaseArtifacts).toHaveBeenCalledWith(output, "1.4.0", sha, "test-public-key");
  expect(state.command).toHaveBeenCalledWith("codesign", ["--verify", "--deep", "--strict", path.join(bundle, "macos/Jarvis.app")]);
  expect(state.command).toHaveBeenCalledWith("codesign", ["--verify", "--strict", path.join(bundle, "dmg/Jarvis_1.4.0_aarch64.dmg")]);
});

it.each(["signature", "ambiguous", "missing-dmg", "other-identity"])("rejects incomplete or unexpected Mac artifacts: %s", async failure => {
  if (failure === "signature") rmSync(path.join(bundle, "macos/jarvis.app.tar.gz.sig"));
  if (failure === "ambiguous") writeFileSync(path.join(bundle, "dmg/Jarvis_1.4.0_other.dmg"), "other");
  if (failure === "missing-dmg") rmSync(path.join(bundle, "dmg/Jarvis_1.4.0_aarch64.dmg"));
  if (failure === "other-identity") vi.stubEnv("APPLE_SIGNING_IDENTITY", "b".repeat(40));
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(verifyReleaseArtifacts).not.toHaveBeenCalled();
});

it.each(["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"])("rejects other build targets before staging: %s", async otherTarget => {
  vi.stubEnv("RELEASE_TARGET", otherTarget);
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(verifyReleaseArtifacts).not.toHaveBeenCalled();
  expect(existsSync(path.join(state.root, "release-artifacts"))).toBe(false);
});

function preparePublication(contents: string, taggedSha = sha) {
  vi.stubEnv("RELEASE_TAG", "v1.4.0");
  vi.stubEnv("RELEASE_PUBLISH", "true");
  vi.stubEnv("GITHUB_REPOSITORY", "paulovnas/mutira");
  vi.stubEnv("GITHUB_REF", "refs/heads/main");
  vi.stubEnv("GITHUB_OUTPUT", path.join(state.root, "output"));
  state.command.mockImplementation((program: string, args: string[]) => {
    if (program === "git" && ["cat-file", "for-each-ref"].includes(args[0])) return contents;
    if (program === "git" && args[0] === "rev-parse") return args[1] === "HEAD" ? sha : taggedSha;
    if (program === "openssl") return `sha1 Fingerprint=${signingIdentity}`;
    return "";
  });
  process.argv[2] = "prepare";
}

it("prepares the selected tag using the current launcher's exact-commit validation contract", async () => {
  preparePublication(`Jarvis 1.4.0\n\nNotas.\n\nJarvis-Local-Checks-v1: ${sha}\n`);
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  expect(state.command).toHaveBeenCalledWith("git", ["merge-base", "--is-ancestor", sha, "HEAD"], true);
  expect(state.command).toHaveBeenCalledWith("git", ["checkout", "--detach", sha]);
  expect(readFileSync(path.join(state.root, "output"), "utf8")).toBe(`sha=${sha}\nversion=1.4.0\n`);
  expect(JSON.parse(readFileSync(path.join(state.root, "release-artifacts/installed-release.json"), "utf8"))).toEqual({ version: "1.4.0", notes: "Notas." });
});

it("packages all tag notes before a build and excludes the validation trailer", async () => {
  const notes = "## Novidades\n\n- Modal automática.\n\n## Correções\n\n- Disponível offline.";
  preparePublication(`Jarvis 1.4.0\n\n${notes}\n\nJarvis-Local-Checks-v1: ${sha}\n`);
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  expect(JSON.parse(readFileSync(path.join(state.root, "release-artifacts/installed-release.json"), "utf8"))).toEqual({ version: "1.4.0", notes });
  expect(state.command.mock.calls.some(([program]) => program === "gh")).toBe(false);
  vi.resetModules();
  process.argv[2] = "stage";
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  expect(JSON.parse(readFileSync(path.join(state.root, "release-artifacts/installed-release.json"), "utf8"))).toEqual({ version: "1.4.0", notes });
});

it("clears stale release notes when validating an untagged development build", async () => {
  const file = path.join(state.root, "release-artifacts/installed-release.json");
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(file, JSON.stringify({ version: "1.4.0", notes: "Notas antigas." }));
  vi.stubEnv("GITHUB_REPOSITORY", "paulovnas/mutira");
  vi.stubEnv("GITHUB_REF", "refs/heads/main");
  process.argv[2] = "prepare";
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  expect(JSON.parse(readFileSync(file, "utf8"))).toBeNull();
});

it("packages a validated legacy empty-note tag without generating different notes", async () => {
  preparePublication(`Jarvis 1.4.0\n\n\n\nJarvis-Local-Checks-v1: ${sha}\n`);
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  expect(JSON.parse(readFileSync(path.join(state.root, "release-artifacts/installed-release.json"), "utf8"))).toEqual({ version: "1.4.0", notes: "" });
});

it.each(["missing", "different-validation", "different-tag"])("rejects an unvalidated or mismatched source before producing build outputs: %s", async reason => {
  const validation = reason === "missing" ? "" : `\n\nJarvis-Local-Checks-v1: ${reason === "different-validation" ? "d".repeat(40) : sha}`;
  preparePublication(`Jarvis 1.4.0\n\nNotas.${validation}\n`, reason === "different-tag" ? "e".repeat(40) : sha);
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(verifyReleaseArtifacts).not.toHaveBeenCalled();
  expect(existsSync(path.join(state.root, "release-artifacts/installed-release.json"))).toBe(false);
  expect(state.command.mock.calls.some(([program]) => program === "gh")).toBe(false);
});

function publicationWithNotes(notes: string, extraAssets: { name: string; size: number }[] = []) {
  preparePublication(`Jarvis 1.4.0\n\n${notes}\n\nJarvis-Local-Checks-v1: ${sha}\n`);
  process.argv[2] = "publish";
  const output = path.join(state.root, "release-artifacts");
  mkdirSync(output, { recursive: true });
  writeFileSync(path.join(output, "installed-release.json"), JSON.stringify({ version: "1.4.0", notes }));
  vi.mocked(verifyReleaseArtifacts).mockImplementation((directory, version) => {
    const names = artifactNames(version);
    for (const name of names.names) writeFileSync(path.join(directory, name), "artifact");
    return { version, archive: names.archive, signature: "signature", names: names.names };
  });
  state.optionalRelease.mockReturnValue({ isDraft: true, body: notes });
  const original = state.command.getMockImplementation()!;
  state.command.mockImplementation((program: string, args: string[]) => {
    if (program === "gh" && args[0] === "release" && args[1] === "view") {
      const upload = state.command.mock.calls.find(([tool, input]) => tool === "gh" && (input as string[])[1] === "upload");
      const files = (upload?.[1] as string[] | undefined)?.filter(file => file.startsWith(`${output}${path.sep}`)) ?? [];
      return JSON.stringify({ isDraft: true, assets: [...files.map(file => ({ name: path.basename(file), size: statSync(file).size })), ...extraAssets] });
    }
    return original(program, args);
  });
  return output;
}

it.each(["## Novidades\n\n- Alteração completa.\n\n## Correções\n\n- Última correção.", ""])("publishes canonical notes unchanged in the draft and every updater manifest: %j", async notes => {
  const output = publicationWithNotes(notes);
  state.optionalRelease.mockReturnValueOnce(null);
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  expect(state.command).toHaveBeenCalledWith("gh", ["release", "create", "v1.4.0", "--repo", "paulovnas/mutira", "--verify-tag", "--draft", "--title", "Jarvis 1.4.0", "--notes-file", path.join(output, "notes.md")]);
  expect(readFileSync(path.join(output, "notes.md"), "utf8")).toBe(notes);
  for (const platform of ["latest.json", "latest-darwin-aarch64.json"]) {
    expect(JSON.parse(readFileSync(path.join(output, platform), "utf8")).notes).toBe(notes);
  }
  expect(verifyReleaseArtifacts).toHaveBeenCalledTimes(1);
  expect(state.command.mock.calls.some(([, args]) => (args as string[]).includes("--generate-notes"))).toBe(false);
  expect(state.command).toHaveBeenCalledWith("gh", ["release", "edit", "v1.4.0", "--repo", "paulovnas/mutira", "--draft=false", "--latest=true"]);
});

it("verifies and uploads only macOS packages and updater manifests by default", async () => {
  const output = publicationWithNotes("Somente macOS.");
  await import("./release-ci");
  expect(process.exitCode).toBe(0);
  expect(verifyReleaseArtifacts).toHaveBeenCalledTimes(1);
  expect(verifyReleaseArtifacts).toHaveBeenCalledWith(output, "1.4.0", sha, "test-public-key");
  expect(Object.keys(JSON.parse(readFileSync(path.join(output, "latest.json"), "utf8")).platforms)).toEqual(["darwin-aarch64"]);
  expect(Object.keys(JSON.parse(readFileSync(path.join(output, "latest-darwin-aarch64.json"), "utf8")).platforms)).toEqual(["darwin-aarch64"]);
  expect(readdirSync(output).some(name => /windows|linux|\.exe|\.deb|\.AppImage/.test(name))).toBe(false);
  expect(state.command).toHaveBeenCalledWith("gh", ["release", "upload", "v1.4.0", "--repo", "paulovnas/mutira", "--clobber", ...[...artifactNames("1.4.0").names, "latest.json", "latest-darwin-aarch64.json"].map(name => path.join(output, name))]);
  expect(state.command).toHaveBeenCalledWith("gh", ["release", "edit", "v1.4.0", "--repo", "paulovnas/mutira", "--draft=false", "--latest=true"]);
});

it.each(["Jarvis_1.4.0_x86_64-pc-windows-msvc-setup.exe", "latest-linux-x86_64.json"])("keeps a macOS-only draft private when it contains an unselected asset: %s", async name => {
  publicationWithNotes("Somente macOS.", [{ name, size: 100 }]);
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(state.command.mock.calls.some(([program, args]) => program === "gh" && (args as string[])[1] === "edit")).toBe(false);
  expect(console.error).toHaveBeenCalledWith(expect.stringContaining("fora da publicação macOS"));
});

it("keeps the release private when the signed Mac package is unavailable", async () => {
  publicationWithNotes("Somente macOS.");
  vi.mocked(verifyReleaseArtifacts).mockImplementationOnce(() => { throw new Error("Mac package missing"); });
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(state.command.mock.calls.some(([program]) => program === "gh")).toBe(false);
});

it.each(["all", "macos-linux", "unknown"])("rejects other release selections before checkout: %s", async selection => {
  preparePublication(`Jarvis 1.4.0\n\nNotas.\n\nJarvis-Local-Checks-v1: ${sha}\n`);
  vi.stubEnv("RELEASE_SELECTION", selection);
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(state.command).not.toHaveBeenCalled();
  expect(existsSync(path.join(state.root, "release-artifacts"))).toBe(false);
});

it.each(["missing", "different-version", "different-notes", "edited-draft"])("keeps the release private when the canonical notes disagree with the package: %s", async reason => {
  const output = publicationWithNotes("Notas originais.");
  const file = path.join(output, "installed-release.json");
  if (reason === "missing") rmSync(file);
  if (reason === "different-version") writeFileSync(file, JSON.stringify({ version: "1.5.0", notes: "Notas originais." }));
  if (reason === "different-notes") writeFileSync(file, JSON.stringify({ version: "1.4.0", notes: "Notas diferentes." }));
  if (reason === "edited-draft") state.optionalRelease.mockReturnValue({ isDraft: true, body: "Notas diferentes." });
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(state.command.mock.calls.some(([program, args]) => program === "gh" && ["upload", "edit"].includes((args as string[])[1]))).toBe(false);
});

it("cannot bypass local validation by invoking publication directly", async () => {
  preparePublication("Jarvis 1.4.0\n\nNotas.\n");
  process.argv[2] = "publish";
  await import("./release-ci");
  expect(process.exitCode).toBe(1);
  expect(verifyReleaseArtifacts).not.toHaveBeenCalled();
  expect(state.command.mock.calls.some(([program]) => program === "gh")).toBe(false);
});
