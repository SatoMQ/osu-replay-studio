//! Offline public profile lab. Only MockTransport is constructed by app commands.
mod client;
mod mock;
mod storage;

use self::{
    client::{Client, ClientError, Lookup, Query},
    mock::MockTransport,
    storage::{DemoStore, MockCredentialVault},
};
use serde::Serialize;
use std::{
    path::Path,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};

#[derive(Default)]
struct Sandbox {
    client: Client,
    transport: MockTransport,
    #[cfg(feature = "e2e-tests")]
    test_clock_offset_ms: i64,
}

#[derive(Default)]
pub(crate) struct PublicProfileSandbox(Mutex<Sandbox>);

#[derive(Serialize)]
pub(crate) struct PublicProfileView {
    source: &'static str,
    connected: bool,
    selected_id: Option<u64>,
    scenario: &'static str,
    lookup: Option<Lookup>,
}

impl Sandbox {
    fn now_ms(&self) -> Result<i64, ClientError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|value| i64::try_from(value.as_millis()).ok())
            .ok_or_else(|| ClientError::new("storage"))?;
        #[cfg(feature = "e2e-tests")]
        let now = now.saturating_add(self.test_clock_offset_ms);
        Ok(now)
    }

    fn view(
        &self,
        connected: bool,
        selected_id: Option<u64>,
        lookup: Option<Lookup>,
    ) -> PublicProfileView {
        PublicProfileView {
            source: "synthetic",
            connected,
            selected_id,
            scenario: self.transport.scenario(),
            lookup,
        }
    }

    fn status(&self, path: &Path) -> Result<PublicProfileView, ClientError> {
        if MockCredentialVault::for_install(path)?.read()?.is_none() {
            return Ok(self.view(false, None, None));
        }
        let mut store = DemoStore::open(path)?;
        let selected = store.selected_id()?;
        let lookup = match selected {
            Some(id) => Client::cached_status(&mut store, &Query::Id(id), self.now_ms()?)?,
            None => None,
        };
        Ok(self.view(true, selected, lookup))
    }

    fn connect(&mut self, path: &Path) -> Result<PublicProfileView, ClientError> {
        let vault = MockCredentialVault::for_install(path)?;
        if vault.read()?.is_none() {
            // Validate/open our own store before writing a credential.
            DemoStore::open(path)?;
            vault.install()?;
        }
        self.status(path)
    }

    fn lookup(
        &mut self,
        path: &Path,
        username: Option<String>,
    ) -> Result<PublicProfileView, ClientError> {
        let Some(credentials) = MockCredentialVault::for_install(path)?.read()? else {
            return Ok(self.view(false, None, None));
        };
        let mut store = DemoStore::open(path)?;
        let mut selected = store.selected_id()?;
        let force = username.is_none();
        let query = match (username, selected) {
            (Some(username), _) => Query::Name(username),
            (None, Some(id)) => Query::Id(id),
            (None, None) => return Ok(self.view(true, None, None)),
        };
        let now_ms = self.now_ms()?;
        let lookup = self.client.lookup(
            &mut self.transport,
            &mut store,
            &credentials,
            query,
            force,
            now_ms,
        );
        if let Some(profile) = &lookup.profile {
            if selected != Some(profile.id) {
                store.select(profile.id)?;
                selected = Some(profile.id);
            }
        }
        Ok(self.view(true, selected, Some(lookup)))
    }

    fn disconnect(&mut self, path: &Path) -> Result<PublicProfileView, ClientError> {
        self.client.reset();
        self.transport = MockTransport::default();
        #[cfg(feature = "e2e-tests")]
        {
            self.test_clock_offset_ms = 0;
        }
        let vault = MockCredentialVault::for_install(path)?.clear();
        let cache = DemoStore::clear_existing(path);
        vault?;
        cache?;
        Ok(self.view(false, None, None))
    }
}

fn display_error(error: ClientError) -> String {
    // All errors crossing IPC use fixed copy. Never format transport, SQL or vault internals.
    match error.kind.as_str() {
        "invalid_input" => "Некорректный тестовый сценарий или имя.",
        _ => "Не удалось открыть, сохранить или очистить тестовое хранилище.",
    }
    .into()
}

async fn run(
    app: AppHandle,
    call: impl FnOnce(&mut Sandbox, &Path) -> Result<PublicProfileView, ClientError> + Send + 'static,
) -> Result<PublicProfileView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = crate::app_data_dir(&app)?;
        let state = app.state::<PublicProfileSandbox>();
        let mut state = state
            .0
            .lock()
            .map_err(|_| "Тестовый клиент недоступен.".to_owned())?;
        call(&mut state, &path).map_err(display_error)
    })
    .await
    .map_err(|_| "Не удалось завершить локальную тестовую операцию.".to_owned())?
}

#[tauri::command]
pub(crate) async fn public_profile_status(app: AppHandle) -> Result<PublicProfileView, String> {
    run(app, |state, path| state.status(path)).await
}

#[tauri::command]
pub(crate) async fn public_profile_connect(app: AppHandle) -> Result<PublicProfileView, String> {
    run(app, Sandbox::connect).await
}

#[tauri::command]
pub(crate) async fn public_profile_lookup(
    app: AppHandle,
    username: String,
) -> Result<PublicProfileView, String> {
    run(app, move |state, path| state.lookup(path, Some(username))).await
}

#[tauri::command]
pub(crate) async fn public_profile_refresh(app: AppHandle) -> Result<PublicProfileView, String> {
    run(app, |state, path| state.lookup(path, None)).await
}

#[tauri::command]
pub(crate) async fn public_profile_disconnect(app: AppHandle) -> Result<PublicProfileView, String> {
    run(app, Sandbox::disconnect).await
}

#[tauri::command]
pub(crate) async fn public_profile_mock_scenario(
    app: AppHandle,
    scenario: String,
) -> Result<PublicProfileView, String> {
    run(app, move |state, path| {
        if !state.transport.set_scenario(&scenario) {
            return Err(ClientError::new("invalid_input"));
        }
        state.status(path)
    })
    .await
}

#[cfg(feature = "e2e-tests")]
#[tauri::command]
pub(crate) async fn e2e_public_profile_advance_clock(
    app: AppHandle,
    milliseconds: i64,
) -> Result<PublicProfileView, String> {
    if crate::e2e_isolated() && (1..=31 * 86_400_000).contains(&milliseconds) {
        return run(app, move |state, path| {
            state.test_clock_offset_ms = state.test_clock_offset_ms.saturating_add(milliseconds);
            state.status(path)
        })
        .await;
    }
    let _ = (app, milliseconds);
    Err("Требуется изолированное тестовое окружение.".into())
}
