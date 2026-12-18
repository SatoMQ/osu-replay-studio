use super::{
    answer, import, parse_answer, reference, wire_context, Draft, ProviderConfig, Turn,
    MIN_EVIDENCE,
};
use crate::coach_validation::Card;
use serde_json::{json, Value};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    version: u8,
    #[serde(default)]
    evidence: Vec<String>,
    #[serde(default)]
    findings: Vec<String>,
    #[serde(default)]
    visuals: Vec<String>,
    #[serde(default)]
    retests: Vec<String>,
}

// The caller resolves evidence against the native entries separately. Every
// descriptor in v1 belongs to the one protected finding of this question.
pub(super) fn select(raw: &str, catalog: &Value) -> Option<Value> {
    if raw.len() > 2048 || !raw.trim_start().starts_with('{') || catalog["version"] != 1 {
        return None;
    }
    let choice: Choice = serde_json::from_str(raw).ok()?;
    if choice.version != 1
        || choice.evidence.len() > 16
        || choice.evidence.iter().any(|id| id != "focus")
    {
        return None;
    }
    let mut result =
        json!({"version":1,"evidence":if choice.evidence.is_empty() {vec![]} else {vec!["focus"]}});
    for (key, values) in [
        ("findings", choice.findings),
        ("visuals", choice.visuals),
        ("retests", choice.retests),
    ] {
        let mut selected = Vec::new();
        if values.len() > 8 {
            return None;
        }
        for id in values {
            if !catalog[key].as_array()?.iter().any(|value| value == &id) {
                return None;
            }
            if !selected.contains(&id) {
                selected.push(id);
            }
        }
        result[key] = json!(selected);
    }
    if result["retests"] == json!(["entry"])
        && !result["visuals"].as_array()?.contains(&json!("timing"))
    {
        return None;
    }
    Some(result)
}

impl Draft {
    pub(super) fn is_current(&self, state: &crate::CoachState) -> bool {
        self.replay == state.replay_id
            && !self.fingerprint.is_empty()
            && state
                .source
                .as_ref()
                .is_some_and(|source| source.fingerprint == self.fingerprint)
    }

    pub(super) fn cards(&self) -> Result<Vec<Card>, String> {
        if self.repeat_advice {
            return Ok(vec![]);
        }
        answer::select(
            &self.question,
            self.previous_question.as_deref(),
            &self.payload["evidence"],
        )
    }

    pub(super) fn summary(&self, cards: &[Card]) -> String {
        if self.repeat_advice {
            return if self.question.chars().any(|c|('А'..='я').contains(&c)) {
                "Что изменилось в новой попытке на этом участке? Сравни результат с предыдущей проверкой при тех же модах и скорости. Повтор записи показывает только прежнюю игру."
            } else {"What changed on this section in a new attempt at the same speed and mods? Playing the recording again only shows the original result."}.into();
        }
        answer::summary(
            &self.question,
            self.previous_question.as_deref(),
            &self.payload["evidence"],
            &self.payload["comparable_replays"],
            cards,
        )
    }

    pub(super) fn finish(&self, raw: &str, cards: Vec<Card>) -> Result<Value, String> {
        let context = &self.payload["evidence"];
        let catalog = &context["catalog"];
        let parsed = parse_answer(raw, context);
        // Count the escaped text against the preflight reserve, excluding JSON quotes.
        if self.replay.is_some()
            && serde_json::to_vec(&parsed.text)
                .map_err(|_| super::store::ERROR)?
                .len()
                > super::MAX_MARKDOWN_JSON_BYTES + 2
        {
            return Err("Текст ответа слишком велик для сохранения.".into());
        }
        let provider = match &self.config {
            ProviderConfig::Local {} => "Локальные измерения",
            ProviderConfig::Mock {} => "Имитация провайдера",
            ProviderConfig::OpenAi { .. } => "OpenAI",
            ProviderConfig::Compatible { .. } => "Совместимый провайдер",
        };
        let local = matches!(
            self.config,
            ProviderConfig::Local {} | ProviderConfig::Mock {}
        );
        let mut payload = json!({"question":self.question,"markdown":parsed.text,"provider":provider,"local":local,
            "report":{"context":context,"cards":cards,"evidence_refs":parsed.references},
            "comparable_replays":self.payload["comparable_replays"]});
        if !parsed.valid {
            payload["report"]["cards"] = json!([]);
            return Ok(payload);
        }
        let mut choice = parsed
            .choice
            .unwrap_or_else(|| json!({"version":1,"findings":[],"visuals":[],"retests":[]}));
        if local && catalog.is_object() {
            let all = json!({"version":1,"findings":catalog["findings"],"visuals":catalog["visuals"],"retests":catalog["retests"]});
            choice = select(&all.to_string(), catalog).ok_or("Недоступный каталог разбора.")?;
            if self.repeat_advice {
                choice["retests"] = json!([]);
            }
        }
        let mut binding = json!({"version":1,"fingerprint":self.fingerprint,"replay":self.replay,"limit":self.limit,
            "findings":choice["findings"],"visuals":choice["visuals"],"retests":choice["retests"]});
        // Match the representation read back from SQLite, including float parsing.
        let stored: Value =
            serde_json::from_str(&payload.to_string()).map_err(|_| super::store::ERROR)?;
        binding["checksum"] = json!(checksum(&stored, &binding));
        payload["visual_answer_v1"] = binding;
        Ok(payload)
    }
}

// Include the original scope even for prose-only answers. Another valid scope
// from this same analysis must not be substituted during restoration.
fn checksum(payload: &Value, binding: &Value) -> String {
    let data = (
        binding,
        &payload["question"],
        &payload["markdown"],
        &payload["provider"],
        &payload["local"],
        &payload["report"],
        &payload["comparable_replays"],
    );
    replay_library::replay_id(&serde_json::to_vec(&data).expect("JSON fields are serializable"))
}

pub(super) fn matches_snapshot(
    payload: &Value,
    replay: &str,
    source: &import::CoachEvidenceSource,
) -> bool {
    let mut binding = payload["visual_answer_v1"].clone();
    let Some(saved) = binding
        .as_object_mut()
        .and_then(|obj| obj.remove("checksum"))
    else {
        return false;
    };
    binding["version"] == 1
        && binding["replay"] == replay
        && !source.fingerprint.is_empty()
        && binding["fingerprint"] == source.fingerprint
        && saved == checksum(payload, &binding)
}

pub(super) fn confirmed(payload: &Value, replay: &str, source: &import::CoachEvidenceSource) -> Option<()> {
    if !matches_snapshot(payload, replay, source) {
        return None;
    }
    let binding = &payload["visual_answer_v1"];
    let limit = usize::try_from(binding["limit"].as_u64()?).ok()?;
    if !(MIN_EVIDENCE..=import::MAX_COACH_CONTEXT_BYTES).contains(&limit) {
        return None;
    }
    let report = &payload["report"];
    let context = &report["context"];
    let scope = serde_json::from_value(context["scope"].clone()).ok()?;
    let question = super::validated_question(payload["question"].as_str()?).ok()?;
    let fresh = wire_context(source, scope, question, limit).ok()?;
    // Compare after the same SQLite JSON round trip, including floating-point values.
    let decoded: Value = serde_json::from_slice(&serde_json::to_vec(&fresh).ok()?).ok()?;
    if &decoded != context {
        return None;
    }
    let selected = json!({"version":1,"findings":binding["findings"],"visuals":binding["visuals"],"retests":binding["retests"]});
    if context["catalog"].is_object() {
        select(&selected.to_string(), &context["catalog"])?;
        reference("focus", context)?;
    } else if selected != json!({"version":1,"findings":[],"visuals":[],"retests":[]}) {
        return None;
    }
    for link in report["evidence_refs"].as_array()? {
        if *link != json!(reference(link["id"].as_str()?, context)?) {
            return None;
        }
    }
    for card in report["cards"].as_array()? {
        let [id] = card["evidence_ids"].as_array()?.as_slice() else {
            return None;
        };
        reference(id.as_str()?, context)?;
    }
    Some(())
}

pub(super) fn restore(payload: &mut Value, replay: &str, source: &import::CoachEvidenceSource) {
    let valid = confirmed(payload, replay, source).is_some();
    payload["navigation_valid"] = json!(valid);
    if !valid {
        if let Some(obj) = payload.as_object_mut() {
            obj.remove("visual_answer_v1");
        }
        if let Some(report) = payload["report"].as_object_mut() {
            report.insert("cards".into(), json!([]));
            report.insert("evidence_refs".into(), json!([]));
        }
    }
}

pub(super) fn check_replace(
    last: Option<&Turn>,
    id: i64,
    question: &str,
    scope: &Value,
    replay: &str,
    source: &import::CoachEvidenceSource,
) -> Result<(), String> {
    if last.is_some_and(|t| {
        t.id == id
            && t.payload["question"] == question
            && t.payload["report"]["context"]["scope"] == *scope
            && confirmed(&t.payload, replay, source).is_some()
    }) {
        Ok(())
    } else {
        Err("Последний ответ нельзя обновить. Задайте новый вопрос и проверьте контекст.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn p3_entry_requires_timing_for_the_actual_run() {
        let ctx = json!({"version":1,"findings":["focus"],"visuals":["timing","analogue"],"retests":["entry"]});
        for bad in [
            r#"{"version":1,"visuals":["analogue"],"retests":["entry"]}"#,
            r#"{"version":1,"retests":["entry"]}"#,
        ] {
            assert!(select(bad, &ctx).is_none());
        }
        assert!(select(
            r#"{"version":1,"visuals":["timing"],"retests":["entry"]}"#,
            &ctx
        )
        .is_some());
    }
    #[test]
    fn validates_closed_choices_against_this_turn_only() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../tests/reference/visual-v1.json")).unwrap();
        assert!(select(&fixture["bad"].to_string(), &fixture["catalog"]).is_none());
        let c = json!({"version":1,"findings":["focus"],"visuals":["miss"],"retests":[]});
        let valid = json!({"version":1,"findings":["focus"],"visuals":["miss","miss"]});
        assert_eq!(
            select(&valid.to_string(), &c).unwrap()["visuals"],
            json!(["miss"])
        );
        for bad in [
            json!({"visuals":["timing"]}),
            json!({"visuals":["focus"]}),
            json!({"version":2}),
            json!({"ms":8550}),
            json!({"retests":["entry"]}),
            json!({"findings":["accuracy"]}),
        ] {
            let mut value = valid.clone();
            value
                .as_object_mut()
                .unwrap()
                .extend(bad.as_object().unwrap().clone());
            assert!(select(&value.to_string(), &c).is_none());
        }
        assert!(select(r#"{"version":1,"version":1}"#, &c).is_none());
    }
}
