use replay_skin::{Skin, SkinInfo, Store};
use tauri::{ipc::Response, AppHandle};

fn store(app: &AppHandle) -> Result<Store, String> {
    let path = crate::app_data_dir(app)?;
    Ok(Store::new(path.join("skins")))
}

#[tauri::command]
pub async fn import_skin_archive(app: AppHandle) -> Result<Option<SkinInfo>, String> {
    let store = store(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("Импорт скина osu!")
            .add_filter("osu! skin", &["osk"])
            .pick_file()
            .map(|path| store.import_archive(&path))
            .transpose()
    })
    .await
    .map_err(|_| "Не удалось завершить импорт скина.")?
}

#[tauri::command]
pub async fn import_skin_folder(app: AppHandle) -> Result<Option<SkinInfo>, String> {
    let store = store(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title("Выберите папку скина osu!")
            .pick_folder()
            .map(|path| store.import_folder(&path))
            .transpose()
    })
    .await
    .map_err(|_| "Не удалось завершить импорт скина.")?
}

#[tauri::command]
pub async fn list_skins(app: AppHandle) -> Result<Vec<SkinInfo>, String> {
    let store = store(&app)?;
    tauri::async_runtime::spawn_blocking(move || store.list())
        .await
        .map_err(|_| "Не удалось прочитать список скинов.")?
}

#[tauri::command]
pub async fn load_skin(app: AppHandle, id: String) -> Result<Skin, String> {
    let store = store(&app)?;
    tauri::async_runtime::spawn_blocking(move || store.load(&id))
        .await
        .map_err(|_| "Не удалось прочитать скин.")?
}

#[tauri::command]
pub async fn read_skin_asset(app: AppHandle, id: String, index: usize) -> Result<Response, String> {
    let store = store(&app)?;
    tauri::async_runtime::spawn_blocking(move || store.asset(&id, index).map(Response::new))
        .await
        .map_err(|_| "Не удалось прочитать текстуру.")?
}

#[tauri::command]
pub async fn read_skin_sample(
    app: AppHandle,
    id: String,
    index: usize,
) -> Result<Response, String> {
    let store = store(&app)?;
    tauri::async_runtime::spawn_blocking(move || store.sample(&id, index).map(Response::new))
        .await
        .map_err(|_| "Звук недоступен")?
}

#[tauri::command]
pub async fn delete_skin(app: AppHandle, id: String) -> Result<(), String> {
    let store = store(&app)?;
    tauri::async_runtime::spawn_blocking(move || store.delete(&id))
        .await
        .map_err(|_| "Не удалось удалить скин.")?
}
