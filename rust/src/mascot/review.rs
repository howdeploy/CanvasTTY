//! Build-specific review and the separate host installation request.
use super::{
    Value,
    files::*,
    json,
    pipeline::{Config, check_qa},
    sprites::Build,
};
use std::collections::BTreeSet;

const CHECKS: [&str; 8] = [
    "source",
    "scale",
    "neighbors",
    "materials_contact",
    "effects",
    "main_loop",
    "boundaries",
    "browser",
];

fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}
fn notes<'a>(v: &'a Value, key: &str) -> Result<Vec<&'a str>> {
    v[key]
        .as_array()
        .ok_or_else(|| format!("Нет списка · {key}"))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("Пустой пункт · {key}"))
        })
        .collect()
}
fn validate_plan(cfg: &Config, review: &Value, draft: bool) -> Result<Vec<String>> {
    let path = cfg.root.join("character-full-plan.json");
    if !draft && !exists(&path)? {
        return Ok(Vec::new());
    }
    let raw = read(&path, MB)?;
    if review["full_plan_sha256"] != hash(&raw) {
        return Err("Изменился исходный план".into());
    }
    let plan: Value = serde_json::from_slice(&raw).map_err(err)?;
    let actions = notes(&plan, "deck")?;
    if actions.is_empty() {
        return Err("Пустой план".into());
    }
    let mut deferred = Vec::new();
    for name in actions {
        let phases = plan["required_phases"][name]
            .as_array()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("Нет фаз полного плана · {name}"))?;
        for phase in phases {
            let id = phase["id"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("Пустая фаза")?;
            if !cfg.actions.iter().any(|n| n == name)
                || cfg
                    .recipe
                    .required_phases
                    .get(name)
                    .is_none_or(|p| !p.iter().any(|v| v.id == id))
            {
                deferred.push(format!("{name}/{id}"));
            }
        }
    }
    if !draft && !deferred.is_empty() || draft && review["deferred_phases"] != json!(deferred) {
        return Err(format!(
            "Не учтены отложенные фазы · {}",
            deferred.join(", ")
        ));
    }
    Ok(deferred)
}
fn observations(build: &Build, review: &Value, draft: bool, unresolved: &[&str]) -> Result<()> {
    for check in CHECKS {
        let obs = &review["observations"][check];
        if !text(&review["checks"][check]) || !text(&obs["evidence"]) {
            return Err(format!("Нет описания наблюдения · {check}"));
        }
        match obs["mode"].as_str() {
            Some("observed_current_build") if obs["build_id"] == build.deck.build_id => {}
            Some("reused_unchanged_pixels")
                if matches!(check, "source" | "materials_contact" | "effects")
                    && text(&obs["previous_build_id"])
                    && obs["source_sha256"].as_object().is_some_and(|m| {
                        !m.is_empty()
                            && m.iter().all(|(n, sha)| {
                                build.sources.get(n).is_some_and(|s| *sha == s.sha256)
                            })
                    }) => {}
            Some("unverified") if draft && unresolved.contains(&check) => {}
            _ => return Err(format!("Нужно актуальное наблюдение · {check}")),
        }
    }
    Ok(())
}
fn phases(cfg: &Config, review: &Value, allow_unverified: bool) -> Result<()> {
    for (name, clip) in &cfg.clips {
        let coverage = &review["coverage"][name];
        let mut steps = serde_json::from_value::<Vec<usize>>(coverage["steps"].clone())
            .map_err(|_| format!("Нет проверенных шагов · {name}"))?;
        steps.sort_unstable();
        if steps.into_iter().ne(0..clip.len()) || !text(&coverage["note"]) {
            return Err(format!("Проверьте каждый шаг · {name}"));
        }
    }
    for action in &cfg.actions {
        let enter = format!("{action}:in");
        let exit = format!("{action}:out");
        let required = cfg
            .recipe
            .required_phases
            .get(action)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("Нет обязательных фаз · {action}"))?;
        let mut seen = BTreeSet::new();
        for phase in required {
            let clip = phase.clip.as_ref().unwrap_or(action);
            if phase.id.trim().is_empty()
                || !seen.insert(&phase.id)
                || phase.frames.is_empty()
                || ![action, &enter, &exit].contains(&clip)
                || cfg
                    .clips
                    .get(clip)
                    .is_none_or(|seq| !phase.frames.iter().all(|n| seq.iter().any(|v| &v.0 == n)))
                || !text(&review["phases"][action][&phase.id])
            {
                return Err(format!("Проверьте фазу · {action}/{}", phase.id));
            }
        }
        let play = &review["playback"][action];
        if !text(&play["note"]) {
            return Err(format!("Нет наблюдения за воспроизведением · {action}"));
        }
        if allow_unverified && play["mode"] == "unverified" {
            continue;
        }
        if play["main_loops"].as_u64().unwrap_or_default() < 2
            || cfg.clips.contains_key(&enter) && play["entrance"] != true
            || cfg.clips.contains_key(&exit) && play["exit"] != true
        {
            return Err(format!("Проверьте переходы и два полных цикла · {action}"));
        }
    }
    Ok(())
}

fn continuity(
    cfg: &Config,
    build: &Build,
    review: &Value,
    draft: bool,
    unresolved: &[&str],
) -> Result<()> {
    let sha = digest(&cfg.root.join("continuity.json"))?;
    let bytes = read(&cfg.root.join("continuity-report.json"), 8 * MB)?;
    let data: Value = serde_json::from_slice(&bytes).map_err(err)?;
    let names = data["frames"].as_object().ok_or("Нет измерений опор")?;
    if data["build_id"] != build.deck.build_id
        || data["manifest_sha256"] != sha
        || review["continuity_manifest_sha256"] != sha
        || review["continuity_report_sha256"] != hash(&bytes)
        || names.len() != cfg.names.len()
        || !cfg.names.iter().all(|n| names.contains_key(n))
    {
        return Err("Проверьте соответствие исходных кадров и атласа".into());
    }
    for flag in data["flags"].as_array().ok_or("Нет списка расхождений")? {
        let id = flag["id"].as_str().ok_or("Неизвестное расхождение")?;
        if !(draft && unresolved.contains(&id)) && !text(&review["continuity_decisions"][id]) {
            return Err(format!(
                "Объясните расхождение или исправьте рисунок · {id}"
            ));
        }
    }
    Ok(())
}
fn handoff(cfg: &Config, build: &Build, draft: bool, install: bool) -> Result<Value> {
    if cfg.actions.is_empty() {
        return Err("Укажите хотя бы одно действие".into());
    }
    let qa = json_file(&cfg.frames.join("qa-report.json"))?;
    check_qa(cfg, &qa, &build.sources, !draft)?;
    let review = json_file(&cfg.root.join(if draft {
        "draft-review.json"
    } else {
        "review.json"
    }))?;
    if review["build_id"] != build.deck.build_id
        || review[if draft {
            "draft_approved"
        } else {
            "user_approved"
        }] != true
        || draft && review["user_approved"] != false
    {
        return Err("Нет отдельного одобрения этой сборки".into());
    }
    let deferred = validate_plan(cfg, &review, draft)?;
    let unresolved = notes(&review, "unresolved")?;
    let mut limits = Vec::new();
    if draft {
        limits = notes(&review, "limitations")?;
        if limits.is_empty()
            || unresolved.iter().any(|s| !limits.contains(s))
            || deferred.iter().any(|s| !limits.contains(&s.as_str()))
        {
            return Err("Укажите все ограничения черновика".into());
        }
    } else if !unresolved.is_empty() {
        return Err("Не устранены замечания к финальной сборке".into());
    }
    observations(build, &review, draft, &unresolved)?;
    phases(cfg, &review, draft && unresolved.contains(&"main_loop"))?;
    continuity(cfg, build, &review, draft, &unresolved)?;
    if install && review["installation_approved"] != true {
        return Err("Установка этой сборки ещё не одобрена".into());
    }
    let mut seen = BTreeSet::new();
    let actions = cfg
        .actions
        .iter()
        .filter(|name| seen.insert(*name))
        .collect::<Vec<_>>();
    Ok(
        json!({"schemaVersion":1,"status":if install{"ready_for_host"}else{"reviewed"},
        "buildId":build.deck.build_id,"installationApproved":install,"delivery":if draft{"draft"}else{"final"},
        "limitations":limits,"id":cfg.recipe.id,"name":cfg.recipe.name,"pluginDirectory":cfg.plugin,
        "actions":actions,"presentation":{"transparentCard":true,"resizable":true}}),
    )
}

pub(super) fn finalize(
    cfg: &Config,
    draft: bool,
    install: bool,
    verify_only: bool,
) -> Result<Value> {
    let build = Build::verify(cfg)?;
    let result = handoff(cfg, &build, draft, install)?;
    if !verify_only {
        report(&cfg.root.join("mascot-result.json"), &result)?;
    }
    Ok(result)
}
pub(super) fn request(cfg: &Config, approved: &Value) -> Result<Build> {
    let path = cfg.root.join("mascot-result.json");
    let mut result = json_file(&path)?;
    if &result != approved
        || result["status"] != "ready_for_host"
        || result["installationApproved"] != true
    {
        return Err("Запрос на установку изменился или отсутствует".into());
    }
    let plugin = std::path::Path::new(
        result["pluginDirectory"]
            .as_str()
            .ok_or("Нужна папка плагина")?,
    );
    if !plugin.is_absolute()
        || plugin.canonicalize().map_err(err)? != cfg.plugin.canonicalize().map_err(err)?
    {
        return Err("Плагин находится за пределами проекта".into());
    }
    result["pluginDirectory"] = json!(cfg.plugin);
    let build = Build::verify(cfg)?;
    let expected = handoff(cfg, &build, result["delivery"] == "draft", true)?;
    if expected != result || &json_file(&path)? != approved {
        return Err("Запрос не соответствует одобренной сборке".into());
    }
    Ok(build)
}
