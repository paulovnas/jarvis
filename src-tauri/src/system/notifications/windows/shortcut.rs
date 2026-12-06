use std::{
    ffi::OsString,
    fs,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use windows::{
    core::{Interface, HSTRING},
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CoCreateInstance, CoTaskMemFree, IPersistFile, StructuredStorage::PROPVARIANT,
            CLSCTX_INPROC_SERVER, STGM_READ, STGM_READWRITE,
        },
        UI::Shell::{
            FOLDERID_Programs, IShellLinkW, PropertiesSystem::IPropertyStore, SHGetKnownFolderPath,
            ShellLink, KF_FLAG_DEFAULT, SLGP_RAWPATH,
        },
    },
};

// The shell discovers desktop notification senders through a Start Menu shortcut.
// Its AUMID must be the same as the notifier and installer, including in development.
pub(super) fn register(executable: &Path, app_id: &str) -> Result<(), String> {
    let result = (|| -> windows::core::Result<()> {
        let programs = unsafe { SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)? };
        let path = unsafe { programs.to_string() };
        unsafe { CoTaskMemFree(Some(programs.0.cast())) };
        register_in(Path::new(&path?), executable, app_id)
    })();
    result.map_err(|error| super::native_error("registrar o atalho do Mutira", error.code().0))
}

fn register_in(programs: &Path, executable: &Path, app_id: &str) -> windows::core::Result<()> {
    let name = super::display_name(app_id);
    let folder = programs.join(name);
    let current = folder.join(format!("{name}.lnk"));
    if is_reparse_point(&folder)? || is_reparse_point(&current)? {
        return Ok(());
    }
    if ensure(&current, executable, app_id, name)? {
        let legacy = if app_id == super::DEVELOPMENT_APP_ID {
            "Jarvis Dev"
        } else {
            "Jarvis"
        };
        let folder = programs.join(legacy);
        if is_reparse_point(&folder)? {
            return Ok(());
        }
        let mut retired = retire_legacy(&folder.join(format!("{legacy}.lnk")), executable, app_id)?;
        // An older NSIS build also created a Mutira link under the Jarvis folder.
        if app_id == super::APP_ID {
            retired |= retire_legacy(&folder.join("Mutira.lnk"), executable, app_id)?;
        }
        if retired {
            let _ = fs::remove_dir(folder);
        }
    }
    Ok(())
}

fn is_reparse_point(path: &Path) -> std::io::Result<bool> {
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    match path.symlink_metadata() {
        Ok(metadata) => Ok(metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn target(link: &IShellLinkW) -> windows::core::Result<PathBuf> {
    let mut buffer = vec![0; 32_768];
    unsafe { link.GetPath(&mut buffer, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)? };
    let length = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    Ok(PathBuf::from(OsString::from_wide(&buffer[..length])))
}

fn targets_file(path: &Path, expected: &Path) -> bool {
    let (Some(file), Some(expected_file)) = (path.file_name(), expected.file_name()) else {
        return false;
    };
    if !path.is_absolute() {
        return false;
    }
    if !file.eq_ignore_ascii_case(expected_file) {
        // A live ShellLink target can use a DOS 8.3 alias for the filename.
        return fs::canonicalize(path)
            .ok()
            .zip(fs::canonicalize(expected).ok())
            .is_some_and(|(actual, expected)| actual == expected);
    }
    if path == expected {
        return true;
    }
    // Compare the parent because NSIS may have removed the old executable.
    let Some((parent, expected_parent)) = path.parent().zip(expected.parent()) else {
        return false;
    };
    fs::canonicalize(parent)
        .ok()
        .zip(fs::canonicalize(expected_parent).ok())
        .is_some_and(|(actual, expected)| actual == expected)
}

fn ensure(
    shortcut: &Path,
    executable: &Path,
    app_id: &str,
    name: &str,
) -> windows::core::Result<bool> {
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let file: IPersistFile = link.cast()?;
    let properties: IPropertyStore = link.cast()?;
    let destination = HSTRING::from(shortcut);
    if shortcut.try_exists()? {
        // Preserve the installer's shortcut and user customizations. Repair only
        // a product-owned shortcut that points at the old binary in this directory.
        unsafe { file.Load(&destination, STGM_READ)? };
        let existing = unsafe { properties.GetValue(&PKEY_AppUserModel_ID)? };
        if existing.to_string() != app_id {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
                0x800700B7_u32 as i32,
            )));
        }
        let current_target = target(&link)?;
        if targets_file(&current_target, executable) {
            return Ok(true);
        }
        if !targets_file(&current_target, &executable.with_file_name("jarvis.exe")) {
            return Ok(false);
        }
        // IPersistFile cannot save back to a shortcut opened in read-only mode.
        unsafe { file.Load(&destination, STGM_READWRITE)? };
    }
    if !executable.is_file() {
        return Err(
            std::io::Error::new(std::io::ErrorKind::NotFound, "Missing Mutira executable").into(),
        );
    }
    let parent = shortcut
        .parent()
        .ok_or_else(|| std::io::Error::other("Missing shortcut directory"))?;
    fs::create_dir_all(parent)?;
    let target =
        HSTRING::from(crate::library::strip_verbatim(&executable.to_string_lossy()).as_ref());
    unsafe {
        link.SetPath(&target)?;
        link.SetDescription(&HSTRING::from(name))?;
        link.SetIconLocation(&target, 0)?;
        properties.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(app_id))?;
        properties.Commit()?;
        file.Save(&destination, true)?;
    }
    Ok(true)
}

fn retire_legacy(shortcut: &Path, executable: &Path, app_id: &str) -> windows::core::Result<bool> {
    if is_reparse_point(shortcut)? || !shortcut.try_exists()? {
        return Ok(false);
    }
    let owned = (|| -> windows::core::Result<bool> {
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
        let file: IPersistFile = link.cast()?;
        unsafe { file.Load(&HSTRING::from(shortcut), STGM_READ)? };
        let properties: IPropertyStore = link.cast()?;
        if unsafe { properties.GetValue(&PKEY_AppUserModel_ID)? }.to_string() != app_id {
            return Ok(false);
        }
        let existing = target(&link)?;
        Ok(targets_file(&existing, executable)
            || targets_file(&existing, &executable.with_file_name("jarvis.exe")))
    })();
    if owned.unwrap_or(false) {
        fs::remove_file(shortcut)?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_link(path: &Path) -> IShellLinkW {
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap() };
        let file: IPersistFile = link.cast().unwrap();
        unsafe { file.Load(&HSTRING::from(path), STGM_READ).unwrap() };
        link
    }

    #[test]
    fn shortcut_exposes_mutira_identity_and_preserves_existing_entry() {
        let _apartment = super::super::Apartment::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("Mutira ação.exe");
        fs::write(&executable, []).unwrap();
        let programs = directory.path().join("Programs");
        let path = programs.join("Mutira/Mutira.lnk");
        let app_id = super::super::APP_ID;
        register_in(&programs, &executable, app_id).unwrap();
        let before = fs::read(&path).unwrap();
        register_in(&programs, &executable, app_id).unwrap();
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(ensure(&path, &executable, "another.app", "Mutira").is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        let link = read_link(&path);
        let properties: IPropertyStore = link.cast().unwrap();
        assert_eq!(
            unsafe { properties.GetValue(&PKEY_AppUserModel_ID).unwrap() }.to_string(),
            app_id
        );
        assert!(targets_file(&target(&link).unwrap(), &executable));
    }

    #[test]
    fn upgrade_repairs_stale_target_and_retires_owned_legacy_links() {
        let _apartment = super::super::Apartment::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let programs = directory.path().join("Programs");
        let executable = directory.path().join("Mutira.exe");
        let old_executable = directory.path().join("jarvis.exe");
        fs::write(&executable, []).unwrap();
        fs::write(&old_executable, []).unwrap();
        let app_id = super::super::APP_ID;
        let current = programs.join("Mutira/Mutira.lnk");
        let old_app_link = programs.join("Jarvis/Jarvis.lnk");
        let old_installer_link = programs.join("Jarvis/Mutira.lnk");
        for old_link in [&current, &old_app_link, &old_installer_link] {
            assert!(ensure(old_link, &old_executable, app_id, "Jarvis").unwrap());
        }
        fs::remove_file(&old_executable).unwrap();

        register_in(&programs, &executable, app_id).unwrap();

        assert!(targets_file(
            &target(&read_link(&current)).unwrap(),
            &executable
        ));
        assert!(!programs.join("Jarvis").exists());
    }

    #[test]
    fn upgrade_preserves_legacy_links_from_another_app_or_installation() {
        let _apartment = super::super::Apartment::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let programs = directory.path().join("Programs");
        let executable = directory.path().join("Mutira.exe");
        let old_executable = directory.path().join("jarvis.exe");
        let other_installation = directory.path().join("other/jarvis.exe");
        fs::create_dir(other_installation.parent().unwrap()).unwrap();
        for file in [&executable, &old_executable, &other_installation] {
            fs::write(file, []).unwrap();
        }
        let app_id = super::super::APP_ID;
        let old_app_link = programs.join("Jarvis/Jarvis.lnk");
        let old_installer_link = programs.join("Jarvis/Mutira.lnk");
        assert!(ensure(&old_app_link, &old_executable, "another.app", "Jarvis").unwrap());
        assert!(ensure(&old_installer_link, &other_installation, app_id, "Mutira").unwrap());
        let preserved = [&old_app_link, &old_installer_link].map(|path| fs::read(path).unwrap());

        register_in(&programs, &executable, app_id).unwrap();

        assert_eq!(
            [&old_app_link, &old_installer_link].map(|path| fs::read(path).unwrap()),
            preserved
        );
    }

    #[test]
    fn cannot_install_a_shortcut_for_a_missing_executable() {
        let _apartment = super::super::Apartment::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let programs = directory.path().join("Programs");
        let executable = directory.path().join("Mutira.exe");
        assert!(register_in(&programs, &executable, super::super::APP_ID).is_err());
        assert!(!programs.exists());
    }

    #[test]
    fn shortcut_migration_leaves_redirected_start_menu_directories_alone() {
        let _apartment = super::super::Apartment::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let programs = directory.path().join("Programs");
        fs::create_dir(&programs).unwrap();
        let outside = directory.path().join("Other");
        fs::create_dir(&outside).unwrap();
        let executable = directory.path().join("Mutira.exe");
        let old_executable = directory.path().join("jarvis.exe");
        fs::write(&executable, []).unwrap();
        fs::write(&old_executable, []).unwrap();
        let app_id = super::super::APP_ID;
        let shortcut = outside.join("Jarvis.lnk");
        ensure(&shortcut, &old_executable, app_id, "Jarvis").unwrap();
        let before = fs::read(&shortcut).unwrap();
        let old_folder = programs.join("Jarvis");
        junction::create(&outside, &old_folder).unwrap();

        register_in(&programs, &executable, app_id).unwrap();

        assert!(old_folder.is_dir());
        assert_eq!(fs::read(&shortcut).unwrap(), before);
        assert!(programs.join("Mutira/Mutira.lnk").is_file());

        let second_programs = directory.path().join("Programs 2");
        fs::create_dir(&second_programs).unwrap();
        junction::create(&outside, second_programs.join("Mutira")).unwrap();
        register_in(&second_programs, &executable, app_id).unwrap();
        assert!(!outside.join("Mutira.lnk").exists());
    }
}
