//! Shared Python runtime and verified download helpers for Core components.
use super::{error, install, CoreError, DownloadProgress};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(super) const PYTHON_VERSION: &str = "3.11.16";
pub(super) const PYTHON_RELEASE: &str = "20260929";
pub(super) fn python_path(package: &Path) -> std::path::PathBuf {
    package.join(if cfg!(windows) {
        "python/python.exe"
    } else {
        "python/bin/python3.11"
    })
}

pub(super) fn python_asset() -> Result<(&'static str, &'static str), CoreError> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok(("aarch64-apple-darwin", "ed30a8c85d48b8d51dd11cc9acb63ef407786fac3ff77f211dd7768a926ae73f")),
        ("macos", "x86_64") => Ok(("x86_64-apple-darwin", "1c1b5da6c23a10cdbedcae9de1b00a340187d39605ea945390e921e2086e2e11")),
        ("windows", "x86_64") => Ok(("x86_64-pc-windows-msvc", "fe8c767e9d9b19f6780b8a843fe68f6c52c4e9771b1d4db3b4af4d8883d49530")),
        ("linux", "x86_64") => Ok(("x86_64-unknown-linux-gnu", "fbbfd0f2253996486455f44a28c09ac7e2df534b8a4835408d17c99d185b80ec")),
        _ => Err(error("O ambiente Python gerenciado requer macOS Intel/Apple Silicon, Windows x64 ou Linux x64.")),
    }
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn check_macos_version(version: &str) -> Result<(), CoreError> {
    let mut numbers = version.trim().split('.').map(str::parse::<u32>);
    let major = numbers.next().and_then(Result::ok);
    if major.is_none() || numbers.any(|number| number.is_err()) {
        return Err(error(
            "Não foi possível identificar a versão do macOS. O ambiente Python requer macOS 13 ou posterior.",
        ));
    }
    if major.is_some_and(|major| major < 13) {
        return Err(error(
            "O ambiente Python requer macOS 13 ou posterior. Nenhum modelo foi baixado.",
        ));
    }
    Ok(())
}

pub(super) async fn check_platform() -> Result<(), CoreError> {
    #[cfg(target_os = "macos")]
    {
        let mut command = tokio::process::Command::new("/usr/bin/sw_vers");
        command.arg("-productVersion");
        check_macos_version(&install::command(command, 5).await?)?;
    }
    Ok(())
}

/// Large model transfers never collect their body in RAM or impose a total
/// duration limit. The client still detects stalled connections/read periods.
pub(super) async fn download_checked(
    client: &reqwest::Client,
    url: &str,
    digest: &str,
    expected: Option<u64>,
    limit: u64,
    destination: &Path,
    progress: &(impl Fn(DownloadProgress) + Sync),
) -> Result<(), CoreError> {
    let mut response = client.get(url).send().await.map_err(|_| {
        error("Falha ao conectar o download. Verifique a internet e tente novamente.")
    })?;
    if !response.status().is_success() {
        return Err(error(format!(
            "Download indisponível (HTTP {}).",
            response.status().as_u16()
        )));
    }
    let total = expected.or(response.content_length());
    if response.content_length().is_some_and(|size| size > limit)
        || expected
            .zip(response.content_length())
            .is_some_and(|(a, b)| a != b)
    {
        return Err(error(
            "O tamanho do modelo não corresponde à versão registrada.",
        ));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| error("Destino de download inválido."))?;
    fs::create_dir_all(parent)?;
    let temporary = tempfile::NamedTempFile::new_in(parent)?;
    let mut file = tokio::fs::File::from_std(temporary.reopen()?);
    let mut hasher = Sha256::new();
    let mut received = 0_u64;
    let mut updated = Instant::now();
    progress(DownloadProgress {
        received_bytes: 0,
        total_bytes: total,
    });
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| error("Download interrompido. Verifique a internet e tente novamente."))?
    {
        received = received
            .checked_add(chunk.len() as u64)
            .filter(|size| *size <= limit)
            .ok_or_else(|| error("O download excedeu o tamanho registrado."))?;
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        if updated.elapsed() >= Duration::from_millis(250) {
            progress(DownloadProgress {
                received_bytes: received,
                total_bytes: total,
            });
            updated = Instant::now();
        }
    }
    if expected.is_some_and(|size| size != received) || format!("{:x}", hasher.finalize()) != digest
    {
        return Err(error(
            "Checksum do modelo divergente. O download incompleto foi descartado.",
        ));
    }
    file.sync_all().await?;
    drop(file);
    temporary
        .persist(destination)
        .map_err(|_| error("Não foi possível salvar o modelo."))?;
    progress(DownloadProgress {
        received_bytes: received,
        total_bytes: total,
    });
    Ok(())
}
pub(super) async fn matches_file(path: &Path, size: u64, digest: &str) -> Result<bool, CoreError> {
    if !tokio::fs::symlink_metadata(path)
        .await
        .is_ok_and(|meta| meta.is_file() && meta.len() == size)
    {
        return Ok(false);
    }
    let mut file = tokio::fs::File::open(path).await?;
    // This buffer survives an await and is embedded in every core's installer
    // future. Heap storage leaves room for Tauri's command frames on Windows.
    let mut buffer = vec![0u8; 64 * 1024];
    let mut hash = Sha256::new();
    loop {
        let size = file.read(&mut buffer).await?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    Ok(format!("{:x}", hash.finalize()) == digest)
}
