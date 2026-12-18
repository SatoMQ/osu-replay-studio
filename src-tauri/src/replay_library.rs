//! Native IPC for offline replay copies and a manually assigned profile.
use crate::{
    import::{
        self,
        cache::{Inputs, Resolution},
    },
    SharedCoach,
};
use replay_library::{
    Library, LocalProfileAnalytics, LocalProfileAnalyticsRequest, Order, Profile,
    ProfileLinksConfirmed, ProfileLinksPreview, ReplayEntry,
};
use serde::Serialize;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{AppHandle, State};

#[path = "persistence.rs"]
mod persistence;
use persistence::report_json;
pub(crate) use persistence::{persist_import, ANALYSIS_VERSION};

#[derive(Serialize)]
pub(crate) struct WorkspaceImport {
    #[serde(flatten)]
    playback: import::PlaybackData,
    library_id: Option<String>,
    projection_fingerprint: String,
    library_warning: Option<String>,
}

pub(crate) fn open_library(app: &AppHandle) -> Result<Library, String> {
    let directory = crate::app_data_dir(app)?;
    std::fs::create_dir_all(&directory).map_err(|_| "Локальное хранилище реплеев недоступно.")?;
    Library::open(&directory.join("replay-library.sqlite3")).map_err(|error| error.to_string())
}

async fn blocking<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(task)
        .await
        .map_err(|_| "Не удалось выполнить локальную операцию.")?
}

#[tauri::command]
pub(crate) fn cancel_import(state: State<'_, SharedCoach>) -> Result<(), String> {
    let state = state.lock().map_err(|_| "Состояние анализа недоступно.")?;
    state.import_cancel.store(true, Ordering::Release);
    Ok(())
}

fn start_import(state: &SharedCoach) -> Result<(u64, Arc<AtomicBool>), String> {
    let mut state = state.lock().map_err(|_| "Состояние анализа недоступно.")?;
    state.generation = state.generation.wrapping_add(1);
    if let Some((_, cancel)) = state.comparison.take() {
        cancel.store(true, Ordering::Release);
    }
    state.source = None;
    state.replay_id = None;
    state.chat = None;
    state.prepared = None;
    state.import_cancel.store(true, Ordering::Release);
    state.import_cancel = Arc::default();
    Ok((state.generation, state.import_cancel.clone()))
}

fn finish_import(
    state: &SharedCoach,
    generation: u64,
    source: import::CoachEvidenceSource,
    replay_id: Option<String>,
) -> Result<(), String> {
    let mut state = state.lock().map_err(|_| "Состояние анализа недоступно.")?;
    if state.generation != generation {
        return Err("Импорт устарел.".into());
    }
    state.source = Some(source);
    state.replay_id = replay_id;
    Ok(())
}

#[tauri::command]
pub(crate) async fn import_replay_map(
    replay_bytes: Vec<u8>,
    map_bytes: Vec<u8>,
    app: AppHandle,
    state: State<'_, SharedCoach>,
) -> Result<WorkspaceImport, String> {
    let (generation, cancel) = start_import(&state)?;
    let (result, source) = blocking(move || {
        let inputs = Inputs::new(&replay_bytes, &map_bytes)?;
        let mut library = open_library(&app);
        let resolution = inputs.gameplay(library.as_ref().ok(), &cancel)?;
        let mut persist = || {
            persist_import(
                library.as_mut().map_err(|error| error.clone())?,
                &inputs,
                &resolution,
            )
        };
        let (library_id, library_warning) = match persist() {
            Ok(id) => (Some(id), None),
            Err(error) => (None, Some(error)),
        };
        let playback = resolution.into_playback();
        let source = playback.coach_evidence().with_timing_points(&map_bytes);
        Ok((
            WorkspaceImport {
                projection_fingerprint: source.fingerprint.clone(),
                playback,
                library_id,
                library_warning,
            },
            source,
        ))
    })
    .await?;
    finish_import(&state, generation, source, result.library_id.clone())?;
    Ok(result)
}

#[tauri::command]
pub(crate) async fn library_open(
    id: String,
    force: Option<bool>,
    app: AppHandle,
    state: State<'_, SharedCoach>,
) -> Result<WorkspaceImport, String> {
    let (generation, cancel) = start_import(&state)?;
    let (result, source) = blocking(move || {
        let mut library = open_library(&app)?;
        let copies = library.copies(&id).map_err(|error| error.to_string())?;
        let inputs = Inputs::new(&copies.replay, &copies.map)?;
        if inputs.key.replay_id() != id || inputs.key.map_digest() != copies.map_digest {
            return Err("Сохранённые файлы реплея или карты повреждены.".into());
        }
        let resolution = inputs.gameplay((force != Some(true)).then_some(&library), &cancel)?;
        let mut refresh = || {
            if let Resolution::Computed(playback) = &resolution {
                if playback.analytics.gameplay.is_some()
                    || !library
                        .has_analysis(&id, ANALYSIS_VERSION)
                        .map_err(|e| e.to_string())?
                {
                    library
                        .store_analysis(&id, ANALYSIS_VERSION, &report_json(playback)?)
                        .map_err(|error| error.to_string())?;
                }
                inputs.save(&library, playback);
            }
            Ok::<_, String>(())
        };
        let library_warning = refresh().err();
        let playback = resolution.into_playback();
        let source = playback.coach_evidence().with_timing_points(&copies.map);
        Ok((
            WorkspaceImport {
                projection_fingerprint: source.fingerprint.clone(),
                playback,
                library_id: Some(id),
                library_warning,
            },
            source,
        ))
    })
    .await?;
    finish_import(&state, generation, source, result.library_id.clone())?;
    Ok(result)
}

#[tauri::command]
pub(crate) async fn library_list(
    query: Option<String>,
    order: Option<Order>,
    offset: Option<u32>,
    app: AppHandle,
) -> Result<Vec<ReplayEntry>, String> {
    blocking(move || {
        let query = query.unwrap_or_default();
        let query: String = query.trim().chars().take(200).collect();
        open_library(&app)?
            .list(
                &query,
                order.unwrap_or_default(),
                offset.unwrap_or_default(),
                ANALYSIS_VERSION,
            )
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_delete(id: String, app: AppHandle) -> Result<(), String> {
    blocking(move || {
        open_library(&app)?
            .delete(&id)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_profile(app: AppHandle) -> Result<Profile, String> {
    blocking(move || {
        open_library(&app)?
            .profile(ANALYSIS_VERSION)
            .map_err(|error| error.to_string())
    })
    .await
}

fn profile_library_reader(app: &AppHandle) -> Result<Option<Library>, String> {
    let path = crate::app_data_dir(app)?.join("replay-library.sqlite3");
    if !path
        .try_exists()
        .map_err(|_| "Локальное хранилище реплеев недоступно.")?
    {
        return Ok(None);
    }
    Library::reader(&path)
        .map(Some)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn library_profile_analytics(
    request: LocalProfileAnalyticsRequest,
    app: AppHandle,
) -> Result<LocalProfileAnalytics, String> {
    blocking(move || {
        match profile_library_reader(&app)? {
            Some(library) => library.local_profile_analytics(ANALYSIS_VERSION, &request),
            None => LocalProfileAnalytics::empty(&request),
        }
        .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_profile_coach(
    request: LocalProfileAnalyticsRequest,
    app: AppHandle,
) -> Result<crate::coach_chat::ProfileCoachProjection, String> {
    blocking(move || {
        let path = crate::app_data_dir(&app)?.join("coach-chat.sqlite3");
        let Some(library) = profile_library_reader(&app)? else {
            LocalProfileAnalytics::empty(&request).map_err(|error| error.to_string())?;
            return Ok(crate::coach_chat::ProfileCoachProjection::empty());
        };
        // Membership and eligibility come from the Rust database, not the WebView.
        let analytics = library
            .local_profile_analytics(ANALYSIS_VERSION, &request)
            .map_err(|error| error.to_string())?;
        let mut candidates = analytics.eligible_replays().collect::<Vec<_>>();
        candidates.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let ids = candidates
            .into_iter()
            .map(|(id, _)| id.to_owned())
            .collect::<Vec<_>>();
        crate::coach_chat::profile_projection(&path, &library, &ids)
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_preview_profile_links(
    app: AppHandle,
) -> Result<ProfileLinksPreview, String> {
    blocking(move || match profile_library_reader(&app)? {
        Some(library) => library
            .preview_profile_links()
            .map_err(|error| error.to_string()),
        None => Ok(ProfileLinksPreview::default()),
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_confirm_profile_links(
    snapshot: String,
    app: AppHandle,
) -> Result<ProfileLinksConfirmed, String> {
    blocking(move || {
        let path = crate::app_data_dir(&app)?.join("replay-library.sqlite3");
        Library::profile_links_writer(&path)
            .and_then(|mut library| library.confirm_profile_links(&snapshot))
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_set_profile(name: String, app: AppHandle) -> Result<(), String> {
    blocking(move || {
        open_library(&app)?
            .set_profile(&name)
            .map_err(|error| error.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_link(id: String, linked: bool, app: AppHandle) -> Result<(), String> {
    blocking(move || {
        open_library(&app)?
            .link(&id, linked)
            .map_err(|error| error.to_string())
    })
    .await
}
