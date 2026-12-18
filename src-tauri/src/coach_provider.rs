//! Strictly opt-in transport for coach chat completions. The streaming path
//! exposes model prose as unverified text; provider tools are never allowed.
use reqwest::{redirect::Policy, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{LazyLock, Mutex},
    time::Duration,
};

const OPENAI_ENDPOINT: &str = "https://api.openai.com/v1/chat/completions";
const MAX_REQUEST_BYTES: usize = 96 * 1024;
const MAX_RESPONSE_BYTES: usize = 128 * 1024;
pub(crate) const MAX_CONTENT_BYTES: usize = 16 * 1024;

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ProviderConfig {
    Local {},
    Mock {},
    OpenAi { model: String },
    Compatible { base_url: String, model: String },
}

impl ProviderConfig {
    pub(crate) fn settings(&self) -> Result<(Url, &str, bool), String> {
        let (endpoint, model, openai) = match self {
            Self::Local {} | Self::Mock {} => {
                return Err("Локальный разбор не использует сетевой транспорт.".into())
            }
            Self::OpenAi { model } => (Url::parse(OPENAI_ENDPOINT).unwrap(), model.as_str(), true),
            Self::Compatible { base_url, model } => {
                (compatible_endpoint(base_url)?, model.as_str(), false)
            }
        };
        let model = model.trim();
        if model.is_empty()
            || model.len() > 128
            || model.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("Укажите допустимое имя модели (не более 128 байт, без пробелов).".into());
        }
        Ok((endpoint, model, openai))
    }

    pub(crate) fn is_local(&self) -> bool {
        matches!(self, Self::Local {})
    }
}

fn compatible_endpoint(base: &str) -> Result<Url, String> {
    let bad_url = || {
        "Укажите базовый HTTPS URL без учётных данных, параметров и фрагмента. HTTP доступен только на loopback.".to_string()
    };
    if base.len() > 1024 {
        return Err(bad_url());
    }
    let mut url = Url::parse(base.trim()).map_err(|_| bad_url())?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(bad_url());
    }
    // Only numeric loopback or exact localhost may use plain HTTP.
    // Replace localhost with its literal address so DNS/proxies cannot redirect it.
    if url.scheme() == "http" {
        match url.host() {
            Some(url::Host::Ipv4(ip)) if ip.is_loopback() => {}
            Some(url::Host::Ipv6(ip)) if ip.is_loopback() => {}
            Some(url::Host::Domain("localhost")) => {
                url.set_host(Some("127.0.0.1")).map_err(|_| bad_url())?
            }
            _ => return Err(bad_url()),
        }
    } else if url.scheme() != "https" || url.host().is_none() {
        return Err(bad_url());
    }
    url.path_segments_mut()
        .map_err(|_| bad_url())?
        .pop_if_empty()
        .extend(["chat", "completions"]);
    Ok(url)
}

pub(crate) async fn request(
    config: ProviderConfig,
    api_key: String,
    system_prompt: &str,
    context_json: &str,
) -> Result<String, String> {
    let mut response = post(&config, &api_key, system_prompt, context_json, Mode::Report).await?;
    let too_large = || "Ответ провайдера превышает разрешённый размер.".to_string();
    if response
        .content_length()
        .is_some_and(|n| n > MAX_RESPONSE_BYTES as u64)
    {
        return Err(too_large());
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if chunk.len() > MAX_RESPONSE_BYTES - data.len() {
            return Err(too_large());
        }
        data.extend_from_slice(&chunk);
    }
    completion_text(&data)
}

fn validated_key(key: &str, required: bool) -> Result<&str, String> {
    let key = key.trim_matches(' ');
    if key.len() > 2048
        || key.chars().any(|c| c.is_control() || c.is_whitespace())
        || (required && key.is_empty())
    {
        return Err("Укажите допустимый API-ключ для выбранного провайдера.".into());
    }
    Ok(key)
}

pub(crate) fn validate_key_for(config: &ProviderConfig, key: &str) -> Result<(), String> {
    let (_, _, required) = config.settings()?;
    validated_key(key, required).map(|_| ())
}

pub(crate) fn credential_scope(config: &ProviderConfig) -> Result<String, String> {
    let (endpoint, _, _) = config.settings()?;
    Ok(endpoint.to_string())
}

#[tauri::command]
pub(crate) async fn coach_models(
    config: ProviderConfig,
    api_key: String,
    use_stored: bool,
) -> Result<Vec<String>, String> {
    let (mut endpoint, _, required) = config.settings()?;
    let secret = if use_stored {
        crate::coach_secret::read(&credential_scope(&config)?)?
            .ok_or("Сохранённый ключ не найден.")?
    } else {
        api_key
    };
    let key = validated_key(&secret, required)?;
    endpoint
        .path_segments_mut()
        .map_err(|_| "Некорректный адрес")?
        .pop()
        .pop()
        .push("models");
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| "Ошибка сетевого клиента.")?;
    let mut request = client.get(endpoint);
    if !key.is_empty() {
        request = request.bearer_auth(key)
    }
    let mut response = request.send().await.map_err(network_error)?;
    if !response.status().is_success() {
        return Err(provider_error(response, None).await);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if body.len() + chunk.len() > 2 * 1024 * 1024 {
            return Err("Слишком большой список моделей.".into());
        }
        body.extend(chunk);
    }
    let value: Value =
        serde_json::from_slice(&body).map_err(|_| "Ответ /models не содержит JSON.")?;
    let models = value["data"]
        .as_array()
        .ok_or("Неверный формат списка моделей /models.")?;
    Ok(models
        .iter()
        .filter_map(|m| m["id"].as_str())
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && !id.chars().any(|c| c.is_control() || c.is_whitespace())
                && (key.is_empty() || !id.contains(key))
        })
        .take(4096)
        .map(str::to_owned)
        .collect())
}

// Only the last verified transport is remembered. The random salt and digest
// never leave this process. Changing credentials, endpoint or model resets SSE.
static STREAM_SCOPE: Mutex<Option<u64>> = Mutex::new(None);
fn scope(config: &ProviderConfig, key: &str) -> Result<u64, String> {
    static SALT: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let (endpoint, model, openai) = config.settings()?;
    Ok(SALT.hash_one((endpoint, model, openai, validated_key(key, openai)?)))
}

#[tauri::command]
pub(crate) async fn coach_probe(
    config: ProviderConfig,
    api_key: String,
    use_stored: bool,
) -> Result<String, String> {
    let secret = if use_stored {
        crate::coach_secret::read(&credential_scope(&config)?)?
            .ok_or("Сохранённый ключ не найден.")?
    } else {
        api_key
    };
    let key = secret.trim_matches(' ');
    let id = scope(&config, key)?;
    *STREAM_SCOPE.lock().unwrap() = None;
    let test = |stream| {
        completion(
            &config,
            key,
            "Reply only with OK.",
            "Test",
            Mode::Probe(stream),
            |_| {},
        )
    };
    let result = test(false)
        .await
        .inspect_err(|reason| eprintln!("AI probe JSON · {reason}"))?;
    let preview = safe_excerpt(&result.text, key);
    let streaming = match test(true).await {
        Ok(answer) if answer.sse => {
            *STREAM_SCOPE.lock().unwrap() = Some(id);
            format!("SSE работает (HTTP {}).", answer.status)
        }
        Ok(answer) => format!(
            "На stream=true получен JSON (HTTP {}). Используется обычный запрос.",
            answer.status
        ),
        Err(reason) => format!("Поток отключён, используется обычный запрос. {reason}"),
    };
    let summary = format!(
        "POST /chat/completions · HTTP {} · таймаут 45 с. {streaming}",
        result.status
    );
    eprintln!("AI probe · {summary}");
    Ok(format!("Ответ модели: «{preview}». {summary}"))
}

#[derive(Clone, Copy)]
enum Mode {
    Report,
    Probe(bool),
    Chat(bool),
}
impl Mode {
    fn stream(self) -> bool {
        matches!(self, Self::Probe(true) | Self::Chat(true))
    }
    fn diagnostic_key(self, key: &str) -> Option<&str> {
        matches!(self, Self::Probe(_)).then_some(key)
    }
}

pub(crate) fn check_chat_size(
    config: &ProviderConfig,
    system: &str,
    payload: &str,
) -> Result<(), String> {
    // false is a byte longer than true. The probe may change between preview and send.
    request_body(config, system, payload, Mode::Chat(false)).map(drop)
}

fn request_body(
    config: &ProviderConfig,
    system_prompt: &str,
    context_json: &str,
    mode: Mode,
) -> Result<Vec<u8>, String> {
    let stream = mode.stream();
    let limit = if matches!(mode, Mode::Probe(_)) {
        512
    } else {
        2048
    };
    let (_, model, openai) = config.settings()?;
    let mut body = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system_prompt},
            {"role": "user", "content": context_json}
        ],
        "stream": stream
    });
    if matches!(mode, Mode::Report) {
        body["response_format"] = json!({"type": "json_object"});
    }
    let limit_field = if openai {
        "max_completion_tokens"
    } else {
        "max_tokens"
    };
    body[limit_field] = json!(limit);
    let bytes =
        serde_json::to_vec(&body).map_err(|_| "Не удалось сформировать запрос.".to_string())?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err("Запрос AI Coach превышает разрешённый размер.".into());
    }
    Ok(bytes)
}

async fn post(
    config: &ProviderConfig,
    api_key: &str,
    system_prompt: &str,
    context_json: &str,
    mode: Mode,
) -> Result<reqwest::Response, String> {
    let (endpoint, _, openai) = config.settings()?;
    let key = validated_key(api_key, openai)?;
    let bytes = request_body(config, system_prompt, context_json, mode)?;
    let client = reqwest::Client::builder()
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .no_proxy()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|_| "Не удалось инициализировать сетевой клиент.".to_string())?;
    let req = client
        .post(endpoint)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(bytes);
    let req = if key.is_empty() {
        req
    } else {
        let mut auth = reqwest::header::HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| "Укажите допустимый API-ключ для выбранного провайдера.".to_string())?;
        auth.set_sensitive(true);
        req.header(reqwest::header::AUTHORIZATION, auth)
    };

    let response = req.send().await.map_err(network_error)?;
    if !response.status().is_success() {
        return Err(provider_error(response, mode.diagnostic_key(key)).await);
    }
    Ok(response)
}

pub(crate) async fn request_stream(
    config: ProviderConfig,
    api_key: String,
    system_prompt: &str,
    context_json: &str,
    on_chunk: impl FnMut(&str),
) -> Result<String, String> {
    let key = api_key.trim_matches(' ');
    let id = scope(&config, key)?;
    let stream = *STREAM_SCOPE.lock().unwrap() == Some(id);
    let result = completion(
        &config,
        key,
        system_prompt,
        context_json,
        Mode::Chat(stream),
        on_chunk,
    )
    .await;
    if stream && !result.as_ref().is_ok_and(|answer| answer.sse) {
        // Never repeat a paid request or resend replay context automatically.
        let mut verified = STREAM_SCOPE.lock().unwrap();
        if *verified == Some(id) {
            *verified = None;
        }
    }
    result.map(|answer| answer.text)
}

#[derive(Debug)]
struct Answer {
    text: String,
    sse: bool,
    status: u16,
}

async fn completion(
    config: &ProviderConfig,
    key: &str,
    system: &str,
    context: &str,
    mode: Mode,
    on_chunk: impl FnMut(&str),
) -> Result<Answer, String> {
    let endpoint = "POST /chat/completions · таймаут 45 с";
    let response = post(config, key, system, context, mode)
        .await
        .map_err(|e| format!("{endpoint} · {e}"))?;
    let status = response.status().as_u16();
    read_completion(response, key, mode, on_chunk)
        .await
        .map_err(|e| format!("{endpoint} · HTTP {status} · {e}"))
}

async fn read_completion(
    mut response: reqwest::Response,
    key: &str,
    mode: Mode,
    mut on_chunk: impl FnMut(&str),
) -> Result<Answer, String> {
    let status = response.status().as_u16();
    let mut frames = StreamParser {
        diagnostic_key: mode.diagnostic_key(key),
        require_stop: matches!(mode, Mode::Chat(_)),
        ..Default::default()
    };
    let mut remaining = MAX_RESPONSE_BYTES;
    let mut prefix = Vec::new();
    let mut sse = None;
    let mut delivered = 0;
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        remaining = remaining
            .checked_sub(chunk.len())
            .ok_or("Ответ превышает 128 КиБ.")?;
        // Sniff the payload. Some proxies send SSE under application/json and vice versa.
        if sse != Some(true) {
            prefix.extend_from_slice(&chunk);
            let start = prefix
                .strip_prefix(b"\xef\xbb\xbf")
                .unwrap_or(&prefix)
                .trim_ascii_start();
            if start.is_empty() || start[0] == 0xef {
                continue;
            }
            if matches!(start[0], b'{' | b'[') {
                sse = Some(false);
                continue;
            }
            sse = Some(true);
            frames.push(start)?;
            prefix.clear();
        } else {
            frames.push(&chunk)?;
        }
        // Keep enough trailing bytes to detect credentials echoed across frames.
        if !key.is_empty() && frames.content.contains(key) {
            return Err("Провайдер вернул ключ. Ответ скрыт.".into());
        }
        let mut end = frames
            .content
            .len()
            .saturating_sub(key.len().saturating_sub(1));
        while !frames.content.is_char_boundary(end) {
            end -= 1;
        }
        if end > delivered {
            on_chunk(&frames.content[delivered..end]);
            delivered = end;
        }
        if frames.done {
            break;
        }
    }
    let text = if sse == Some(true) {
        frames.finish()?
    } else {
        let body = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&prefix);
        parse_completion(
            body,
            mode.diagnostic_key(key),
            matches!(mode, Mode::Chat(_)),
        )?
    };
    if !key.is_empty() && text.contains(key) {
        return Err("Провайдер вернул ключ. Ответ скрыт.".into());
    }
    if delivered < text.len() {
        on_chunk(&text[delivered..]);
    }
    Ok(Answer {
        text,
        sse: sse == Some(true),
        status,
    })
}

fn check_message(message: &Value) -> Result<(), String> {
    // Compatible gateways often serialize absent optional fields as [] or "".
    let present = |v: &Value| !v.is_null() && !v.as_str().is_some_and(|s| s.trim().is_empty());
    if present(&message["refusal"]) {
        return Err("Модель отказалась отвечать (refusal).".into());
    }
    if present(&message["tool_calls"])
        && !message["tool_calls"].as_array().is_some_and(Vec::is_empty)
    {
        return Err("Модель запросила вызов инструмента (tool_calls).".into());
    }
    if present(&message["function_call"])
        && !message["function_call"].as_object().is_some_and(|o| {
            o.iter()
                .all(|(k, v)| matches!(k.as_str(), "name" | "arguments") && !present(v))
        })
    {
        return Err("Модель запросила вызов функции (function_call).".into());
    }
    Ok(())
}

fn finish_reason(choice: &Value) -> Result<bool, String> {
    match choice["finish_reason"].as_str() {
        Some("stop" | "end_turn") => Ok(true),
        None if choice["finish_reason"].is_null() => Ok(false),
        Some("length" | "max_tokens") => Err(
            "finish_reason=length: исчерпан лимит токенов, возможно на рассуждения модели.".into(),
        ),
        Some("content_filter") => Err("Провайдер заблокировал ответ (content_filter).".into()),
        _ => Err("Не поддерживается значение finish_reason.".into()),
    }
}

// serde_json::Value otherwise silently keeps the last duplicate, even for
// escaped keys. Check the whole envelope before interpreting fields.
pub(crate) fn unique_json(data: &[u8]) -> serde_json::Result<Value> {
    checked_json(data, None)
}

// Only saved turns may recover from a duplicate by dropping the entire
// optional binding. The provider and replacement revision remain strict.
pub(crate) fn saved_turn_json(data: &[u8]) -> serde_json::Result<Value> {
    match unique_json(data) {
        Err(error) if error.is_data() => checked_json(data, Some("visual_answer_v1")),
        result => result,
    }
}

fn checked_json(data: &[u8], omit_root: Option<&str>) -> serde_json::Result<Value> {
    use serde::de::{self, MapAccess, SeqAccess, Visitor};
    struct Unique(Value);
    struct Check<'a>(Option<&'a str>);
    impl<'de> Deserialize<'de> for Unique {
        fn deserialize<D: de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_any(Check(None)).map(Unique)
        }
    }
    impl<'de> Visitor<'de> for Check<'_> {
        type Value = Value;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("JSON with unique keys")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
            let mut out = serde_json::Map::new();
            while let Some(key) = map.next_key::<String>()? {
                if self.0 == Some(key.as_str()) {
                    map.next_value::<Value>()?;
                    continue;
                }
                if out.contains_key(&key) {
                    return Err(de::Error::custom("duplicate key"));
                }
                out.insert(key, map.next_value::<Unique>()?.0);
            }
            Ok(Value::Object(out))
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
            let mut out = Vec::new();
            while let Some(Unique(value)) = seq.next_element()? {
                out.push(value);
            }
            Ok(Value::Array(out))
        }
        fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
            Ok(v.into())
        }
        fn visit_str<E>(self, v: &str) -> Result<Value, E> {
            Ok(v.into())
        }
        fn visit_unit<E>(self) -> Result<Value, E> {
            Ok(Value::Null)
        }
        fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
            Ok(v.into())
        }
        fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
            Ok(v.into())
        }
        fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
            Ok(v.into())
        }
    }
    let mut parser = serde_json::Deserializer::from_slice(data);
    let value = de::Deserializer::deserialize_any(&mut parser, Check(omit_root))?;
    parser.end()?;
    Ok(value)
}

fn parse_json(data: &[u8], key: Option<&str>) -> Result<Value, String> {
    let row = unique_json(data).map_err(|e| {
        let mut msg = format!(
            "Ошибка разбора JSON, строка {}, столбец {} ({:?}).",
            e.line(),
            e.column(),
            e.classify()
        );
        if let Some(key) = key {
            let text = String::from_utf8_lossy(data);
            if !text.trim().starts_with('{') {
                msg.push_str(&safe_excerpt(&text, key));
            }
        }
        msg
    })?;
    if !row["error"].is_null() || (row["choices"].is_null() && row["message"].is_string()) {
        return Err(format!("Ошибка провайдера. {}", explain_error(&row, key)));
    }
    Ok(row)
}

#[derive(Default)]
struct StreamParser<'a> {
    require_stop: bool,
    line: Vec<u8>,
    event: Vec<u8>,
    content: String,
    stop: bool,
    done: bool,
    diagnostic_key: Option<&'a str>,
}

impl StreamParser<'_> {
    fn push(&mut self, data: &[u8]) -> Result<(), String> {
        for byte in data {
            if *byte == b'\n' {
                let line = std::mem::take(&mut self.line);
                let line = line.trim_ascii();
                if line.is_empty() {
                    self.flush()?;
                } else if let Some(payload) = line.strip_prefix(b"data:") {
                    // Handle consecutive data lines with omitted event separators.
                    if self.event.ends_with(b"}") && payload.trim_ascii_start().starts_with(b"{")
                        || payload.trim_ascii() == b"[DONE]"
                    {
                        self.flush()?;
                    }
                    if !self.event.is_empty() {
                        self.event.push(b'\n');
                    }
                    self.event.extend_from_slice(payload.trim_ascii());
                } else if line.starts_with(b"{") || line == b"[DONE]" {
                    self.flush()?;
                    self.complete_event(line)?;
                } else if ![b":".as_slice(), b"id:", b"event:", b"retry:"]
                    .iter()
                    .any(|p| line.starts_with(p))
                {
                    return Err(format!(
                        "Ожидался JSON или SSE. {}",
                        self.diagnostic_key
                            .map(|key| safe_excerpt(&String::from_utf8_lossy(line), key))
                            .unwrap_or_default()
                    ));
                }
            } else {
                self.line.push(*byte);
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        if self.event.is_empty() {
            return Ok(());
        }
        let data = std::mem::take(&mut self.event);
        self.complete_event(&data)
    }

    fn complete_event(&mut self, event: &[u8]) -> Result<(), String> {
        if self.done {
            return Err("SSE: данные после [DONE].".into());
        }
        if event == b"[DONE]" {
            self.done = true;
            return Ok(());
        }
        let row = parse_json(event, self.diagnostic_key)?;
        if row["choices"].is_null() && !row["usage"].is_null() {
            return Ok(());
        }
        let choices = row["choices"]
            .as_array()
            .ok_or("SSE: отсутствует choices.")?;
        if choices.is_empty() {
            return Ok(());
        }
        let [choice] = choices.as_slice() else {
            return Err("SSE: ожидался один вариант ответа.".into());
        };
        if self.stop || (!choice["index"].is_null() && choice["index"] != 0) {
            return Err("SSE: неожиданный вариант или данные после stop.".into());
        }
        self.stop = finish_reason(choice)?;
        if !choice["message"].is_null() && !choice["delta"].is_null() || !choice["text"].is_null() {
            return Err("SSE: неоднозначный источник текста.".into());
        }
        let delta = if choice["delta"].is_null() {
            &choice["message"]
        } else {
            &choice["delta"]
        };
        if delta.is_null() && self.stop {
            return Ok(());
        }
        if !delta.is_object() {
            return Err("SSE: отсутствует delta.".into());
        }
        check_message(delta)?;
        if let Some(content) = delta["content"].as_str() {
            if content.len() > MAX_CONTENT_BYTES - self.content.len() {
                return Err("Текст ответа превышает 16 КиБ.".into());
            }
            self.content.push_str(content);
        } else if !delta["content"].is_null() {
            return Err("SSE: delta.content должен быть строкой.".into());
        }
        Ok(())
    }

    fn finish(mut self) -> Result<String, String> {
        self.push(b"\n\n")?;
        if !self.stop && (self.require_stop || !self.done) {
            return Err("SSE оборвался без finish_reason=stop.".into());
        }
        if self.content.trim().is_empty() {
            return Err("SSE: модель не вернула текст в delta.content.".into());
        }
        Ok(self.content)
    }
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "Провайдер не ответил за отведённое время. Автоповтор отключён.".into()
    } else {
        "Не удалось связаться с провайдером. Проверьте сеть и адрес.".into()
    }
}

// Never relay arbitrary provider text (it may echo Authorization or replay data).
fn provider_hint(error: &Value) -> &'static str {
    let code = error["code"]
        .as_str()
        .or_else(|| error["type"].as_str())
        .unwrap_or("");
    let message = error["message"].as_str().unwrap_or("").to_ascii_lowercase();
    match code {
        "model_not_found" | "model_access_denied" => {
            "Модель не найдена или недоступна этому ключу."
        }
        "invalid_api_key" | "authentication_error" => "Провайдер отклонил API-ключ.",
        "insufficient_quota" => "Исчерпана квота аккаунта.",
        "context_length_exceeded" => "Запрос превышает контекст модели.",
        "unsupported_parameter" => "Модель не поддерживает один из параметров запроса.",
        _ if message.contains("model")
            && (message.contains("not found")
                || message.contains("access")
                || message.contains("does not exist")) =>
        {
            "Проверьте имя модели и права доступа."
        }
        _ if message.contains("api key") || message.contains("authentication") => {
            "Ошибка аутентификации. Проверьте API-ключ."
        }
        _ if message.contains("response_format") => "Модель отклонила формат JSON.",
        _ if message.contains("stream") => "Проверьте поддержку потоковой генерации.",
        _ if message.contains("max_tokens") => "Проверьте поддержку max_tokens.",
        _ => "",
    }
}

fn safe_excerpt(text: &str, key: &str) -> String {
    let filtered: String = text
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .collect();
    let lower = filtered.to_ascii_lowercase();
    if (!key.is_empty() && (filtered.contains(key) || lower.contains(&key.to_ascii_lowercase())))
        || [
            "authorization",
            "bearer ",
            "sk-",
            "api_key",
            "api-key",
            "access_token",
            "password",
            "secret",
            "token=",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
    {
        return "[ответ скрыт из-за возможных учётных данных]".into();
    }
    filtered
        .split_whitespace()
        .map(|word| {
            if word.len() > 32 && word.is_ascii() {
                "[…]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect()
}

fn explain_error(value: &Value, key: Option<&str>) -> String {
    let error = if value["error"].is_null() {
        value
    } else {
        &value["error"]
    };
    let mut hint = provider_hint(error).to_owned();
    if let Some(key) = key {
        if let Some(message) = error["message"]
            .as_str()
            .or_else(|| error["detail"].as_str())
            .or_else(|| error.as_str())
            .or_else(|| error["code"].as_str())
        {
            hint.push(' ');
            hint.push_str(&safe_excerpt(message, key));
        }
    }
    hint
}
async fn provider_error(mut response: reqwest::Response, key: Option<&str>) -> String {
    let status = response.status();
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if body.len() + chunk.len() <= 16384 => body.extend(chunk),
            Ok(None) => break,
            Ok(Some(_)) => {
                return format!(
                    "HTTP {} · {} Тело ошибки превышает 16 КиБ.",
                    status.as_u16(),
                    status_error(status)
                )
            }
            Err(e) => return format!("HTTP {} · {}", status.as_u16(), network_error(e)),
        }
    }
    let value = serde_json::from_slice::<Value>(&body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()));
    let reason = explain_error(&value, key);
    format!(
        "HTTP {} · {} {reason}",
        status.as_u16(),
        status_error(status)
    )
}

fn status_error(status: StatusCode) -> String {
    // No response body or untrusted provider URL is included in errors.
    match status {
        StatusCode::UNAUTHORIZED => "Проверьте API-ключ и адрес провайдера.".into(),
        StatusCode::FORBIDDEN => "Нет доступа. Проверьте права ключа на модель и проект.".into(),
        StatusCode::NOT_FOUND => "Проверьте базовый URL и имя модели.".into(),
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => {
            "Истекло время ожидания у провайдера.".into()
        }
        StatusCode::TOO_MANY_REQUESTS => {
            "Достигнут лимит запросов или баланса. Автоповтор отключён.".into()
        }
        val if val.is_redirection() => {
            "Провайдер запросил перенаправление. Оно отключено; проверьте базовый URL.".into()
        }
        _ => "Сбой провайдера. Проверьте параметры запроса и совместимость API.".into(),
    }
}

fn completion_text(data: &[u8]) -> Result<String, String> {
    parse_completion(data, None, true)
}

fn parse_completion(data: &[u8], key: Option<&str>, strict: bool) -> Result<String, String> {
    let result = parse_json(data, key)?;
    let choices = result["choices"]
        .as_array()
        .ok_or("JSON: отсутствует массив choices.")?;
    let [choice] = choices.as_slice() else {
        return Err("JSON: ожидался один вариант ответа.".into());
    };
    if !finish_reason(choice)? && strict {
        return Err("JSON: нет finish_reason=stop.".into());
    }
    if (!choice["index"].is_null() && choice["index"] != 0)
        || !choice["delta"].is_null()
        || (!choice["message"].is_null() && !choice["text"].is_null())
    {
        return Err("JSON: неоднозначный вариант ответа.".into());
    }
    let message = &choice["message"];
    check_message(message)?;
    let content = message["content"]
        .as_str()
        .or_else(|| {
            if !strict {
                choice["text"].as_str()
            } else {
                None
            }
        })
        .ok_or("JSON: отсутствует message.content.")?;
    if content.trim().is_empty() {
        return Err("JSON: пустой message.content.".into());
    }
    if content.len() > MAX_CONTENT_BYTES {
        return Err("Текст ответа превышает 16 КиБ.".into());
    }
    Ok(content.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p3_openai_and_compatible_check_final_wrapped_bytes() {
        for config in [
            ProviderConfig::OpenAi {
                model: "model".into(),
            },
            ProviderConfig::Compatible {
                model: "model".into(),
                base_url: "https://example.com/v1".into(),
            },
        ] {
            let overhead = request_body(&config, "system", "", Mode::Chat(false))
                .unwrap()
                .len();
            let input = "x".repeat(MAX_REQUEST_BYTES - overhead);
            check_chat_size(&config, "system", &input).unwrap();
            assert!(check_chat_size(&config, "system", &(input.clone() + "x")).is_err());
            assert!(check_chat_size(&config, "system", &"\"".repeat(input.len())).is_err());
            let body: Value = serde_json::from_slice(
                &request_body(&config, "system", &input, Mode::Chat(true)).unwrap(),
            )
            .unwrap();
            assert_eq!(body["messages"][1]["content"], input);
            assert!(body.get("response_format").is_none());
        }
    }

    #[test]
    fn p3_frames_reject_duplicate_keys_and_ambiguous_messages() {
        for data in [
            r#"{"choices":[{"message":{"content":"a","content":"b"},"finish_reason":"stop"}]}"#,
            r#"{"choices":[{"message":{"content":"a"},"finish_reason":"length","finish_reason":"stop"}]}"#,
            r#"{"choices":[{"message":{"content":"a"},"index":1,"finish_reason":"stop"}]}"#,
        ] {
            assert!(
                parse_completion(data.as_bytes(), None, true).is_err(),
                "{data}"
            );
        }
        let mut parser = StreamParser::default();
        assert!(parser.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"message\":{\"content\":\"other\"},\"finish_reason\":\"stop\"}]}\n\n").is_err());
    }

    #[test]
    fn compatible_empty_placeholders_are_not_calls_or_refusals() {
        let message = json!({"content":"OK", "refusal":"", "tool_calls":[],
            "function_call":{"name":"","arguments":""}});
        let data = json!({"choices":[{"message": message,"finish_reason":"stop"}]});
        assert_eq!(
            parse_completion(data.to_string().as_bytes(), None, false).unwrap(),
            "OK"
        );
        let mut parser = StreamParser::default();
        parser
            .push(format!("data: {data}\n\ndata: [DONE]\n\n").as_bytes())
            .unwrap();
        assert_eq!(parser.finish().unwrap(), "OK");
        for bad in [
            json!({"function_call":{"name":"run"}}),
            json!({"function_call":{"arguments":"{}"}}),
            json!({"tool_calls":[{}]}),
            json!({"refusal":"declined"}),
        ] {
            assert!(check_message(&bad).is_err());
        }
    }

    #[test]
    fn stream_handles_split_utf8_and_rejects_bad_termination_and_tools() {
        let wire = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Ввод\"},\"finish_reason\":null}]}\r\n\r\n"
            .to_owned() + "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let mut parser = StreamParser::default();
        for byte in wire.as_bytes() {
            parser.push(&[*byte]).unwrap();
        }
        assert_eq!(parser.finish().unwrap(), "Ввод");
        let mut incomplete = StreamParser::default();
        incomplete
            .push(wire.split("\r\n\r\n").next().unwrap().as_bytes())
            .unwrap();
        assert!(incomplete.finish().is_err());
        let mut tool = StreamParser::default();
        assert!(tool.push(b"data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{}]},\"finish_reason\":null}]}\n\n").is_err());
    }

    #[test]
    fn streamed_prose_reaches_callback_and_is_not_json_mode() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&mut client);
            let mut line = String::new();
            let mut length = 0;
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse::<usize>().unwrap();
                    }
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["stream"], true);
            assert!(body.get("response_format").is_none());
            let response = concat!(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello \"},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"world\"},\"finish_reason\":null}]}\n\n",
                "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
            );
            write!(client, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}", response.len()).unwrap();
        });
        let mut delivered = String::new();
        let answer = tauri::async_runtime::block_on(completion(
            &ProviderConfig::Compatible {
                base_url: format!("http://{address}/v1"),
                model: "mock".into(),
            },
            "",
            "system",
            "{}",
            Mode::Chat(true),
            |chunk| delivered.push_str(chunk),
        ))
        .unwrap();
        server.join().unwrap();
        assert_eq!(answer.text, "Hello world");
        assert_eq!(delivered, answer.text);
    }

    #[test]
    fn probe_json_then_sse_and_compatibility_fallback() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for (stream,status,response) in [
                (false,"200 OK",r#"{"choices":[{"message":{"content":"OK"}}]}"#),
                (true,"200 OK","data:{\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking\"}}]}\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}"),
                (false,"200 OK",r#"{"choices":[{"message":{"content":"Answer"},"finish_reason":"stop"}]}"#),
                (false,"403 Forbidden",r#"{"error":{"code":"model_access_denied","message":"no access mock-key"}}"#),
            ]{
                let (mut client,_)=listener.accept().unwrap();
                let mut reader=BufReader::new(&mut client);
                let mut line=String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /v1/chat/completions "));
                let mut len=0;
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap()>0);
                    if line=="\r\n"{break;}
                    if let Some(value)=line.to_ascii_lowercase().strip_prefix("content-length:"){len=value.trim().parse().unwrap();}
                }
                let mut body=vec![0;len];
                reader.read_exact(&mut body).unwrap();
                let value:Value=serde_json::from_slice(&body).unwrap();
                assert_eq!(value["stream"],stream);
                assert!(value.get("response_format").is_none());
                write!(client,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}",response.len()).unwrap();
            }
        });
        let config = ProviderConfig::Compatible {
            base_url: format!("http://{address}/v1"),
            model: "deepseek-v4.1-flash-1017".into(),
        };
        let test = || {
            tauri::async_runtime::block_on(coach_probe(config.clone(), "mock-key".into(), false))
        };
        let answer = test().unwrap();
        assert!(
            answer.contains("«OK»") && answer.contains("finish_reason=length"),
            "{answer}"
        );
        let chat = tauri::async_runtime::block_on(request_stream(
            config.clone(),
            "mock-key".into(),
            "system",
            "{}",
            |_| {},
        ))
        .unwrap();
        assert_eq!(chat, "Answer");
        let denied = test().unwrap_err();
        assert!(
            denied.contains("HTTP 403")
                && denied.contains("Модель")
                && !denied.contains("mock-key"),
            "{denied}"
        );
        server.join().unwrap();
    }

    #[test]
    fn tolerant_frames_and_safe_errors() {
        for end in [
            "data: [DONE]",
            "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}",
        ] {
            let mut parser = StreamParser::default();
            parser.push(format!(":keepalive\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"ok\"}}}}]}}\r\n{end}").as_bytes()).unwrap();
            assert_eq!(parser.finish().unwrap(), "ok");
        }
        let error = parse_json(
            br#"{"error":{"message":"no such model"}}"#,
            Some("mock-key"),
        )
        .unwrap_err();
        assert!(error.contains("no such model"));
        assert!(!safe_excerpt("mock-key", "mock-key").contains("mock-key"));
        assert!(parse_json(b"{bad", Some("mock-key"))
            .unwrap_err()
            .contains("JSON"));
    }

    #[test]
    fn endpoint_is_scoped_and_plain_http_only_allows_loopback() {
        assert_eq!(
            compatible_endpoint("https://example.com/v1/")
                .unwrap()
                .as_str(),
            "https://example.com/v1/chat/completions"
        );
        assert_eq!(
            compatible_endpoint("http://localhost:11434/v1")
                .unwrap()
                .as_str(),
            "http://127.0.0.1:11434/v1/chat/completions"
        );
        assert!(compatible_endpoint("http://[::1]:11434/v1").is_ok());
        for malformed in [
            "http://localhost.example.com/v1",
            "http://192.168.1.1",
            "https://alice:secret@example.com/v1",
            "https://example.com/v1?token=secret",
            "https://example.com/v1#token",
            "file:///etc/passwd",
        ] {
            let error = compatible_endpoint(malformed).unwrap_err();
            assert!(!error.contains("secret"));
        }
    }

    #[test]
    fn protocol_rejects_truncation_tool_calls_and_echoes_no_error_text() {
        let body = |finish: &str, message: Value| {
            serde_json::to_vec(&json!({"choices":[{"finish_reason":finish, "message":message}]}))
                .unwrap()
        };
        let message = json!({"content":"{\"cards\":[]}"});
        assert_eq!(
            completion_text(&body("stop", message.clone())).unwrap(),
            "{\"cards\":[]}"
        );
        assert!(completion_text(&body("length", message)).is_err());
        assert!(
            completion_text(&body("stop", json!({"content":"{}", "tool_calls":[{}]}))).is_err()
        );
        assert!(!completion_text(br#"{"error":{"message":"secret"}}"#)
            .unwrap_err()
            .contains("secret"));
    }

    #[test]
    fn localhost_transport_checks_request_and_rejects_unsanitized_errors() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for (status, response) in [
                (
                    "200 OK",
                    r#"{"choices":[{"finish_reason":"stop","message":{"content":"{\"cards\":[]}"}}]}"#,
                ),
                ("429 Too Many Requests", "never echo provider text or a key"),
            ] {
                let (mut client, _) = listener.accept().unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&mut client);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /v1/chat/completions "));
                let (mut length, mut auth) = (0, false);
                loop {
                    line.clear();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    let (name, value) = line.split_once(':').unwrap();
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse::<usize>().unwrap();
                    }
                    if name.eq_ignore_ascii_case("authorization") {
                        auth = value.trim() == "Bearer mock-key";
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let json: Value = serde_json::from_slice(&body).unwrap();
                assert!(auth);
                assert!(!String::from_utf8_lossy(&body).contains("mock-key"));
                assert_eq!(json["messages"][1]["content"], "{\"evidence\":[]}");
                assert_eq!(json["max_tokens"], 2048);
                write!(client, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{response}", response.len()).unwrap();
            }
        });
        let config = || ProviderConfig::Compatible {
            base_url: format!("http://{address}/v1"),
            model: "test-model".into(),
        };
        let invoke = || {
            tauri::async_runtime::block_on(request(
                config(),
                "mock-key".into(),
                "Return JSON",
                r#"{"evidence":[]}"#,
            ))
        };
        assert_eq!(invoke().unwrap(), "{\"cards\":[]}");
        let error = invoke().unwrap_err();
        assert!(error.contains("лимит"));
        assert!(!error.contains("provider text"));
        server.join().unwrap();
    }
}
