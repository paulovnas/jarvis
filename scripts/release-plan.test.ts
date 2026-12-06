import { expect, it } from "vitest";
import { artifactNames, localValidationTrailer, notesFromTag, parseReleaseArguments, releaseManifest, releaseVersion, replaceCargoVersion, requireLocalValidation, validateCIRequest } from "./release-plan";

it("publishes the Apple Silicon DMG and signed updater using the existing manifest format", () => {
  const version = "2.0.8-beta";
  const { archive, names } = artifactNames(version);
  expect(names).toEqual([
    "Jarvis_2.0.8-beta_aarch64-apple-darwin.dmg",
    "Jarvis_2.0.8-beta_aarch64-apple-darwin.app.tar.gz",
    "Jarvis_2.0.8-beta_aarch64-apple-darwin.app.tar.gz.sig",
  ]);
  const date = new Date("2026-12-04T12:00:00Z");
  expect(releaseManifest(version, archive, " signature\n", "Notas", date)).toEqual({
    version,
    notes: "Notas",
    pub_date: date.toISOString(),
    platforms: {
      "darwin-aarch64": {
        signature: "signature",
        url: "https://github.com/paulovnas/mutira/releases/download/v2.0.8-beta/Jarvis_2.0.8-beta_aarch64-apple-darwin.app.tar.gz",
      },
    },
  });
  expect(() => releaseManifest(version, archive, " ", "Notas")).toThrow("Assinatura");
});

it("keeps publication restricted to the official main and explicit version tags", () => {
  expect(() => validateCIRequest("paulovnas/mutira", "refs/heads/main", "", false)).not.toThrow();
  expect(() => validateCIRequest("paulovnas/mutira", "refs/heads/main", "v0.8.3-beta.1", true)).not.toThrow();
  expect(() => validateCIRequest("paulovnas/mutira", "refs/heads/main", "v0.8.4-beta", true)).not.toThrow();
  for (const ref of ["refs/heads/feature", "refs/pull/1/merge", "refs/tags/v0.8.3", undefined]) expect(() => validateCIRequest("paulovnas/mutira", ref, "v0.8.3", true)).toThrow();
  for (const repository of ["fork/mutira", "paulovnas/jarvis"]) expect(() => validateCIRequest(repository, "refs/heads/main", "v0.8.3", true)).toThrow();
  for (const tag of ["", "main", "v../main", "v0.8.3\ninjected", "v0.8.3+build", "--help"]) expect(() => validateCIRequest("paulovnas/mutira", "refs/heads/main", tag, true)).toThrow();
});

it("parses launcher options without allowing ambiguous or unsupported release targets", () => {
  expect(parseReleaseArguments(["0.8.3-beta.1", "--notes-file", "/a path/notes.md", "--dry-run"])).toEqual({ version: "0.8.3-beta.1", notesFile: "/a path/notes.md", dryRun: true });
  expect(parseReleaseArguments(["2.0.0", "--target", "aarch64-apple-darwin"])).toEqual(parseReleaseArguments(["2.0.0"]));
  for (const target of ["macos-linux", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "universal-apple-darwin"]) {
    expect(() => parseReleaseArguments(["2.0.8", "--target", target])).toThrow("apenas macOS Apple Silicon");
  }
  for (const options of [["--notes-file"], ["--notes-file", "--dry-run"], ["--target"], ["--target", "aarch64-apple-darwin", "--target", "aarch64-apple-darwin"], ["--dry-run", "--dry-run"], ["--force"]]) expect(() => parseReleaseArguments(["0.8.3", ...options])).toThrow();
  expect(notesFromTag("Jarvis 0.8.3\n\nNotas em português.\n", "0.8.3")).toBe("Notas em português.");
  expect(notesFromTag("Jarvis 0.8.3\n", "0.8.3")).toBe("");
  expect(() => notesFromTag("Jarvis 0.8.2\nNotas", "0.8.3")).toThrow();
});

it("binds local validation to the exact SHA and excludes its trailer from public notes", () => {
  const sha = "a".repeat(40);
  const contents = `Jarvis 1.8.3\n\nNotas em português.\n\n${localValidationTrailer}${sha}\n`;
  expect(() => requireLocalValidation(contents, sha)).not.toThrow();
  expect(notesFromTag(contents, "1.8.3")).toBe("Notas em português.");
  expect(notesFromTag(`Jarvis 1.8.3\n\n\n\n${localValidationTrailer}${sha}\n`, "1.8.3")).toBe("");
  expect(() => requireLocalValidation(contents, "b".repeat(40))).toThrow("checks locais");
  expect(() => requireLocalValidation(`Jarvis 1.8.3\n\nNotas.\n`, sha)).toThrow("checks locais");
  expect(() => requireLocalValidation(contents, "invalid")).toThrow("checks locais");
});

it("aceita a primeira publicação e versões posteriores sem permitir downgrade ou tags ambíguas", () => {
  expect(releaseVersion("0.8.4-beta", "0.8.3-beta.1")).toBe("0.8.4-beta");
  expect(releaseVersion("0.8.5-beta", "0.8.4-beta")).toBe("0.8.5-beta");
  expect(() => releaseVersion("0.8.3-beta", "0.8.3-beta.1")).toThrow("menor");
  expect(releaseVersion("0.8.0-beta.1", "0.8.0-beta.1")).toBe("0.8.0-beta.1");
  expect(releaseVersion("0.8.0-beta.10", "0.8.0-beta.2")).toBe("0.8.0-beta.10");
  expect(releaseVersion("0.8.0", "0.8.0-beta.10")).toBe("0.8.0");
  for (const invalid of ["0.7.0", "v0.8.1", "0.8", "0.8.1+build", "../../tag"]) expect(() => releaseVersion(invalid, "0.8.0")).toThrow();
});

it("altera somente a versão do pacote Jarvis no Cargo e mantém dependências intactas", () => {
  const contents = '[package]\nname = "jarvis"\nversion = "0.1.0"\n\n[dependencies]\nserde = "1"\n';
  expect(replaceCargoVersion(contents, "0.8.0-beta.1")).toContain('version = "0.8.0-beta.1"');
  expect(replaceCargoVersion(contents, "0.8.0-beta.1")).toContain('serde = "1"');
  const windowsContents = contents.replaceAll("\n", "\r\n");
  expect(replaceCargoVersion(windowsContents, "0.8.0-beta.1")).toBe(windowsContents.replace('version = "0.1.0"', 'version = "0.8.0-beta.1"'));
  const lock = '[[package]]\nname = "other"\nversion = "0.1.0"\n\n[[package]]\nname = "jarvis"\nversion = "0.1.0"\n';
  expect(replaceCargoVersion(lock, "0.8.0-beta.1", true)).toBe('[[package]]\nname = "other"\nversion = "0.1.0"\n\n[[package]]\nname = "jarvis"\nversion = "0.8.0-beta.1"\n');
  const windowsLock = lock.replaceAll("\n", "\r\n");
  expect(replaceCargoVersion(windowsLock, "0.8.0-beta.1", true)).toBe(windowsLock.replace('name = "jarvis"\r\nversion = "0.1.0"', 'name = "jarvis"\r\nversion = "0.8.0-beta.1"'));
});
