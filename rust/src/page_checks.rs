use crate::{browser::Browser, page::Task, *};
use serde_json::Value;
use std::path::Path;

pub const PAGE: &str = r##"<!doctype html><meta charset="utf-8"><title>Integration fixture</title>
<script>
// A WebKit wall-clock estimate can change between reads in the same document.
let originProbe=performance.timeOrigin;
Object.defineProperty(performance,"timeOrigin",{get(){return originProbe+=0.125}});
</script>
<body style="background:#c41733;color:white;height:2000px">
<p id="state">Local preview fixture</p>
<input type="text" aria-label="Query" oninput="document.getElementById('state').textContent=this.value"
 onkeydown="if(event.key==='Enter')document.getElementById('state').textContent+=' Entered'">
<button aria-label="Test button" onmouseover="document.getElementById('state').textContent+=' Hovered'"
 onclick="document.getElementById('state').textContent+=' Clicked'">Click</button>
<select aria-label="Select item" onchange="document.getElementById('state').textContent+=' Selected-'+this.value">
<option value="a">A</option><option value="b">B</option></select>
<input type="password" aria-label="Secret" value="NeverExpose">
<p hidden>private hidden marker</p>
<input type="file" aria-label="Attach files" multiple onchange="if(this.files.length===2 && this.files[0].name==='first.txt' && this.files[0].size===393219 && this.files[1].name==='second.txt' && this.files[1].size===5) document.getElementById('state').textContent+=' Attached'">
<div draggable="true" aria-label="Drag from">Start</div>
<div role="group" aria-label="Drag to" ondragover="event.preventDefault()" ondrop="document.getElementById('state').textContent+=' Dropped'">End</div>
<button aria-label="Confirm action" onclick="document.getElementById('state').textContent+=confirm('Approve fixture?')?' Yes':' Dismissed'">Confirm</button>
<button aria-label="Name prompt" onclick="document.getElementById('state').textContent+=' '+prompt('Local QA','example')">Prompt</button>
<button aria-label="Alert action" onclick="alert('Test notice');document.getElementById('state').textContent+=' Alert closed'">Alert</button>
<button aria-label="Replace" onclick="const field=document.querySelector('input');field.replaceWith(field.cloneNode(true))">Replace first field</button>
</body>"##;
#[derive(Default)]
pub struct Check {
    step: u8,
    items: Value,
    task: Option<Task>,
    storage: Option<StorageProbe>,
}

struct StorageProbe {
    url: String,
    round: u8,
    rounds: u8,
    script: Option<std::sync::mpsc::Receiver<Result<(), &'static str>>>,
    clearing: Option<browser::storage::Clearing>,
}

fn storage_result(raw: &str) -> Result<(), &'static str> {
    match raw {
        "0" => Ok(()),
        "1" => Err("previous localStorage value survived"),
        "2" => Err("previous cookie survived"),
        "3" => Err("previous localStorage value and cookie survived"),
        "4" => Err("could not seed localStorage"),
        "5" => Err("could not seed cookie"),
        "6" => Err("fixture document not loaded"),
        _ => Err("storage probe script did not return a result"),
    }
}

#[test]
fn only_a_clean_storage_result_passes() {
    assert!(storage_result("0").is_ok());
    for raw in ["1", "2", "3", "4", "5", "6", "null", "", "false"] {
        assert!(storage_result(raw).is_err());
    }
}

impl Check {
    pub fn checking_storage(&self) -> bool {
        self.storage.is_some()
    }

    pub fn begin_storage(&mut self, b: &Browser) {
        assert!(browser::storage::FIXTURE.get().is_some());
        let url = b.visible_web().unwrap().url().unwrap();
        assert!(url.starts_with("http://127.0.0.1:"));
        self.storage = Some(StorageProbe {
            url,
            round: 0,
            rounds: std::env::var("CANVASTTY_QA_STORAGE_ROUNDS")
                .ok()
                .and_then(|value| value.parse::<u8>().ok())
                .filter(|n| (2..=24).contains(n) && n.is_multiple_of(2))
                .unwrap_or(2),
            script: None,
            clearing: None,
        });
    }

    pub fn check_storage(
        &mut self,
        w: &mut Workspace,
        ctx: &Context,
        frame: &eframe::Frame,
    ) -> bool {
        let probe = self.storage.as_mut().unwrap();
        if let Some(cleaning) = &mut probe.clearing {
            let Some(ok) = cleaning.poll(ctx) else {
                return false;
            };
            assert!(ok, "The native data store reported an error");
            eprintln!("Storage clear {} completed", probe.round + 1);
            assert_eq!(w.prefs["browserSitePermissions"], json!({}));
            let b = &mut w.cards[0].browser;
            assert_eq!(b.tab_count(), 0);
            probe.clearing = None;
            probe.round += 1;
            b.command("browser_new_tab", &json!({"url":probe.url}))
                .unwrap();
            return false;
        }
        let b = &mut w.cards[0].browser;
        if let Some(result) = &probe.script {
            let ok = match result.try_recv() {
                Ok(v) => v,
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    panic!("Storage probe lost its view")
                }
            };
            if let Err(reason) = ok {
                panic!("Storage probe failed at round {}: {reason}", probe.round);
            }
            probe.script = None;
            if probe.round == probe.rounds {
                eprintln!("Fresh and unopened browser profiles cleared");
                return true;
            }
            if probe.round % 2 == 1 {
                // Simulate a new run without an existing tab or borrowed WebContext.
                *b = Browser::default();
            }
            eprintln!(
                "Storage clear {} with {} tabs",
                probe.round + 1,
                b.tab_count()
            );
            w.prefs["browserSitePermissions"] = json!({"https://example.invalid":["camera"]});
            probe.clearing = Some(browser::storage::start(w, ctx, frame).unwrap());
            return false;
        }
        let Some(web) = b.visible_web() else {
            return false;
        };
        #[cfg(windows)]
        {
            use wry::WebViewExtWindows;
            let mut pid = 0;
            unsafe {
                web.webview().BrowserProcessId(&mut pid).unwrap();
            }
            eprintln!("WebView2 storage check pid={pid} round={}", probe.round);
        }
        assert_eq!(web.url().unwrap(), probe.url);
        let (tx, rx) = std::sync::mpsc::channel();
        let script = format!(
            r#"(()=>{{
            if(document.title!=='Integration fixture')return 6;
            const stale = (localStorage.getItem('ct-probe')!==null?1:0) + (document.cookie.includes('ct_probe=')?2:0);
            if(stale || {})return stale;
            localStorage.setItem('ct-probe','saved');
            document.cookie='ct_probe=saved; Path=/; SameSite=Lax; Max-Age=300';
            if(localStorage.getItem('ct-probe')!=='saved')return 4;
            return document.cookie.includes('ct_probe=saved')?0:5;
        }})()"#,
            probe.round == probe.rounds
        );
        web.evaluate_script_with_callback(&script, move |s| {
            let _ = tx.send(storage_result(&s));
        })
        .unwrap();
        probe.script = Some(rx);
        false
    }
}
impl Check {
    pub fn run(&mut self, b: &mut Browser, ctx: &Context, dir: &std::path::Path) -> bool {
        let find = |name: &str| {
            self.items
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["name"] == name)
                .unwrap_or_else(|| panic!("{name} missing from {}", self.items))["ref"]
                .clone()
        };
        let (tool, mut args) = match self.step {
            0 => ("browser_observe", json!({})),
            1 => (
                "browser_type",
                json!({"ref":find("Query"),"text":"Привет Rust","mode":"replace"}),
            ),
            2 => ("browser_press", json!({"ref":find("Query"),"key":"Enter"})),
            3 => ("browser_hover", json!({"ref":find("Test button")})),
            4 => ("browser_click", json!({"ref":find("Test button")})),
            5 => (
                "browser_select",
                json!({"ref":find("Select item"),"values":["b"]}),
            ),
            6 => (
                "browser_drag",
                json!({"ref":find("Drag from"),"targetRef":find("Drag to")}),
            ),
            7 => (
                "browser_wait_for",
                json!({"condition":"text","value":"Selected-b"}),
            ),
            8 => ("browser_read_page", json!({})),
            9 => ("browser_screenshot", json!({})),
            10 => ("browser_upload", json!({"ref":find("Attach files")})),
            11 => (
                "browser_wait_for",
                json!({"condition":"text","value":"Attached"}),
            ),
            12 => ("browser_click", json!({"ref":find("Confirm action")})),
            13 => ("browser_handle_dialog", json!({"accept":false})),
            14 => (
                "browser_wait_for",
                json!({"condition":"text","value":"Dismissed"}),
            ),
            15 => ("browser_click", json!({"ref":find("Name prompt")})),
            16 => (
                "browser_handle_dialog",
                json!({"accept":true,"promptText":"Проверка-42"}),
            ),
            17 => (
                "browser_wait_for",
                json!({"condition":"text","value":"Проверка-42"}),
            ),
            18 => ("browser_click", json!({"ref":find("Alert action")})),
            19 => ("browser_handle_dialog", json!({"accept":true})),
            20 => (
                "browser_wait_for",
                json!({"condition":"text","value":"Alert closed"}),
            ),
            21 => ("browser_scroll", json!({"direction":"down"})),
            22 => ("browser_click", json!({"ref":find("Replace")})),
            23 => (
                "browser_type",
                json!({"ref":find("Query"),"text":"rejected"}),
            ),
            _ => return true,
        };
        args["timeoutMs"] = json!(50_000);
        if tool == "browser_handle_dialog" {
            let expected = match self.step {
                13 => "confirm",
                16 => "prompt",
                _ => "alert",
            };
            assert_eq!(b.dialog().unwrap()["type"], expected);
            assert!(b.command(tool, &args).is_ok());
            assert!(b.command(tool, &args).is_err());
            eprintln!("Page check {} {tool} {expected} passed", self.step);
            self.step += 1;
            ctx.request_repaint();
            return false;
        }
        if self.task.is_none() {
            eprintln!("Page check {} {tool} tab {:?}", self.step, b.current_page());
            let mut task = Task::new(b, tool, &args).unwrap();
            if tool == "browser_upload" {
                task.upload = Some(crate::upload::Upload::fixture(dir, b.current_origin()));
            }
            self.task = Some(task)
        }
        let Some(answer) = self.task.as_mut().unwrap().poll(b, ctx, tool, &args) else {
            return false;
        };
        self.task = None;
        if self.step == 23 {
            assert_eq!(answer.as_ref().unwrap_err(), "STALE_REF")
        } else {
            let out = answer.unwrap_or_else(|e| panic!("{tool} · {e}"));
            let text = out.to_string();
            assert!(!text.contains("NeverExpose") && !text.contains("private hidden marker"));
            match self.step {
                0 => {
                    assert_eq!(out["title"], "Integration fixture");
                    assert_eq!(out["elements"].as_array().unwrap().len(), 10);
                    self.items = out["elements"].clone();
                }
                8 => {
                    for word in [
                        "Привет Rust",
                        "Entered",
                        "Hovered",
                        "Clicked",
                        "Selected-b",
                        "Dropped",
                    ] {
                        assert!(
                            out["text"].as_str().unwrap().contains(word),
                            "{word} missing in {text}"
                        );
                    }
                }
                12 | 15 | 18 => assert!(out["dialog"].is_object(), "{text}"),
                9 => {
                    use base64::Engine;
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(out["image"].as_str().unwrap())
                        .unwrap();
                    assert!(image::load_from_memory(&bytes).is_ok());
                    std::fs::write(dir.join("browser.jpg"), bytes).unwrap();
                }
                _ => (),
            }
        }
        eprintln!("Page check {} {tool} passed", self.step);
        self.step += 1;
        ctx.request_repaint();
        false
    }
}

impl Check {
    pub fn download(&mut self, b: &mut Browser, ctx: &Context, dir: &Path) -> bool {
        if self.step < 2 && b.visible_web().is_none() {
            return false;
        }
        let (tool, args) = match self.step {
            0 => ("browser_observe", json!({"timeoutMs":45000})),
            1 => ("browser_click", json!({"ref":self.items,"timeoutMs":45000})),
            2 => ("browser_download_wait", json!({"timeoutMs":35000})),
            3 => (
                "browser_wait_for",
                json!({"condition":"download","timeoutMs":5000}),
            ),
            _ => return true,
        };
        if self.task.is_none() {
            self.task = Some(Task::new(b, tool, &args).unwrap());
            eprintln!("Started download check {} {tool}", self.step);
        }
        let Some(answer) = self.task.as_mut().unwrap().poll(b, ctx, tool, &args) else {
            return false;
        };
        self.task = None;
        let out = answer.unwrap_or_else(|e| {
            panic!(
                "download step {} · {e} · {:?}",
                self.step,
                crate::browser::recent(ctx, 1, true)
            )
        });
        match self.step {
            0 => {
                self.items = out["elements"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["name"] == "Download fixture")
                    .unwrap()["ref"]
                    .clone()
            }
            2 => {
                assert_eq!(out["status"], "completed");
                assert_eq!(out["fileName"], "fixture.txt");
                assert_eq!(out["receivedBytes"], 26);
                let path = Path::new(out["savePath"].as_str().unwrap());
                assert_eq!(std::fs::read(path).unwrap(), b"CanvasTTY download fixture");
                self.items = out["id"].clone();
            }
            3 => {
                assert_eq!(out["id"], self.items);
                std::fs::write(
                    dir.join("download.txt"),
                    "fixture.txt: completed, 26 bytes, contents checked, recent result matched\n",
                )
                .unwrap();
            }
            _ => {}
        }
        eprintln!("Download step {} complete", self.step);
        self.step += 1;
        false
    }
}
