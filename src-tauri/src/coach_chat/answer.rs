use crate::coach_validation::{self, Card};
use serde_json::{json, Value};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Topic {
    Accuracy,
    Timing,
    Input,
    Patterns,
    Areas,
    Compare,
    Practice,
    Position,
    General,
}

fn topic(question: &str, previous: Option<&str>) -> Topic {
    let q = question.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| q.contains(part));
    if has(&["accuracy", "точнос", "аккурат"]) {
        Topic::Accuracy
    } else if has(&[
        "сравн",
        "предыдущ",
        "изменил",
        "progress",
        "compar",
        "previous",
    ]) {
        Topic::Compare
    } else if has(&[
        "перетап",
        "лишн",
        "overstream",
        "overtap",
        "нажат",
        "finger",
        "клавиш",
    ]) && !has(&["ран", "позд", "early", "late"])
    {
        Topic::Input
    } else if has(&[
        "тайминг",
        "раньше",
        "поздн",
        "рано",
        "offset",
        "timing",
        "early",
        "late",
        "bias",
    ]) {
        Topic::Timing
    } else if has(&[
        "паттерн",
        "pattern",
        "стрим",
        "джамп",
        "бурст",
        "stream",
        "jump",
        "burst",
    ]) {
        Topic::Patterns
    } else if has(&["участ", "момент", "segment", "section", "где ", "where"]) {
        Topic::Areas
    } else if has(&[
        "тренир",
        "сосредоточ",
        "упраж",
        "practice",
        "train",
        "focus",
    ]) {
        Topic::Practice
    } else if has(&["аим", "aim", "позици", "расстоян", "курсор", "spatial"])
    {
        Topic::Position
    } else if has(&[
        "а почему",
        "подроб",
        "значит",
        "what about",
        "why",
        "more",
        "explain",
    ]) {
        previous.map_or(Topic::General, |text| topic(text, None))
    } else {
        Topic::General
    }
}

pub(super) fn select(
    question: &str,
    previous: Option<&str>,
    context: &Value,
) -> Result<Vec<Card>, String> {
    let entries = context["entries"]
        .as_array()
        .ok_or("Свидетельства недоступны.")?;
    let q = question.to_lowercase();
    if context["catalog"].is_object()
        || context["findings"]["focus"]["grade"] == "miss"
        || ["мисс", "промах", "miss"].iter().any(|s| q.contains(s))
    {
        // Generic position cards describe successes and cannot explain a miss.
        return Ok(vec![]);
    }
    let ids = |metric: &'static str| {
        entries
            .iter()
            .filter(move |entry| entry["metric"] == metric)
            .filter_map(|entry| entry["id"].as_str())
    };
    let topic = topic(question, previous);
    let mut candidates: Vec<(&str, &str)> = Vec::new();
    match topic {
        Topic::Accuracy | Topic::Timing | Topic::Compare => {
            candidates.push(("timing_observation", "timing"));
            candidates.extend(
                ids("finger_timing")
                    .map(|id| ("finger_timing_observation", id))
                    .take(2),
            );
        }
        Topic::Input => {
            candidates.extend(ids("input").map(|id| ("input_observation", id)).take(2));
            candidates.extend(
                ids("finger_timing")
                    .map(|id| ("finger_timing_observation", id))
                    .take(2),
            );
        }
        Topic::Patterns => {
            candidates.extend(ids("pattern").map(|id| ("pattern_observation", id)).take(4))
        }
        Topic::Areas => {
            let mut candidates_by_offset: Vec<_> = entries
                .iter()
                .filter(|e| e["metric"] == "circle" && e["association"] == "reconstructed")
                .filter_map(|e| {
                    Some((e["id"].as_str()?, e["metrics"]["offset_ms"].as_f64()?.abs()))
                })
                .collect();
            candidates_by_offset.sort_by(|a, b| b.1.total_cmp(&a.1));
            candidates.extend(
                candidates_by_offset
                    .into_iter()
                    .take(3)
                    .map(|(id, _)| ("circle_reconstruction", id)),
            );
        }
        Topic::Practice => candidates.extend([
            ("timing_practice", "timing"),
            ("timing_observation", "timing"),
        ]),
        Topic::Position => candidates.push(("position_observation", "position")),
        Topic::General => return coach_validation::local(context),
    }
    let mut cards = Vec::new();
    for (code, id) in candidates {
        let selection = json!({"cards":[{"code":code,"evidence_ids":[id]}]}).to_string();
        if let Ok(valid) = coach_validation::validate(&selection, context) {
            cards.extend(valid);
        }
    }
    Ok(cards)
}

fn asks_for_practice(q: &str) -> bool {
    [
        "тренир",
        "упраж",
        "попроб",
        "как проверить",
        "что проверить",
        "practice",
        "drill",
        "what should i try",
        "what should i check",
    ]
    .iter()
    .any(|w| q.contains(w))
}

pub(super) fn repeat_advice(question: &str, context: &Value, last: &Value) -> bool {
    let q = question.to_lowercase();
    let Some(previous) = last["question"].as_str() else {
        return false;
    };
    let prior = &last["report"]["context"];
    asks_for_practice(&q)
        && !q.contains("повтор")
        && !q.contains("repeat")
        && (asks_for_practice(&previous.to_lowercase())
            || last["visual_answer_v1"]["retests"] == json!(["entry"]))
        && (topic(question, None) == topic(previous, None)
            || q.contains("дальше")
            || q.contains("next"))
        && context["scope"] == prior["scope"]
        && context["catalog"]["retests"].as_array().is_some_and(|items| !items.is_empty())
        && context["findings"]["focus"]["indices"] == prior["findings"]["focus"]["indices"]
        && context["findings"]["focus"]["index"] == prior["findings"]["focus"]["index"]
        && context["catalog"]["retests"] == prior["catalog"]["retests"]
}

fn focus_summary(question: &str, entries: &[Value], topic: Topic) -> Option<String> {
    let q = question.to_lowercase();
    let ru = question.chars().any(|c| ('А'..='я').contains(&c));
    if topic == Topic::Timing && !q.contains("курсор") && !q.contains("aim") {
        let m = &entries.iter().find(|e| e["id"] == "timing")?["metrics"];
        let n = m["count"].as_f64()?;
        let mean = m["mean_ms"].as_f64()?;
        let ur = m["ur_ms"].as_f64()?;
        let early = m["early_count"].as_f64()?;
        let late = m["late_count"].as_f64()?;
        let mut text = if ru {
            format!("По {n:.0} замерам среднее смещение {mean:+.2} мс, UR {ur:.1}. Ранних нажатий — {early:.0}, поздних — {late:.0}.")
        } else {
            format!("Across {n:.0} samples the mean offset is {mean:+.2} ms and UR is {ur:.1}. There were {early:.0} early and {late:.0} late taps.")
        };
        if early > 0. && late > 0. {
            text.push_str(if ru {" Ранние и поздние тапы могут компенсировать друг друга в среднем. Разброс лучше виден по UR."} else {" Early and late taps can cancel out in the mean. UR shows the spread."});
        }
        text.push_str(if ru {
            " По среднему смещению и UR нельзя судить об изменении скорости нажатий."
        } else {
            " Neither the mean nor UR measures changes in tapping speed."
        });
        if n >= 10. && asks_for_practice(&q) {
            text.push_str(if ru {" Сыграй фразу с заходом несколько раз на той же скорости. Держи ровный пульс и сравни UR при близком числе попаданий. Проверь, не прибавилось ли миссов."} else {" Play through the phrase several times at the same speed, keeping an even pulse. Compare UR on similar hit counts and check for extra misses."});
        }
        return Some(text);
    }
    if topic != Topic::Areas && !q.contains("весь реплей") && !q.contains("whole map") {
        return None;
    }
    let section = entries
        .iter()
        .filter(|e| e["metric"] == "section")
        .max_by_key(|e| e["metrics"]["miss"].as_f64().unwrap_or_default() as usize)?;
    let misses = section["metrics"]["miss"].as_f64()?;
    if misses < 2. {
        return None;
    }
    let start = section["start_ms"].as_f64()? / 1000.;
    let end = section["end_ms"].as_f64()? / 1000.;
    let mut text = if ru {
        format!("Сначала посмотри участок {start:.3}–{end:.3} с. Здесь {misses:.0} миссов.")
    } else {
        format!("Start with {start:.3}–{end:.3} s. There are {misses:.0} misses here.")
    };
    if asks_for_practice(&q) {
        text.push_str(if ru {" Начни за музыкальную фразу до него и сыграй до выхода из серии. Отметь, где впервые теряешь ритм или цель. На той же скорости проверь в нескольких проходах, повторяется ли срыв и не стало ли больше соток."} else {" Start a phrase earlier and play through the exit. Mark where you first lose the beat or the target. Repeat at the same speed and check whether the break recurs or nearby 100s increase."});
    }
    Some(text)
}

fn pattern_summary(question: &str, entries: &[Value]) -> Option<String> {
    let q = question.to_lowercase();
    let ru = question.chars().any(|c| ('А'..='я').contains(&c));
    let (pattern, name, cue) = if q.contains("джамп") || q.contains("jump") {
        (
            "jump",
            if ru { "джампы" } else { "jumps" },
            if ru {
                "доводи курсор до цели к тапу"
            } else {
                "land on the target in time for the tap"
            },
        )
    } else if q.contains("стрим") || q.contains("stream") {
        (
            "stream",
            if ru { "стримы" } else { "streams" },
            if ru {
                "сохраняй ровный пульс с первых нот стрима и следи, где сбивается ритм"
            } else {
                "start with an even pulse and listen for where it breaks"
            },
        )
    } else if q.contains("бурст") || q.contains("burst") {
        (
            "burst",
            if ru { "бурсты" } else { "bursts" },
            if ru {
                "не ускоряй последние ноты бурста"
            } else {
                "keep the final taps of each burst evenly spaced"
            },
        )
    } else {
        return None;
    };
    let entry = entries
        .iter()
        .find(|e| e["metric"] == "pattern_outcome" && e["pattern"] == pattern)?;
    let m = &entry["metrics"];
    let objects = m["object_count"].as_f64()?;
    let misses = m["miss"].as_f64()?;
    if misses == 0. {
        return Some(if ru {
            format!("Среди {objects:.0} объектов, отмеченных как {name}, нет миссов.")
        } else {
            format!("There are no misses among the {objects:.0} objects marked as {name}.")
        });
    }
    let start = m["first_miss_ms"].as_f64()? / 1000.;
    let mut text = if ru {
        format!("В этой попытке среди {objects:.0} объектов, отмеченных как {name}, миссов — {misses:.0}. Первый на {start:.3} с.")
    } else {
        format!("In this attempt, of {objects:.0} objects marked as {name}, {misses:.0} were missed. The first miss is at {start:.3} s.")
    };
    if ["больше всего", "главн", "всегда", "most", "always", "worst"]
        .iter()
        .any(|word| q.contains(word))
    {
        text.push_str(if ru {" Паттерны могут пересекаться друг с другом и с участками карты. Без сравнения потерь по одной метрике нельзя назвать главную проблему. Одна попытка не показывает, как часто это повторяется."} else {" Patterns can overlap each other and sections. Without a common loss metric we cannot rank them. One attempt cannot establish a habit."});
    }
    if asks_for_practice(&q) {
        text.push_str(&if ru {format!(" Начни за фразу до первого мисса и сыграй до конца следующей фразы. Попробуй такой ориентир — {cue}. На исходной скорости сравни несколько проходов по повторным миссам и соткам.")} else {format!(" Start a phrase before the first miss and play through the next phrase. Try to {cue}. Compare recurring misses and 100s across several attempts at the original speed.")});
    }
    Some(text)
}

fn miss_summary(question: &str, entries: &[Value], topic: Topic) -> Option<String> {
    let q = question.to_lowercase();
    let practice = matches!(topic, Topic::Practice) || asks_for_practice(&q);
    if !practice
        && !matches!(
            topic,
            Topic::Position | Topic::Areas | Topic::General | Topic::Input
        )
        && !q.contains("miss")
        && !q.contains("мисс")
    {
        return None;
    }
    let ru = question.chars().any(|c| ('А'..='я').contains(&c));
    let mut lines = Vec::new();
    let mut cue = None;
    for e in entries
        .iter()
        .filter(|e| e["metric"] == "miss_observation")
        .take(2)
    {
        let t = e["start_ms"].as_f64()? / 1000.;
        let m = &e["metrics"];
        let mut text = if ru {
            format!("На {t:.3} с ")
        } else {
            format!("At {t:.3} s ")
        };
        if let (Some(dt), Some(d)) = (m["press_real_ms"].as_f64(), m["press_radii"].as_f64()) {
            text.push_str(&if ru {
                format!("в момент нажатия ({dt:+.0} мс) курсор был в {d:.2} радиуса от центра.")
            } else {
                format!(
                    "the cursor was {d:.2} radii from centre at the recorded press ({dt:+.0} ms)."
                )
            });
        } else if let Some(n) = m["rises"].as_f64() {
            text.push_str(&if ru {
                format!("новых нажатий в окне — {n:.0}.")
            } else {
                format!("there were {n:.0} new presses in the window.")
            });
        }
        if let (Some(d), Some(dt)) = (m["closest_radii"].as_f64(), m["closest_real_ms"].as_f64()) {
            text.push_str(&if ru {
                format!(" Ближайший замер — {d:.2} радиуса ({dt:+.0} мс). ")
            } else {
                format!(" The closest sample was {d:.2} radii away ({dt:+.0} ms). ")
            });
        }
        let options = e["hypotheses"].as_array();
        let hint = options.filter(|h| h.len() == 1).and_then(|h| h[0].as_str());
        let (russian, english) = match hint {
            Some("arrival_after_press") => (
                "Возможно, тап опередил аим. Стоит проверить синхронность.",
                "The tap may have come before the cursor arrived.",
            ),
            Some("departure_before_press") => (
                "Возможно, ты увёл курсор до тапа.",
                "You may have moved on before tapping.",
            ),
            Some("possible_positioning") => (
                "Возможно, дело в точности наведения.",
                "Aim placement may be worth checking.",
            ),
            Some("possible_early_tap") => ("Возможен ранний тап.", "An early tap is possible."),
            Some("possible_late_tap") => ("Возможен поздний тап.", "A late tap is possible."),
            Some("no_observed_tap") => (
                "Курсор был внутри круга. Возможно, пропущен тап.",
                "The cursor was inside at one point. A tap may be missing.",
            ),
            _ if options.is_some_and(|v| v.len() > 1) => (
                "Есть несколько возможных объяснений. По этим кадрам их не разделить.",
                "Several explanations fit these samples.",
            ),
            _ => ("Причина остаётся неясной.", "The cause is unclear."),
        };
        text.push_str(if ru { russian } else { english });
        cue = cue.or(hint);
        lines.push(text);
    }
    if lines.is_empty() {
        return None;
    }
    if practice && cue.is_some() {
        let tapping = matches!(
            cue,
            Some("possible_early_tap" | "possible_late_tap" | "no_observed_tap")
        );
        lines.push(match (ru,tapping) {
            (true,false)=>"Повтори всю музыкальную фразу с заходом и выходом. Доводи курсор до цели и задерживай до тапа. На исходной скорости сравни несколько проходов по миссам и соседним соткам.",
            (true,true)=>"Сыграй музыкальную фразу с заходом и выходом, сохраняя пульс на переходе. Сравни несколько проходов на исходной скорости по повторным миссам и соткам.",
            (false,false)=>"Play the whole phrase including the approach and exit. Settle on the target through the tap. Compare recurring misses and nearby 100s across several runs at the original speed.",
            (false,true)=>"Play through the whole phrase, keeping an even pulse into and out of the transition. Compare recurring misses and 100s across several runs at the original speed.",
        }.into());
    }
    Some(lines.join("\n\n"))
}

fn finding_answer(question: &str, context: &Value) -> Option<String> {
    if topic(question, None) == Topic::Compare {
        return None;
    }
    let ru = question.chars().any(|c| ('А'..='я').contains(&c));
    let choose = |r, e| if ru { r } else { e };
    let findings = &context["findings"];
    let f = &findings["focus"];
    if f["ambiguous"] == true {
        return Some(choose("Здесь несколько совпадений. Выбери конкретный объект или паттерн, чтобы разобрать его отдельно.","Several events match that time. Select the object or pattern to narrow it down.").into());
    }
    if context["status"] != "gameplay" {
        return None;
    }
    let a = &findings["accuracy"];
    if a["main_loss"] != "100" && a.is_object() {
        let total = a["total_lost"].as_u64()?;
        if total == 0 {
            return Some(
                choose(
                    "Здесь 100% точности. Потерь нет.",
                    "You reached 100% accuracy here.",
                )
                .into(),
            );
        }
        let Some(key) = a["main_loss"].as_str() else {
            return Some(
                choose(
                    "Несколько типов ошибок дали одинаковую максимальную потерю точности.",
                    "Several types of errors tied for the largest accuracy loss.",
                )
                .into(),
            );
        };
        let name = match key {
            "miss" => choose("промахи", "misses"),
            "50" => choose("попадания на 50", "50s"),
            "tail" => choose("потерянные хвосты слайдеров", "missed slider tails"),
            "tick" => choose("пропущенные тики слайдеров", "missed slider ticks"),
            "repeat" => choose("пропущенные развороты слайдеров", "missed slider repeats"),
            _ => return None,
        };
        let loss = a["loss"][key].as_u64()?;
        return Some(if ru {
            format!("Больше всего точности забрали {name}. На них пришлось {loss} из {total} потерянных очков точности.")
        } else {
            format!("The largest loss came from {name}. They cost {loss} of the {total} accuracy points you dropped.")
        });
    }
    if a["main_loss"] == "100" {
        let pct = 100. * a["earned"].as_f64()? / a["possible"].as_f64()?;
        let points = a["loss"]["100"].as_u64()?;
        let n = points / 200;
        let total = a["total_lost"].as_u64()?;
        let mut text = if ru {
            format!("Больше всего на твои {pct:.2}% повлияли сотки. Попаданий на 100 было {n}. На них пришлось {points} из {total} потерянных очков точности.")
        } else {
            format!("100s cost you the most at {pct:.2}% accuracy. Those {n} hits account for {points} of the {total} accuracy points lost.")
        };
        if let Some(late) = a["timing"]["100"]["late"].as_u64().filter(|v| *v > n / 2) {
            text += &if ru {
                format!(" В {late} случаях ты нажал поздно. Когда курсор уже внутри круга, оценку определяет тайминг.")
            } else {
                format!(" You tapped late on {late} of them. Once you're inside the circle, timing determines the grade.")
            };
            let section = &a["worst_section"];
            if let Some(count) = section["late_100"].as_u64().filter(|v| *v >= 2) {
                let at = section["start_ms"].as_f64()? / 1000.;
                text += &if ru {
                    format!("\n\nНа участке с {at:.3} с я насчитал {count} поздних соток. Сыграй его с заходом в том же темпе и проверь, станет ли их меньше без новых миссов.")
                } else {
                    format!("\n\nThe section from {at:.3} s has {count} late 100s. Replay it with the lead-in at the same speed and see if that count falls without adding misses.")
                };
            }
        }
        return Some(text);
    }
    if f["finding"] == "head_missed_tail_hit" {
        let time = f["judged_ms"].as_f64()? / 1000.;
        let mut text = if ru {
            format!("На {time:.3} с засчитан промах по началу слайдера. Хвост ты взял.")
        } else {
            format!("At {time:.3} s the game registered a missed slider head. You hit the tail.")
        };
        let s = &f["samples"];
        if f["hypotheses"] == json!(["arrival_after_press"])
            && s["held_at_entry"] == 1.
            && s["press_real_ms"].as_f64().is_some_and(|v| v < 0.)
        {
            let early = -s["press_real_ms"].as_f64()?;
            text += &if ru {
                format!(" Ты нажал за {early} мс до начала, когда курсор был ещё снаружи. На первом кадре внутри кнопка уже была зажата. Похоже, тап опередил наведение. Если промах повторится, проверь, внутри ли курсор в момент нажатия.")
            } else {
                format!(" You tapped {early} ms before the start with the cursor still outside. On the first sample inside, the button was already held. The tap may have beaten your aim. If it happens again, check whether you're inside at the tap.")
            };
        } else {
            text += choose(
                " По записи причину определить трудно.",
                " The recording leaves the cause unclear.",
            );
        }
        return Some(text);
    }
    if f["grade"] == "miss" {
        let s = &f["samples"];
        if s["competing"] == 1. {
            return Some(choose("В этот момент рядом были другие объекты. Неясно, к какому из них относилось нажатие и почему случился промах.","Other objects were nearby. The intended target and the cause of the miss are unclear.").into());
        }
        if let Some(d) = s["closest_radii"].as_f64().filter(|v| *v > 1.) {
            let gap = s["max_gap_real_ms"].as_f64()?;
            return Some(if ru {
                format!("Ближайший замер курсора был снаружи, в {d} радиуса от центра. Между кадрами есть промежутки до {gap} мс, поэтому краткий заход внутрь исключить нельзя.")
            } else {
                format!("The closest sample was outside at {d} radii from the centre. Gaps of up to {gap} ms leave room for a brief crossing.")
            });
        }
    }
    if matches!(f["pattern"].as_str(), Some("stream" | "burst")) {
        let grades = f["grades"].as_array()?;
        let n = grades.len();
        let hundreds = grades.iter().filter(|g| *g == "100").count();
        let late = f["late_100"].as_u64()? as usize;
        let misses = grades.iter().filter(|g| *g == "miss").count();
        let early = f["early_100"].as_u64()? as usize;
        let name = if f["pattern"] == "stream" {
            choose("стриме", "stream")
        } else {
            choose("бурсте", "burst")
        };
        let mut text = if ru {
            format!("В этом {name} ты получил сотки на {hundreds} из {n} нот.")
        } else {
            format!("You got 100s on {hundreds} of the {n} notes in this {name}.")
        };
        if early > 0 {
            text += &if ru {
                format!(" Ранних соток — {early}, поздних — {late}.")
            } else {
                format!(" Of those, {early} early and {late} late.")
            };
        }
        if misses > 0 {
            text += &if ru {
                format!(" Промахов — {misses}.")
            } else if misses == 1 {
                " There was also 1 miss.".into()
            } else {
                format!(" There were also {misses} misses.")
            };
        }
        if hundreds > 0 && late == hundreds {
            text += choose(
                " Все сотки здесь из-за поздних нажатий.",
                " All those 100s were late.",
            );
        }
        if f["progression"] == "late_entry_recovered" {
            let offsets = &f["offset_ms"];
            let first = offsets[0].as_f64()?;
            let second = offsets[1].as_f64()?;
            text += &if ru {
                format!(" Первый тап был на {first:+} мс, второй на {second:+} мс.")
            } else {
                format!(" You opened at {first:+} ms, then hit the next note at {second:+} ms.")
            };
            if let (Some(lo), Some(hi)) =
                (f["late_100_run"][0].as_u64(), f["late_100_run"][1].as_u64())
            {
                let start = offsets[lo as usize - 1].as_f64()?;
                let end = offsets[hi as usize - 1].as_f64()?;
                text += &if ru {
                    format!(" С {lo}-й по {hi}-ю ноту шли сотки подряд. В начале этой серии было {start:+} мс, в конце {end:+} мс.")
                } else {
                    format!(" Notes {lo} through {hi} were consecutive late 100s, starting at {start:+} and ending at {end:+} ms.")
                };
            }
            if f["exit_300_run"].as_u64()? >= 2 {
                let x = offsets[n - 2].as_f64()?;
                let y = offsets[n - 1].as_f64()?;
                text += &if ru {
                    format!(" На выходе ты вернулся в окно 300 ({x:+} и {y:+} мс).")
                } else {
                    format!(" You finished back in the 300 window ({x:+} and {y:+} ms).")
                };
            }
            if let Some(t) = f["comparison"]["start_ms"].as_f64().map(|v| v / 1000.) {
                text += &if ru {
                    format!("\n\nСравни заход с похожим отрезком на {t:.3} с в этой же игре. Там в том же темпе у тебя все 300. Это специально выбранный удачный пример, заход мог отличаться.")
                } else {
                    format!("\n\nCompare the lead-in at {t:.3} s in this replay. You hit all 300s at the same tempo there. This was selected for success and the approach may differ.")
                };
            }
        } else if f["progression"] == "increasing_lateness" {
            text += choose(
                " С каждым нажатием отставание росло.",
                " Each successive tap fell further behind.",
            );
        }
        if context["catalog"]["retests"] == json!(["entry"]) {
            let lo = f["late_100_run"][0].as_u64()?;
            let hi = f["late_100_run"][1].as_u64()?;
            text += &if ru {
                format!(" В новой попытке при тех же модах и скорости попробуй точнее сыграть первую ноту. Если её отклонение уменьшится, а на нотах {lo}–{hi} останется столько же поздних соток, дело не только во входе.")
            } else {
                format!(" In a new attempt at the same speed and mods, aim for a more accurate first tap. If its absolute offset falls but notes {lo}–{hi} have just as many late 100s, entry alone cannot explain them.")
            };
        }
        return Some(text);
    }
    None
}

pub(super) fn summary(
    question: &str,
    previous: Option<&str>,
    context: &Value,
    comparable: &Value,
    cards: &[Card],
) -> String {
    if let Some(text) = finding_answer(question, context) {
        let mut ids = Vec::new();
        if context["findings"]["accuracy"].is_object() {
            ids.push("gameplay");
        }
        if context["entries"]
            .as_array()
            .is_some_and(|entries| entries.iter().any(|e| e["id"] == "focus"))
        {
            ids.push("focus");
        }
        return format!("{text}\n<refs>{}</refs>", json!(ids));
    }
    let entries = context["entries"].as_array();
    let intent = topic(question, previous);
    if let Some(mut text) = entries.and_then(|e| {
        pattern_summary(question, e)
            .or_else(|| focus_summary(question, e, intent))
            .or_else(|| miss_summary(question, e, intent))
    }) {
        if context["status"] == "gameplay_mismatch" {
            text.push_str(if question.chars().any(|c| ('А'..='я').contains(&c)) {
                " Реконструкция расходится с записью."
            } else {
                " Reconstruction differs from the recording."
            });
        }
        return text;
    }
    let game = entries
        .into_iter()
        .flatten()
        .find(|e| e["id"] == "gameplay");
    let timing = entries
        .into_iter()
        .flatten()
        .find(|entry| entry["id"] == "timing");
    let selection = serde_json::to_value(cards).unwrap_or_default();
    let timing_in_answer = selection
        .as_array()
        .into_iter()
        .flatten()
        .any(|card| card["evidence_ids"] == json!(["timing"]));
    let timing_direction = || -> Option<String> {
        if !timing_in_answer {
            return None;
        }
        let timing = &timing?["metrics"];
        let mean = timing["mean_ms"].as_f64()?;
        let count = timing["count"].as_u64().or_else(|| {
            let n = timing["count"].as_f64()?;
            (n.is_finite() && n.fract() == 0.0 && n >= 2.0).then_some(n as u64)
        })?;
        let direction = if mean < -0.05 {
            "раньше"
        } else if mean > 0.05 {
            "позже"
        } else {
            "около метки"
        };
        if game.is_some() {
            return Some(format!(
                "По {count} замерам osu!lazer среднее отклонение **{direction}** на {mean:+.1} мс."
            ));
        }
        Some(format!("В сопоставленной выборке ({count} связей) нажатия в среднем **{direction}**: {mean:+.1} мс. Это не оценка всех нажатий."))
    };
    let (title, body) = match topic(question, previous) {
        Topic::Accuracy if game.is_some() => ("Точность по osu!lazer", "Оценки в выбранной области приведены ниже. Причину ошибки по одной оценке определить нельзя."),
        Topic::Timing if game.is_some() => ("Тайминг osu!lazer", "Использованы события попаданий движка."),
        Topic::Accuracy => ("Почему меняется точность?", "Игровую accuracy и её причины по этой реконструкции установить нельзя. Сопоставленные попадания позволяют проверить тайминг и положение нажатий, но несопоставленные объекты не считаются промахами."),
        Topic::Timing => ("Ранние и поздние нажатия", "Смещение оценивается по сопоставленным нажатиям, отдельно от игрового результата."),
        Topic::Input => ("Ввод и возможные перетапы", "Игровые действия не определяют физическую клавишу. Лишнее нажатие или привычку к перетапу по одному лишь числу фронтов установить нельзя."),
        Topic::Patterns => ("Что известно о паттерне", "Разметка описывает геометрию карты, а не качество исполнения паттерна. Для сравнения нужны сопоставимые попытки с достаточным покрытием."),
        Topic::Areas => ("Что посмотреть в повторе", "Отметки ниже — сопоставленные примеры из выбранной области, а не список миссов или рейтинг проблемных участков."),
        Topic::Compare if comparable.as_array().is_some_and(|rows| !rows.is_empty()) => ("Сопоставимые попытки", "Ниже — моменты измерения одной карты с теми же модами, клиентом и версией анализа. Сравнивайте среднее смещение только с учётом выборки и покрытия: разная доля реконструкции может изменить вывод."),
        Topic::Compare => ("Сопоставимые попытки", "Данных для этого сравнения нет. Нужны привязанные к одному локальному профилю попытки одной карты с сопоставимыми условиями и версией анализа. Контекст прошлых попыток добавляется явно и только для всей карты."),
        Topic::Practice => ("Фокус следующей тренировки", if cards.is_empty() { "Данных недостаточно для персональной тренировочной цели. Сначала соберите сопоставимые попытки с устойчивым покрытием." } else { "Проверьте измерения и предлагаемые ниже упражнения; не делайте вывод о навыке по одной попытке." }),
        Topic::Position => ("Положение нажатий", if context["status"]=="gameplay" {"Позиции успешных попаданий не показывают, где был курсор при промахе. Для засчитанного круга оценку определяет тайминг, а не расстояние до центра."} else {"Положение сопоставленных нажатий не устанавливает причину промаха или оценки."}),
        Topic::General => ("Что видно в выбранной области", "Ниже — измерения с явным источником. Чтобы сузить разбор, спросите о тайминге, вводе, паттерне или сравнении."),
    };
    let mut output = format!("## {title}\n\n{body}");
    if let Some(game) = game {
        let m = &game["metrics"];
        if let Some(accuracy) = m["accuracy_fraction"].as_f64() {
            output.push_str(&format!(
                "\n\nТочность osu!lazer **{:.4}%**.",
                accuracy * 100.0
            ));
        }
        if let Some(miss) = m["miss"].as_f64() {
            output.push_str(&format!(
                "\n\nПромахов в выбранной области — **{miss:.0}**."
            ));
        }
    }
    if matches!(
        topic(question, previous),
        Topic::Accuracy | Topic::Timing | Topic::Compare
    ) {
        if let Some(direction) = timing_direction() {
            output.push_str("\n\n");
            output.push_str(&direction);
        }
    }
    if context["status"] == "gameplay_mismatch" {
        output.push_str(
            "\n\nРеконструкция расходится с записью. Причина по этим данным не установлена.",
        );
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn p3_qualifies_ranking_and_bias_and_avoids_prescribing_aim_from_hit_positions() {
        let ctx = json!({"status":"gameplay","entries":[
            {"metric":"pattern_outcome","pattern":"jump","metrics":{"object_count":15,"miss":3,"first_miss_ms":2100}},
            {"id":"position","metric":"position","kind":"successful_hit_positions","start_ms":0,"end_ms":50,"metrics":{"count":3,"mean_distance_radii":0.15}},
            {"id":"timing","metrics":{"count":71,"mean_ms":1.56,"ur_ms":342.71,"early_count":36,"late_count":35}}],"start_ms":0,"end_ms":50});
        let text = summary(
            "Я всегда теряю больше всего на джампах?",
            None,
            &ctx,
            &Value::Null,
            &[],
        );
        assert!(
            text.contains("пересек") && text.contains("попытк") && text.contains("15"),
            "{text}"
        );
        let text = summary("Тайминг — это скорость?", None, &ctx, &Value::Null, &[]);
        assert!(text.contains("+1.56") && text.contains("342.7") && text.contains("скорост"));
        assert!(select("Почему промах, я плохо навёл курсор?", None, &ctx)
            .unwrap()
            .is_empty());
        let text = summary(
            "Сотки из-за позиции курсора?",
            None,
            &ctx,
            &Value::Null,
            &[],
        );
        assert!(text.contains("попадани") && text.contains("тайминг"));
    }

    #[test]
    fn focused_answers_keep_misses_and_mixed_timing_distinct() {
        let c = json!({"status":"gameplay","findings":{"focus":{"pattern":"burst","grades":["miss","100","300","100"],"early_100":1,"late_100":1}}});
        let text = finding_answer("Why did I get 100s on this burst?", &c).unwrap();
        assert!(text.contains("1 early") && text.contains("1 late") && text.contains("1 miss"));
        assert!(!text.contains("practice"));
        assert!(finding_answer("Compare my last two replays", &c).is_none());
    }

    #[test]
    fn ambiguous_miss_does_not_borrow_a_cause_or_drill() {
        let c = json!({"status":"gameplay","findings":{"focus":{"grade":"miss","samples":{"competing":1},"hypotheses":[]}}});
        let text = finding_answer("Why did I miss?", &c).unwrap();
        assert!(text.contains("target") && text.contains("unclear"));
        let c = json!({"status":"gameplay","findings":{"focus":{"grade":"miss","samples":{"closest_radii":1.046,"max_gap_real_ms":18},"hypotheses":["possible_positioning"]}}});
        let text = finding_answer("Why did I miss?", &c).unwrap();
        assert!(text.contains("1.046") && text.contains("18 ms") && !text.contains("never"));
    }

    #[test]
    fn accuracy_priority_can_be_misses_instead_of_hundreds() {
        let c = json!({"status":"gameplay","findings":{"accuracy":{"main_loss":"miss","loss":{"miss":600,"100":200},"total_lost":800,"earned":400,"possible":1200}}});
        let text = finding_answer("Why low accuracy?", &c).unwrap();
        assert!(text.contains("misses") && text.contains("600") && !text.contains("late"));
    }
    #[test]
    fn local_timing_and_map_priority_use_distinct_populations() {
        let ctx = json!({"entries":[{"id":"gameplay","metrics":{"miss":91}},
            {"id":"timing","metrics":{"count":71,"mean_ms":1.56,"ur_ms":342.71,"early_count":36,"late_count":35}},
            {"metric":"section","start_ms":200796,"end_ms":209900,"metrics":{"miss":14}},
            {"metric":"miss_observation","start_ms":201205,"metrics":{"rises":0}}]});
        let timing = summary(
            "Я жму рано или неровно? Как проверить?",
            None,
            &ctx,
            &Value::Null,
            &[],
        );
        assert!(
            timing.contains("342.7")
                && timing.contains("36")
                && timing.contains("35")
                && !timing.contains("201.205")
        );
        let whole = summary(
            "Где я теряю больше всего и что тренировать?",
            None,
            &ctx,
            &Value::Null,
            &[],
        );
        assert!(whole.contains("14") && whole.contains("200.796") && whole.contains("фраз"));
    }

    #[test]
    fn local_pattern_rejects_false_premise_and_distinguishes_scope() {
        let context = json!({"entries":[{"id":"gameplay","metrics":{"miss":0}},
            {"id":"outcome-jump","metric":"pattern_outcome","pattern":"jump","metrics":{"object_count":20,"miss":0,"ok":2}}]});
        let text = summary(
            "Постоянно мажу на джампах?",
            None,
            &context,
            &Value::Null,
            &[],
        );
        assert!(text.contains("20") && text.contains("нет миссов") && !text.contains("Повтори"));
        let en = summary("Am I missing jumps?", None, &context, &Value::Null, &[]);
        assert!(en.contains("20") && en.contains("no misses"));
    }

    #[test]
    fn local_explains_observed_motion_without_forcing_practice() {
        let mut context = json!({"entries":[{"id":"gameplay","metrics":{"miss":1}},
            {"id":"miss-157","metric":"miss_observation","start_ms":49858,"metrics":{"press_real_ms":-10,"press_radii":1.41,"closest_radii":0.14,"closest_real_ms":25},"hypotheses":["arrival_after_press"]}]});
        let answer = |q: &str, c: &Value| summary(q, None, c, &Value::Null, &[]);
        let text = answer("Что с аимом?", &context);
        assert!(text.contains("49.858") && text.contains("1.41") && text.contains("синхрон"));
        assert!(!text.contains("Повтори") && !text.contains("miss-157"));
        assert!(answer("Как тренироваться?", &context).contains("фразу"));
        assert!(answer("Why did I miss?", &context).contains("cursor"));
        context["entries"][1]["hypotheses"] = json!([]);
        assert!(!answer("Что с аимом?", &context).contains("синхрон"));
    }
    #[test]
    fn intent_routes_followups_without_fabricating_values() {
        assert_eq!(
            topic("Я нажимаю слишком рано или поздно?", None),
            Topic::Timing
        );
        assert_eq!(
            topic("А почему?", Some("почему теряю accuracy")),
            Topic::Accuracy
        );
        assert_eq!(topic("Есть ли признаки перетапов?", None), Topic::Input);
        assert_eq!(
            topic("Как я изменился в сравнении с предыдущими?", None),
            Topic::Compare
        );
        assert!(
            summary("accuracy 100000000", None, &Value::Null, &Value::Null, &[])
                .contains("установить нельзя")
        );
        assert!(
            !summary("accuracy 100000000", None, &Value::Null, &Value::Null, &[])
                .contains("100000000")
        );
    }
}
