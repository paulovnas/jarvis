import { compare, parse, valid } from "semver";

export const RELEASE_REPOSITORY = "paulovnas/jarvis";
export const localValidationTrailer = "Jarvis-Local-Checks-v1: ";
export const releaseTarget = "aarch64-apple-darwin";
export const releasePlatform = "darwin-aarch64";

export function artifactNames(version: string) {
  const prefix = `Jarvis_${version}_${releaseTarget}`;
  const dmg = `${prefix}.dmg`;
  const archive = `${prefix}.app.tar.gz`;
  const signature = `${archive}.sig`;
  return { dmg, archive, signature, names: [dmg, archive, signature] };
}
export function parseReleaseArguments(args: string[]) {
  const result = { version: args[0], dryRun: false, notesFile: undefined as string | undefined };
  const seen = new Set<string>();
  for (let i = 1; i < args.length; i++) {
    const arg = args[i];
    if (seen.has(arg)) throw new Error(`Opção repetida: ${arg}.`);
    seen.add(arg);
    if (arg === "--dry-run") { result.dryRun = true; continue; }
    if (arg === "--notes-file" && args[i + 1] && !args[i + 1].startsWith("--")) { result.notesFile = args[++i]; continue; }
    if (arg === "--target") {
      if (args[++i] !== releaseTarget) throw new Error("As releases aceitam apenas macOS Apple Silicon (aarch64-apple-darwin).");
      continue;
    }
    throw new Error(`Opção inválida: ${arg}. Use --help.`);
  }
  return result;
}

export function validateCIRequest(repository: string | undefined, ref: string | undefined, tag: string, publish: boolean) {
  if (repository !== RELEASE_REPOSITORY || ref !== "refs/heads/main") throw new Error("O workflow de release só pode executar na main do repositório Jarvis.");
  if (publish && !tag) throw new Error("Informe a tag para publicar; sem tag, use o modo de validação.");
  if (tag && (!tag.startsWith("v") || releaseVersion(tag.slice(1), "0.0.0-0") !== tag.slice(1))) throw new Error("Tag de release inválida.");
}

export function notesFromTag(contents: string, version: string): string {
  const prefix = `Jarvis ${version}\n`;
  if (!contents.startsWith(prefix)) throw new Error("A anotação da tag não corresponde à versão do Jarvis.");
  return contents.slice(prefix.length).replace(/\n\nJarvis-Local-Checks-v1: [a-f0-9]{40}\s*$/, "").trim();
}
export function requireLocalValidation(contents: string, sha: string): void {
  if (!/^[a-f0-9]{40}$/.test(sha) || !contents.trimEnd().endsWith(`\n\n${localValidationTrailer}${sha}`)) {
    throw new Error("A tag não registra os checks locais deste commit. Gere uma nova versão com bun run release.");
  }
}
export function releaseVersion(input: string, current: string): string {
  const version = valid(input);
  if (!version || input !== version || parse(version)!.build.length) throw new Error("Use uma versão SemVer sem v, como 0.8.4-beta ou 0.8.4.");
  if (compare(version, current) < 0) throw new Error("A versão não pode ser menor que a atual.");
  return version;
}
export function releaseManifest(version: string, archive: string, signature: string, notes: string, date = new Date()) {
  if (!signature.trim()) throw new Error("Assinatura de atualização ausente.");
  const url = `https://github.com/${RELEASE_REPOSITORY}/releases/download/v${version}/${encodeURIComponent(archive)}`;
  return { version, notes, pub_date: date.toISOString(), platforms: { [releasePlatform]: { signature: signature.trim(), url } } };
}
export function replaceCargoVersion(contents: string, version: string, lock = false): string {
  const pattern = lock ? /(\[\[package\]\]\r?\nname = "jarvis"\r?\nversion = ")[^"]+("\r?\n)/ : /(\[package\]\r?\nname = "jarvis"\r?\nversion = ")[^"]+("\r?\n)/;
  if (!pattern.test(contents)) throw new Error("Não foi possível localizar a versão Rust do Jarvis.");
  return contents.replace(pattern, `$1${version}$2`);
}
