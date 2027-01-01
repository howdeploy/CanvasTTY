//! Private mascot projects, opt-in normal-profile sessions and versioned installations.
use super::{Mascot, Path, PathBuf, Value, files::*, fs, json, pipeline::Config, review};

pub(super) fn id() -> Result<String> {
    let mut b = [0; 16];
    getrandom::fill(&mut b).map_err(err)?;
    b[6] = (b[6] & 15) | 0x40;
    b[8] = (b[8] & 63) | 0x80;
    let s = hex::encode(b);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    ))
}
fn valid_id(name: &str) -> bool {
    name.len() == 36
        && name.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(super) fn prepare(source: &Path, root: &Path, name: &str) -> Result<PathBuf> {
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err("Укажите имя".into());
    }
    fs::create_dir_all(root).map_err(err)?;
    directory(root)?;
    let uuid = id()?;
    let project = root.join(&uuid);
    fs::create_dir(&project).map_err(err)?;
    let info = super::files::prepare(source, &project)?;
    let mut record = json!({"id":uuid,"name":name,"createdAt":chrono::Utc::now().timestamp_millis(),"status":"creating"});
    record["source"] = info;
    let example = json!({"id":"new-mascot","name":name,"frames_dir":"frames","plugin_dir":"plugin",
        "floor_frame":"idle-01","cols":6,"rows_per_sheet":5,"margin_x":40,"pad_bottom":48,"scale":1,
        "clips":{"idle":[["idle-01",0.45]],"wave":[["wave-01",0.12],["wave-02",0.20]]},
        "deck":["wave"],"required_phases":{"wave":[{"id":"raise","frames":["wave-01"]},{"id":"peak","frames":["wave-02"]}]}});
    report(&project.join("character.example.json"), &example)?;
    write(&project.join("WORKFLOW.md"), WORKFLOW.as_bytes())?;
    report(&project.join("mascot-project.json"), &record)?;
    Ok(project)
}

pub(super) fn prompt(exe: &Path) -> String {
    format!(
        "Read WORKFLOW.md in this CanvasTTY mascot project. Inspect references/character.png. Preserve every original. Ask whether to retain the appearance or revise it before preparing a transparent full-body version. Wait for design approval before producing frames. Use the Rust pipeline executable at {} with --mascot and a project-relative character.json. Report missing tools and incomplete reviews honestly. Request separate consent for this build and for installation. Never change privileges, profiles or the host registry.",
        exe.display()
    )
}

const WORKFLOW: &str = r#"# CanvasTTY mascot project

Keep all work in this project. Preserve the original in references and show the prepared image separately. Check that the user's image tools and visual review tools are available. Explain any missing capability. Do not invent observations or approvals. Ask about the appearance, prepare a full-body transparent version with the user's tools and obtain canonical approval. Then ask about the name and actions such as a greeting, typing, reading, resting or a custom scene. Include facial changes and prop interactions.

Use character.example.json as a schema for character.json. Preserve character-full-plan.json before any partial delivery. List all required phases for each deck action with id, optional clip and frames. Keep drawings as equally sized transparent PNGs in frames. A corrected NAME-fixed.png takes precedence over NAME.png. Use lowercase ASCII identifiers. Steps are pairs of frame name and seconds. Optional action:in and action:out are separate from the main loop. Inspect key poses, identity, support, scale, materials, props and effects at full size against accepted neighbors. Use floor_y and ground_anchors only after measuring actual contact. List airborne frames separately.

Invoke the exact Rust executable supplied in the prompt with --mascot followed by a command below. Quote paths. The native workbench is in Settings > Mascots. It shows source frames, identified atlas playback and named steps. Never claim a browser or live review you could not perform.

1. Run qa character.json and inspect frames/qa-report.json and frames/qa-sheet.png. Fix mechanical failures. After actual full-resolution inspection run qa character.json --approve with one quoted observation of at least 20 characters.
2. Run build character.json. For each action run preview character.json --action NAME and inspect previews/NAME.webp and previews/NAME-sheet.png. The file loops the complete demonstration, including entry and exit. Inspect build-report.json, all drawings, per-clip timing and live playback of the actual main loop. Rebuild and repeat review after a change. To extract motion evidence from a supplied library, use reference --set DIRECTORY --action NAME --output EMPTY_DIRECTORY.
3. Write continuity.json with numeric limits support_px, landmark_px and size_fraction in limits. Under frames, annotate each name with its source_sha256, anatomy, contact, face, landmarks mapping names to [x,y], sizes mapping names to lengths, and supports with name, region [x0,y0,x1,y1], alpha_threshold and grounded. For an unsupported pose include empty supports and a support_note. Run continuity character.json. Inspect continuity-report.json, including every flagged boundary.
4. Write review.json only after observing the current build. Include build_id, user_approved, installation_approved, unresolved, continuity_manifest_sha256, continuity_report_sha256 and continuity_decisions keyed by flag id. Provide checks and observations for source, scale, neighbors, materials_contact, effects, main_loop, boundaries and browser. Each check needs text and a matching observation with mode observed_current_build, build_id and specific evidence. In phases map each action and phase id to a note. In coverage list every clip with zero-based steps and a note. In playback describe each action with a note, main_loops of at least two and any observed entrance and exit booleans.
5. Report unresolved issues. Final acceptance requires an empty unresolved list. For an explicitly accepted draft use draft-review.json, draft_approved true, user_approved false, full_plan_sha256, deferred_phases in full-plan order as action/phase, and limitations including every deferred phase and unresolved item. Only a draft may identify unobserved checks as unverified and list them in unresolved.
6. Run finalize character.json, adding --draft for drafts. This records a review. Only after separate permission to install that identified build set installation_approved and use --install-approved. Let the user review and confirm the host installation in Settings > Mascots. Never handwrite mascot-result.json or edit the host registry. Distinguish a request, an installed build and an observed running build.
"#;

pub(super) fn record(project: &Path) -> Result<Value> {
    directory(project)?;
    let name = project
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Нет идентификатора проекта")?;
    if !valid_id(name) {
        return Err("Неверный идентификатор проекта".into());
    }
    let v = json_file(&project.join("mascot-project.json"))?;
    if v["id"] != name
        || !v["name"].is_string()
        || !v["createdAt"].is_number()
        || !matches!(v["status"].as_str(), Some("failed" | "creating" | "ready"))
    {
        return Err("Неверная карточка проекта".into());
    }
    Ok(v)
}
pub(super) fn list(root: &Path) -> Vec<(PathBuf, Value)> {
    if directory(root).is_err() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut projects = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            Some((path.clone(), record(&path).ok()?))
        })
        .collect::<Vec<_>>();
    projects.sort_by_key(|v| std::cmp::Reverse(v.1["createdAt"].as_i64().unwrap_or_default()));
    projects
}

pub(super) fn failure(root: &Path, stage: &str, message: &str) -> Result<()> {
    let mut v = record(root)?;
    let log = root.join("installation-error.log");
    let mut data = if exists(&log)? {
        read(&log, MB)?
    } else {
        Vec::new()
    };
    data.extend_from_slice(
        format!(
            "\n{} stage={stage}\n{message}\n",
            chrono::Utc::now().to_rfc3339()
        )
        .as_bytes(),
    );
    write(&log, &data[data.len().saturating_sub(MB)..])?;
    v["error"] = json!(message.chars().take(500).collect::<String>());
    v["errorStage"] = json!(stage);
    v["errorLogPath"] = json!(log);
    if v["status"] != "ready" {
        v["status"] = json!("failed")
    }
    report(&root.join("mascot-project.json"), &v)
}

// The host installs an immutable copy of checked JSON and pixel bytes only.
pub(super) fn install(project: &Path, approved: &Value) -> Result<PathBuf> {
    record(project)?;
    let cfg = Config::open(&project.join("character.json"))?;
    let verified = review::request(&cfg, approved)?;
    verified.install(project)
}
pub(super) fn register(
    list: &mut Vec<Mascot>,
    project: &Path,
    path: PathBuf,
    approved: &Value,
) -> Result<()> {
    let mut v = record(project)?;
    let id = v["id"]
        .as_str()
        .ok_or("Нет идентификатора проекта")?
        .to_owned();
    let name = approved["name"].as_str().ok_or("Нет названия")?.to_owned();
    let old = list.iter().position(|m| m.project.as_ref() == Some(&id));
    if old.is_none() && list.len() >= 8 {
        return Err("Максимум восемь маскотов".into());
    }
    if !path.starts_with(project) || json_file(&project.join("mascot-result.json"))? != *approved {
        return Err("Сборка изменилась до регистрации".into());
    }
    let mut next = Vec::new();
    super::add(&mut next, path.clone(), name.clone())?;
    let mut card = next.pop().ok_or("Ошибка карточки")?;
    if !card
        .player
        .deck
        .as_ref()
        .is_some_and(|d| d.build_id == approved["buildId"])
    {
        return Err("Сменилась версия атласа".into());
    }
    card.project = Some(id);
    v["status"] = json!("ready");
    v["name"] = json!(name);
    v["pluginId"] = approved["id"].clone();
    v["installedBuildId"] = approved["buildId"].clone();
    v["requestedBuildId"] = approved["buildId"].clone();
    v["delivery"] = approved["delivery"].clone();
    v["limitations"] = approved["limitations"].clone();
    v["motionPath"] = json!(path.strip_prefix(project).map_err(err)?);
    for key in ["error", "errorStage", "errorLogPath"] {
        if let Some(v) = v.as_object_mut() {
            v.remove(key);
        }
    }
    report(&project.join("mascot-project.json"), &v)?;
    if let Some(i) = old {
        card.height = list[i].height;
        card.xy = list[i].xy;
        card.paused = list[i].paused;
        card.selected.clone_from(&list[i].selected);
        list[i] = card;
    } else {
        list.push(card)
    }
    Ok(())
}
