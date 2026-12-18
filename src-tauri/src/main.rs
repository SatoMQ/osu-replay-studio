#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::sync::Mutex;
use tauri::{Manager, State};

fn app_data_dir(app: &tauri::AppHandle) -> Result<std::path::PathBuf, String> {
    #[cfg(feature = "e2e-tests")]
    if let Some(path) = std::env::var_os("REPLAY_STUDIO_E2E_DATA") {
        let path = std::path::PathBuf::from(path);
        if !path.is_absolute() {
            return Err("Test data directory must be absolute".into());
        }
        return Ok(path);
    }
    app.path()
        .app_data_dir()
        .map_err(|_| "Папка данных приложения недоступна.".into())
}

#[tauri::command]
fn e2e_isolated() -> bool {
    cfg!(feature = "e2e-tests") && std::env::var_os("REPLAY_STUDIO_E2E_DATA").is_some()
}

#[tauri::command]
fn e2e_analysis_runs() -> Result<usize, String> {
    #[cfg(feature = "e2e-tests")]
    if e2e_isolated() {
        return Ok(import::ANALYSIS_RUNS.load(std::sync::atomic::Ordering::Relaxed));
    }
    Err("Test data isolation is required".into())
}

#[tauri::command]
fn e2e_add_fixture_roots(app: tauri::AppHandle) -> Result<(), String> {
    #[cfg(feature = "e2e-tests")]
    {
        if !e2e_isolated() {
            return Err("Test data isolation is required".into());
        }
        let data = app_data_dir(&app)?;
        let index = replay_automation::Store::new(data.join("local-sources-v1.json"));
        let fixtures = data.join("fixtures");
        index.add_root(&fixtures, replay_automation::Kind::Maps)?;
        index.add_root(&fixtures, replay_automation::Kind::Replays)?;
        Ok(())
    }
    #[cfg(not(feature = "e2e-tests"))]
    {
        let _ = app;
        Err("Test feature is disabled".into())
    }
}

mod automation;
mod coach_chat;
mod coach_provider;
mod coach_secret;
mod coach_validation;
mod gameplay;
mod import;
#[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
mod public_profile;
mod replay_library;
mod skin;
mod webview_profile;

#[derive(Default)]
struct CoachState {
    comparison: Option<(String, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    import_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    generation: u64,
    source: Option<import::CoachEvidenceSource>,
    replay_id: Option<String>,
    chat: Option<coach_chat::PendingChat>,
    prepared: Option<Prepared>,
}
struct Prepared {
    id: u64,
    context: serde_json::Value,
    json: String,
    cancel_transport: Option<Box<dyn FnOnce() + Send>>,
}
impl Drop for Prepared {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel_transport.take() {
            cancel();
        }
    }
}
type SharedCoach = Mutex<CoachState>;

#[derive(Serialize)]
struct CoachPreview {
    request_id: u64,
    context: serde_json::Value,
    context_bytes: usize,
}
#[tauri::command]
fn prepare_coach(
    scope: import::CoachScope,
    state: State<'_, SharedCoach>,
) -> Result<CoachPreview, String> {
    let mut s = state.lock().map_err(|_| "Состояние анализа недоступно.")?;
    let context: import::CoachContext = s
        .source
        .as_ref()
        .ok_or("Сначала импортируйте реплей.")?
        .context(scope)?;
    let json = serde_json::to_string(&context).map_err(|_| "Не удалось подготовить контекст.")?;
    if json.len() > import::MAX_COACH_CONTEXT_BYTES {
        return Err("Контекст превышает допустимый размер.".into());
    }
    let value = serde_json::to_value(context).map_err(|_| "Не удалось подготовить контекст.")?;
    s.generation = s.generation.wrapping_add(1);
    s.chat = None;
    let id = s.generation;
    s.prepared = Some(Prepared {
        id,
        context: value.clone(),
        json: json.clone(),
        cancel_transport: None,
    });
    Ok(CoachPreview {
        request_id: id,
        context: value,
        context_bytes: json.len(),
    })
}
#[derive(Serialize)]
struct CoachResult {
    cards: Vec<coach_validation::Card>,
    context: serde_json::Value,
}
#[tauri::command]
async fn run_coach(
    request_id: u64,
    config: coach_provider::ProviderConfig,
    api_key: String,
    consent: bool,
    state: State<'_, SharedCoach>,
) -> Result<CoachResult, String> {
    if !config.is_local() && !consent {
        return Err("Для отправки контекста требуется согласие.".into());
    }
    let (context, task) = {
        let mut s = state.lock().map_err(|_| "Состояние анализа недоступно.")?;
        let p = s
            .prepared
            .as_mut()
            .filter(|p| p.id == request_id && p.cancel_transport.is_none())
            .ok_or("Контекст устарел или запрос уже выполняется.")?;
        let context = p.context.clone();
        if config.is_local() {
            s.prepared = None;
            return Ok(CoachResult {
                cards: coach_validation::local(&context)?,
                context,
            });
        }
        let json = p.json.clone();
        let task = tauri::async_runtime::spawn(async move {
            coach_provider::request(config, api_key, coach_validation::SYSTEM_PROMPT, &json).await
        });
        let abort = task.inner().abort_handle();
        p.cancel_transport = Some(Box::new(move || abort.abort()));
        (context, task)
    };
    let result = task.await;
    let mut s = state.lock().map_err(|_| "Состояние анализа недоступно.")?;
    if s.prepared.as_ref().is_none_or(|p| p.id != request_id) {
        return Err("Результат отменён или устарел.".into());
    }
    s.prepared = None; // Preview and consent are one-shot, including on failure.
    let response = result.map_err(|_| "Запрос отменён или не завершён.")??;
    let cards = coach_validation::validate(&response, &context)?;
    Ok(CoachResult { cards, context })
}
#[tauri::command]
fn cancel_coach(request_id: u64, state: State<'_, SharedCoach>) -> Result<(), String> {
    let mut s = state.lock().map_err(|_| "Состояние анализа недоступно.")?;
    if s.prepared.as_ref().is_some_and(|p| p.id == request_id) {
        s.prepared = None;
    }
    Ok(())
}

#[derive(Serialize)]
struct SpikeInfo {
    contract_version: u8,
    application: &'static str,
    phase: &'static str,
    analysis_available: bool,
}

#[tauri::command]
fn spike_info() -> SpikeInfo {
    SpikeInfo {
        contract_version: 1,
        application: "osu! Replay Studio",
        phase: "analytics",
        analysis_available: true,
    }
}

fn main() {
    let builder = tauri::Builder::default();
    #[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
    let builder = builder.manage(public_profile::PublicProfileSandbox::default());
    builder
        .setup(|app| {
            let config = app.config().app.windows.first().ok_or("Missing main window configuration")?;
            let builder = tauri::WebviewWindowBuilder::from_config(app, config)?;
            #[cfg(windows)]
            let builder = {
                let profile = webview_profile::configure(app).map_err(|error| {
                    let message = format!("Не удалось безопасно перенести настройки WebView2. Старые данные не удалены. Проверьте доступ к папкам данных и закройте другие экземпляры приложения, затем повторите запуск.\n\n{error}");
                    rfd::MessageDialog::new().set_title("osu! Replay Studio — настройки").set_description(&message).show();
                    error
                })?;
                builder.data_directory(profile)
            };
            builder.build()?;
            Ok(())
        })
        .manage(SharedCoach::default())
        .manage(automation::IndexJob::default())
        .manage(automation::BatchJob::default())
        .invoke_handler(tauri::generate_handler![
            spike_info,
            e2e_isolated,
            e2e_analysis_runs,
            e2e_add_fixture_roots,
            automation::automation_status,
            automation::automation_choose_root,
            automation::automation_remove_root,
            automation::automation_index,
            automation::automation_cancel_index,
            automation::automation_import_batch,
            automation::automation_cancel_batch,
            automation::automation_replays,
            automation::automation_read_replay,
            automation::automation_read_map,
            automation::automation_resolve_map,
            automation::automation_audio,
            coach_chat::coach_chat_list,
            coach_chat::coach_chat_turns,
            coach_chat::coach_chat_delete,
            coach_chat::coach_chat_prepare,
            coach_chat::coach_chat_run,
            coach_chat::coach_chat_cancel,
            coach_chat::coach_chat_key_status,
            coach_chat::coach_chat_key_save,
            coach_chat::coach_chat_key_delete,
            skin::import_skin_archive,
            skin::import_skin_folder,
            skin::list_skins,
            skin::load_skin,
            skin::read_skin_asset,
            skin::read_skin_sample,
            automation::map_samples,
            coach_provider::coach_models,
            coach_provider::coach_probe,
            skin::delete_skin,
            replay_library::import_replay_map,
            replay_library::library_open,
            coach_chat::comparison::attempts,
            coach_chat::comparison::library_attempts,
            coach_chat::comparison::compare_attempt,
            coach_chat::comparison::cancel_comparison,
            replay_library::cancel_import,
            replay_library::library_list,
            replay_library::library_delete,
            replay_library::library_profile,
            replay_library::library_profile_analytics,
            replay_library::library_profile_coach,
            replay_library::library_set_profile,
            replay_library::library_preview_profile_links,
            replay_library::library_confirm_profile_links,
            replay_library::library_link,
            #[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
            public_profile::public_profile_status,
            #[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
            public_profile::public_profile_connect,
            #[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
            public_profile::public_profile_lookup,
            #[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
            public_profile::public_profile_refresh,
            #[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
            public_profile::public_profile_disconnect,
            #[cfg(all(debug_assertions, feature = "osu-profile-mock"))]
            public_profile::public_profile_mock_scenario,
            #[cfg(all(debug_assertions, feature = "osu-profile-mock", feature = "e2e-tests"))]
            public_profile::e2e_public_profile_advance_clock,
            prepare_coach,
            run_coach,
            cancel_coach
        ])
        .run(tauri::generate_context!())
        .expect("error while running Tauri application");
}

#[cfg(test)]
mod tests {
    use super::spike_info;

    #[test]
    fn spike_info_reports_available_analysis() {
        let info = spike_info();
        assert_eq!(info.contract_version, 1);
        assert_eq!(info.application, "osu! Replay Studio");
        assert_eq!(info.phase, "analytics");
        assert!(info.analysis_available);
    }
}
