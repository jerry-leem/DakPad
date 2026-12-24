//! GitHub Releases에서 새 버전을 확인하고, 사용자가 승인하면 설치한다.

use crate::{notes::Desktop, sync};
use anyhow::Result;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

/// 시작할 때와 그 뒤 하루마다 확인한다.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        // 연결이 없으면 다음 차례에 다시 확인하므로 화면에는 알리지 않는다.
        if let Err(e) = tauri::async_runtime::block_on(check(&app)) {
            eprintln!("update: {e}");
        }
        std::thread::sleep(Duration::from_secs(24 * 60 * 60));
    });
}

async fn check(app: &AppHandle) -> Result<()> {
    let Some(update) = app.updater()?.check().await? else {
        return Ok(());
    };
    let m = app.state::<Desktop>().settings.lock().unwrap().messages();
    let answer = rfd::MessageDialog::new()
        .set_title(&m["update-title"])
        .set_description(format!("{}\n\n{}", m["update-question"], update.version))
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            m["update-install"].clone(),
            m["cancel"].clone(),
        ))
        .show();
    if answer != rfd::MessageDialogResult::Ok
        && answer != rfd::MessageDialogResult::Custom(m["update-install"].clone())
    {
        return Ok(());
    }
    let installed = async {
        // 서명이 맞지 않는 파일은 여기서 거부된다.
        let bytes = update.download(|_, _| {}, || {}).await?;
        // Windows 설치 프로그램은 앱을 바로 종료하므로 먼저 저장한다.
        app.state::<Desktop>().save(None)?;
        update.install(bytes)?;
        anyhow::Ok(())
    }
    .await;
    match installed {
        Ok(()) => app.restart(),
        Err(e) => {
            sync::report(app, e);
            Ok(())
        }
    }
}
