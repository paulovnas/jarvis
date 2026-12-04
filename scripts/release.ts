import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { command, configuration, optionalRelease, read, releaseEnvironment, releaseWorkflow, requiredSecrets, root, versionFiles } from "./release-common";
import { localValidationTrailer, parseReleaseArguments, releaseVersion, RELEASE_REPOSITORY, replaceCargoVersion, requireLocalValidation } from "./release-plan";

function verifySource(sha: string) {
  if (command("git", ["rev-parse", "HEAD"], true) !== sha
    || command("git", ["status", "--porcelain"], true)
    || command("git", ["branch", "--show-current"], true) !== "main") {
    throw new Error("O código mudou durante a validação. Nenhuma tag ou publicação será enviada; reexecute o release após revisar as alterações.");
  }
}

function main() {
  const args = process.argv.slice(2).filter(arg => arg !== "--");
  if (!args.length || args.includes("--help")) {
    console.info("bun run release 2.0.8 [--notes-file arquivo.md] [--dry-run]\nPrepara a versão e executa os checks locais antes de enviar a tag. O Actions compila, assina e publica o DMG e o atualizador para macOS Apple Silicon. Requer Bun, Git, gh autenticado, Rust/Clippy e as dependências nativas. As chaves de assinatura ficam no CI.");
    return;
  }
  const options = parseReleaseArguments(args);
  const { pkg, config } = configuration();
  const version = releaseVersion(options.version, pkg.version);
  const tag = `v${version}`;
  if (options.dryRun) {
    console.info(`${tag} → ${RELEASE_REPOSITORY}\nSomente macOS Apple Silicon\nVersão → checks locais (bun run check, Clippy e testes Rust) → tag do commit validado → push → build do DMG e do atualizador assinado no Actions → publicação.\nSimulação local concluída.`);
    return;
  }
  if (command("git", ["status", "--porcelain"], true)) throw new Error("Faça commit das alterações antes de gerar um release.");
  if (command("git", ["branch", "--show-current"], true) !== "main") throw new Error("Gere o release a partir da branch main.");
  command("gh", ["auth", "status"]);
  const repo = JSON.parse(command("gh", ["repo", "view", "--json", "nameWithOwner,isPrivate"], true)) as { nameWithOwner: string; isPrivate: boolean };
  if (repo.nameWithOwner !== RELEASE_REPOSITORY || repo.isPrivate) throw new Error(`O release exige o repositório público ${RELEASE_REPOSITORY}.`);
  command("gh", ["workflow", "view", releaseWorkflow, "--repo", RELEASE_REPOSITORY], true);
  const secrets = JSON.parse(command("gh", ["secret", "list", "--repo", RELEASE_REPOSITORY, "--env", releaseEnvironment, "--json", "name"], true)) as { name: string }[];
  const missing = requiredSecrets.filter(name => !secrets.some(secret => secret.name === name));
  if (missing.length) throw new Error(`Configure os secrets do ambiente ${releaseEnvironment}: ${missing.join(", ")}.`);
  if (options.notesFile && !existsSync(path.resolve(options.notesFile))) throw new Error("Arquivo de notas não encontrado.");
  let notes = options.notesFile ? readFileSync(path.resolve(options.notesFile), "utf8").trim() : "";
  if (optionalRelease(tag)?.isDraft === false) throw new Error("Esta versão já foi publicada. Escolha uma versão maior.");
  const mainRef = "refs/heads/main";
  const tagRef = `refs/tags/${tag}`;
  const remoteRefs = new Map(command("git", ["ls-remote", "--refs", "origin", mainRef, tagRef], true).split("\n").map(line => {
    const [sha, ref] = line.split("\t");
    return [ref, sha] as const;
  }));
  const remoteCommit = remoteRefs.get(mainRef);
  if (!remoteCommit) throw new Error("A branch main do repositório remoto está indisponível.");
  const sourceCommit = command("git", ["rev-parse", "HEAD"], true);
  const hasLocalTag = Boolean(command("git", ["tag", "--list", tag], true));
  const remoteTag = remoteRefs.get(tagRef);
  if (remoteTag && (!hasLocalTag || command("git", ["rev-parse", tagRef], true) !== remoteTag)) {
    throw new Error("A tag remota é diferente da tag local. Confira a versão ou reexecute o workflow da tag no Actions.");
  }
  const taggedCommit = hasLocalTag ? command("git", ["rev-list", "-n", "1", tagRef], true) : null;
  if (taggedCommit && taggedCommit !== sourceCommit) throw new Error("A tag existente aponta para outro commit. Não será sobrescrita; reexecute o workflow da tag no Actions.");
  // Also allow retry after local checks failed, before the tag was created.
  const retryPush = sourceCommit !== remoteCommit && pkg.version === version
    && command("git", ["log", "-1", "--format=%s"], true) === `chore(release): ${tag}`
    && command("git", ["rev-parse", "HEAD^"], true) === remoteCommit;
  if (sourceCommit !== remoteCommit && !retryPush) throw new Error("A main remota deve apontar para o checkout local antes de preparar a versão.");
  if (taggedCommit && notes) throw new Error("A tag já existe; reenvie sem --notes-file para preservar as notas originais.");
  if (!taggedCommit && !options.notesFile) {
    notes = command("gh", ["api", `repos/${RELEASE_REPOSITORY}/releases/generate-notes`, "--method", "POST", "-f", `tag_name=${tag}`, "-f", `target_commitish=${remoteCommit}`, "--jq", ".body"], true);
  }
  if (!taggedCommit && !notes.trim()) throw new Error("As notas da nova versão estão vazias. Informe um arquivo com --notes-file.");
  if (pkg.version !== version) {
    pkg.version = version; config.version = version;
    writeFileSync(path.join(root, "package.json"), JSON.stringify(pkg, null, 2) + "\n");
    writeFileSync(path.join(root, "src-tauri/tauri.conf.json"), JSON.stringify(config, null, 2) + "\n");
    for (const file of versionFiles.slice(2)) writeFileSync(path.join(root, file), replaceCargoVersion(read(file), version, file.endsWith(".lock")));
    command("git", ["add", "--", ...versionFiles]);
    command("git", ["diff", "--cached", "--check"]);
    command("git", ["commit", "-m", `chore(release): ${tag}`]);
  }
  const releaseCommit = command("git", ["rev-parse", "HEAD"], true);
  verifySource(releaseCommit);
  if (taggedCommit) {
    requireLocalValidation(command("git", ["cat-file", "tag", tagRef], true), releaseCommit);
  } else {
    console.info(`Validando localmente ${tag} (${releaseCommit.slice(0, 7)}) antes do envio.`);
    const env = { ...process.env, CI: "true" };
    command("bun", ["install", "--frozen-lockfile"], false, env);
    command("bun", ["run", "check"], false, env);
    command("cargo", ["clippy", "--locked", "--manifest-path", "src-tauri/Cargo.toml", "--all-targets", "--", "-D", "warnings"], false, env);
    command("cargo", ["test", "--locked", "--manifest-path", "src-tauri/Cargo.toml", "--", "--test-threads=2"], false, env);
    verifySource(releaseCommit);
  }
  if (!taggedCommit) {
    const temp = mkdtempSync(path.join(tmpdir(), "jarvis-release-notes-"));
    try {
      const file = path.join(temp, "notes.md");
      writeFileSync(file, `Jarvis ${version}\n\n${notes}\n\n${localValidationTrailer}${releaseCommit}\n`);
      command("git", ["tag", "--no-sign", "-a", tag, releaseCommit, "--cleanup=verbatim", "--file", file]);
    } finally { rmSync(temp, { recursive: true, force: true }); }
  }
  verifySource(releaseCommit);
  command("git", ["push", "--atomic", "origin", `${releaseCommit}:${mainRef}`, tagRef]);
  command("gh", ["workflow", "run", releaseWorkflow, "--repo", RELEASE_REPOSITORY, "--ref", "main", "-f", `tag=${tag}`, "-f", "publish=true"]);
  console.info(`Checks locais concluídos. Release macOS enviada ao CI (https://github.com/${RELEASE_REPOSITORY}/actions/workflows/${releaseWorkflow}).\nO GitHub publicará ${tag} após compilar e verificar o DMG e o atualizador assinado. Acompanhe com gh run list --workflow ${releaseWorkflow}.`);
}
try { main(); } catch (error) { console.error(error instanceof Error ? error.message : "Não foi possível iniciar o release."); process.exitCode = 1; }
