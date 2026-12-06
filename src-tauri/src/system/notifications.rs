//! Native notification adapters retain the platform identity and delivery state.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(super) use linux::{authorize, show};
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::{authorize, show};
#[cfg(windows)]
mod windows;

pub(super) fn setup(app: &tauri::AppHandle) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    macos::setup();
    #[cfg(windows)]
    return windows::setup(app);
    #[cfg(not(windows))]
    {
        let _ = app;
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) async fn authorize() -> Result<(), String> {
    #[cfg(windows)]
    return windows::authorize().await.map(|_| ());
    #[cfg(not(windows))]
    Ok(())
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(super) async fn show(title: &str, body: &str) -> Result<(), String> {
    #[cfg(windows)]
    let app_id = windows::authorize().await?;
    let title = title.to_owned();
    let body = body.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        let _apartment = windows::Apartment::new()?;
        let mut notification = notify_rust::Notification::new();
        notification.summary(&title).body(&body).appname("Mutira");
        #[cfg(target_os = "windows")]
        notification.app_id(app_id);
        notification.show().map(|_| ()).map_err(|_| {
            "Não foi possível enviar a notificação. Confira as permissões do sistema.".into()
        })
    })
    .await
    .map_err(|_| "Não foi possível enviar a notificação.".to_string())?
}
