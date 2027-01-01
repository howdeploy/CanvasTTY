//! Browser engines are opt-in native services. Never send a browser profile to a service.
use super::{Pack, services};
use serde_json::{Value, json};
use std::{sync::mpsc::Receiver, time::Duration};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Provider {
    pub plugin: String,
    pub engine: String,
    pub service: String,
    pub layout: bool,
    revision: String,
}

fn trusted(pack: &Pack) -> bool {
    pack.enabled
        && pack.session_api
        && pack.native.is_some()
        && services::permission(pack, "browser:engine")
}

pub(crate) fn available(packs: &[Pack]) -> Vec<Provider> {
    let mut list = Vec::new();
    for pack in packs.iter().filter(|p| trusted(p)) {
        let Some(plugin) = pack.manifest["id"].as_str() else {
            continue;
        };
        for row in pack.manifest["services"].as_array().into_iter().flatten() {
            let Some(service) = row["id"].as_str() else {
                continue;
            };
            let Some(engine) = row["browserEngine"]["id"].as_str() else {
                continue;
            };
            if !pack.runtime.running(service)
                || !crate::manifest::browser::engine_id(engine)
                || matches!(engine, "auto" | "chromium")
            {
                continue;
            }
            list.push(Provider {
                plugin: plugin.into(),
                engine: engine.into(),
                service: service.into(),
                revision: pack.native.clone().unwrap(),
                layout: row["browserEngine"]["layout"] == true,
            });
        }
    }
    list.sort_by(|a, b| (&a.plugin, &a.engine).cmp(&(&b.plugin, &b.engine)));
    list
}

impl Provider {
    fn pack<'a>(&self, packs: &'a [Pack]) -> Option<&'a Pack> {
        packs.iter().find(|p| {
            trusted(p)
                && p.manifest["id"] == self.plugin
                && p.native.as_deref() == Some(self.revision.as_str())
                && p.runtime.running(&self.service)
        })
    }

    pub fn live(&self, packs: &[Pack]) -> bool {
        self.pack(packs).is_some()
    }

    pub fn open(
        &self,
        packs: &[Pack],
        tab: u64,
    ) -> Result<Receiver<Result<Value, String>>, &'static str> {
        self.pack(packs)
            .ok_or("Browser engine unavailable")?
            .runtime
            .request(
                &self.service,
                "canvastty.browserEngine.openTab",
                &json!({"engineId":self.engine,"tabId":tab.to_string()}),
                Duration::from_secs(10),
            )
    }

    pub fn close(&self, packs: &[Pack], tab: u64) {
        if let Some(pack) = self.pack(packs) {
            let _ = pack.runtime.notify(
                &self.service,
                "canvastty.browserEngine.closeTab",
                &json!({"engineId":self.engine,"tabId":tab.to_string()}),
            );
        }
    }
}

#[test]
fn native_grants_never_substitute_for_engine_permission_or_a_running_service() {
    let mut pack: Pack = serde_json::from_value(json!({
        "name":"Local fixture","root":std::env::temp_dir(),"native":"test-revision","enabled":true,
        "manifest":{"id":"com.example.reader","permissions":["browser:engine"],"services":[
            {"id":"render","browserEngine":{"id":"reader","title":"Reader"}}
        ]}
    }))
    .unwrap();
    assert!(!trusted(&pack));
    pack.session_api = true;
    assert!(trusted(&pack));
    assert!(available(std::slice::from_ref(&pack)).is_empty());
    pack.manifest["permissions"] = json!([]);
    assert!(!trusted(&pack));
    pack.manifest["permissions"] = json!(["browser:engine"]);
    pack.enabled = false;
    assert!(!trusted(&pack));
}

#[cfg(test)]
#[test]
#[ignore = "requires Node and CANVASTTY_TEST_ASSETS from the original v2.2.2 examples"]
fn original_service_declining_an_engine_request_falls_back_and_revokes_access() {
    use crate::{browser::Browser, workspace::Workspace};
    use eframe::egui::Context;
    use std::{fs, time::Instant};
    // This upstream example answers unknown service methods with a JSON-RPC error.
    let example = super::example(
        "service-echo",
        "2a45b3de652564ff01197fd0d744448e3efdbc2a7b9f5d00b6c3b4a27bc02e60",
    );
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("fixture");
    fs::create_dir(&root).unwrap();
    fs::copy(
        example.root.join("services/echo.mjs"),
        root.join("echo.mjs"),
    )
    .unwrap();
    let metadata = json!({"apiVersion":2,"id":"com.example.engine","name":"Test","description":"Local fixture",
        "version":"1.0.0","permissions":["browser:engine"],"contributions":[],
        "services":[{"id":"echo","title":"Echo","entry":"echo.mjs","browserEngine":{"id":"test","title":"Test"}}]});
    fs::write(root.join("canvastty.plugin.json"), metadata.to_string()).unwrap();
    let mut pack = super::package(root.display().to_string()).unwrap().pack;
    pack.enabled = true;
    pack.session_api = true;
    pack.native = Some(crate::manifest::digest(&root).unwrap());
    let ctx = Context::default();
    let w = Workspace::default();
    let path = temp.path().join("profile.json");
    let tick = |p: &Pack| {
        p.runtime
            .tick(&ctx, p, &path, &w, &Default::default())
            .unwrap()
    };
    tick(&pack);
    let mut browser = Browser::default();
    browser.restore(&["https://person.invalid/".into()]);
    let current = browser.current_page().unwrap();
    let open = |browser: &mut Browser, pack: &Pack, engine: &str| {
        browser
            .agent_command(
                &ctx,
                std::slice::from_ref(pack),
                "owner",
                "browser_new_tab",
                &json!({"engine":engine,"url":"https://fixture.invalid/page"}),
            )
            .unwrap()
    };
    let first = open(&mut browser, &pack, "auto");
    assert_eq!(first["engine"], "test");
    assert_eq!(browser.current_page().unwrap(), current);
    assert_eq!(browser.saved(), ["https://person.invalid/"]);
    let mut args = json!({});
    browser.agent_args("other", &mut args);
    assert!(args["tabId"].is_null());
    browser.agent_args("owner", &mut args);
    assert_eq!(args["tabId"], first["tabId"]);
    let key = browser.agent_target(&args).unwrap();
    let mut read = crate::page::Task::new(&browser, "browser_read_page", &args).unwrap();
    let mut click = crate::page::Task::new(&browser, "browser_click", &args).unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    while browser.engine_tab(key.0).is_some() {
        assert!(Instant::now() < deadline, "Engine fallback timed out");
        tick(&pack);
        browser.maintain(&ctx, std::slice::from_ref(&pack), true);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(browser.current_page().unwrap(), current);
    assert!(browser.has_tab(key.0));
    let mut following = json!({});
    browser.agent_args("owner", &mut following);
    assert_eq!(following["tabId"], first["tabId"]);
    assert!(!click.recover_read(&mut browser, "browser_click", &args));
    assert!(!browser.retry_read(key.0, "https://other.invalid"));
    assert!(read.recover_read(&mut browser, "browser_read_page", &args));
    assert_eq!(browser.current_page().unwrap().0, key.0);
    assert!(open(&mut browser, &pack, "auto")["engine"].is_null());
    let next = open(&mut browser, &pack, "test");
    assert_eq!(next["engine"], "test");
    let id = next["tabId"].as_str().unwrap().parse().unwrap();
    browser.maintain(&ctx, std::slice::from_ref(&pack), false);
    assert!(browser.engine_tab(id).is_none());
    assert!(browser.has_tab(id));
    assert!(!browser.retry_read(id, "https://fixture.invalid"));
    pack.session_api = false;
    assert!(open(&mut browser, &pack, "test")["notice"].is_string());
    pack.runtime.stop();
}
