//! CanvasTTYPlugin bindings for an explicitly enabled local plugin view.
//! Permissions and all access to host state are enforced in the native process.
use js_sys::{Array, Function, JSON, Object, Promise, Reflect, Set};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, prelude::*};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch,js_namespace=["window","ipc"],js_name=postMessage)]
    fn post(message: &str) -> Result<(), JsValue>;
}
thread_local! {
    static NEXT:Cell<u32>=const{Cell::new(1)};
    static REQUESTS:RefCell<HashMap<u32,(Function,Function)>>=RefCell::new(HashMap::new());
    static CONTEXT:RefCell<JsValue>=const{RefCell::new(JsValue::UNDEFINED)};
    static WATCH:Set=Set::new(&JsValue::UNDEFINED);
    static STORAGE:Set=Set::new(&JsValue::UNDEFINED);
    static SERVICES:Set=Set::new(&JsValue::UNDEFINED);
    static VISIBILITY:Set=Set::new(&JsValue::UNDEFINED);
}
fn put(out: &JsValue, key: &str, value: &JsValue) -> Result<(), JsValue> {
    if Reflect::set(out, &key.into(), value)? {
        Ok(())
    } else {
        Err("Cannot assign plugin method".into())
    }
}
fn get(object: &JsValue, key: &str) -> JsValue {
    Reflect::get(object, &key.into()).unwrap_or(JsValue::UNDEFINED)
}
fn notify(set: &'static std::thread::LocalKey<Set>, v: &JsValue, second: &JsValue) {
    let rows = set.with(|s| Array::from(s));
    for f in rows.iter() {
        if let Some(f) = f.dyn_ref::<Function>() {
            let _ = f.call2(&JsValue::UNDEFINED, v, second);
        }
    }
}
fn watch(set: &'static std::thread::LocalKey<Set>) -> JsValue {
    Closure::<dyn Fn(JsValue) -> JsValue>::new(move |callback: JsValue| {
        if !callback.is_function() {
            return JsValue::UNDEFINED;
        }
        set.with(|s| {
            s.add(&callback);
        });
        if std::ptr::eq(set, &WATCH) {
            let current = CONTEXT.with(|v| v.borrow().clone());
            let _ = callback
                .unchecked_ref::<Function>()
                .call1(&JsValue::UNDEFINED, &current);
        }
        Closure::<dyn Fn()>::new(move || {
            set.with(|s| {
                s.delete(&callback);
            });
        })
        .into_js_value()
    })
    .into_js_value()
}
fn request(method: JsValue, params: JsValue) -> Promise {
    if method.as_string().as_deref() == Some("host.getContext") {
        return CONTEXT.with(|slot| Promise::resolve(&*slot.borrow()));
    }
    let response = || -> Result<u32, JsValue> {
        if REQUESTS.with(|m| m.borrow().len()) >= 32 {
            return Err("Too many pending requests".into());
        }
        let id = NEXT.with(|n| {
            let id = n.get();
            n.set(id.wrapping_add(1).max(1));
            id
        });
        let message = Object::new();
        put(&message, "id", &id.into())?;
        put(&message, "method", &method)?;
        put(&message, "params", &params)?;
        let text = JSON::stringify(&message)?;
        let max = if method.as_string().as_deref() == Some("playlists.write") {
            4 * 1024 * 1024 + 4096
        } else {
            132000
        };
        if text.length() > max {
            return Err("Plugin request exceeds the size limit".into());
        }
        post(&text.as_string().ok_or("Invalid request")?)?;
        Ok(id)
    };
    match response() {
        Err(e) => Promise::reject(&e),
        Ok(id) => Promise::new(&mut |resolve, reject| {
            REQUESTS.with(|m| m.borrow_mut().insert(id, (resolve, reject)));
        }),
    }
}
fn rpc(action: &'static str, key: &'static str) -> JsValue {
    Closure::<dyn Fn(JsValue, JsValue) -> Promise>::new(move |name: JsValue, value: JsValue| {
        let params = Object::new();
        let _ = put(&params, key, &name);
        if !value.is_undefined() {
            let _ = put(&params, "value", &value);
        }
        request(action.into(), params.into())
    })
    .into_js_value()
}
fn direct(action: &'static str) -> JsValue {
    Closure::<dyn Fn(JsValue) -> Promise>::new(move |value| request(action.into(), value))
        .into_js_value()
}
fn file_rpc(method: &'static str) -> JsValue {
    Closure::<dyn Fn(JsValue, JsValue, JsValue) -> Promise>::new(
        move |id: JsValue, path: JsValue, options: JsValue| {
            let params = Object::new();
            let _ = put(&params, "rootId", &id);
            let _ = put(&params, "relativePath", &path);
            let _ = put(&params, "options", &options);
            request(method.into(), params.into())
        },
    )
    .into_js_value()
}
fn visibility() -> String {
    if web_sys::window()
        .and_then(|w| w.document())
        .is_some_and(|d| get(&d, "hidden").is_truthy())
    {
        "hidden".into()
    } else {
        "visible".into()
    }
}
fn deliver(message: JsValue) {
    match get(&message, "type").as_string().as_deref() {
        Some("context") => {
            let value = get(&message, "value");
            CONTEXT.with(|slot| slot.replace(value.clone()));
            notify(&WATCH, &value, &JsValue::UNDEFINED);
        }
        Some("service-event") => notify(&SERVICES, &get(&message, "value"), &JsValue::UNDEFINED),
        Some("storage-change") => notify(&STORAGE, &get(&message, "key"), &get(&message, "value")),
        Some("response") => {
            let Some(id) = get(&message, "id").as_f64() else {
                return;
            };
            if let Some((resolve, reject)) = REQUESTS.with(|m| m.borrow_mut().remove(&(id as u32)))
            {
                if get(&message, "ok").is_truthy() {
                    let _ = resolve.call1(&JsValue::UNDEFINED, &get(&message, "value"));
                } else {
                    let e = get(&message, "error")
                        .as_string()
                        .unwrap_or_else(|| "Invalid request".into());
                    let _ = reject.call1(&JsValue::UNDEFINED, &js_sys::Error::new(&e));
                }
            }
        }
        _ => {}
    }
}
#[wasm_bindgen]
pub fn install(initial: &str) -> Result<(), JsValue> {
    CONTEXT.with(|slot| slot.replace(JSON::parse(initial).unwrap_or(JsValue::NULL)));
    let window = web_sys::window().ok_or("Missing window")?;
    let api = Object::new();
    let call = Closure::<dyn Fn(JsValue, JsValue) -> Promise>::new(request);
    put(&api, "request", &call.into_js_value())?;
    put(
        &api,
        "ready",
        &Closure::<dyn Fn()>::new(|| {
            let c = CONTEXT.with(|slot| slot.borrow().clone());
            notify(&WATCH, &c, &JsValue::UNDEFINED)
        })
        .into_js_value(),
    )?;
    let storage = Object::new();
    put(&storage, "get", &rpc("storage.get", "key"))?;
    put(&storage, "set", &rpc("storage.set", "key"))?;
    put(&api, "storage", &Object::freeze(&storage))?;
    let secrets = Object::new();
    put(&secrets, "get", &rpc("secrets.get", "key"))?;
    put(&secrets, "set", &rpc("secrets.set", "key"))?;
    put(&secrets, "delete", &rpc("secrets.delete", "key"))?;
    put(&api, "secrets", &Object::freeze(&secrets))?;
    let media = Object::new();
    put(&media, "pickLibrary", &direct("media.pickLibrary"))?;
    put(&media, "listLibraries", &direct("media.listLibraries"))?;
    put(
        &media,
        "scanLibrary",
        &rpc("media.scanLibrary", "libraryId"),
    )?;
    put(
        &media,
        "revokeLibrary",
        &rpc("media.revokeLibrary", "libraryId"),
    )?;
    put(&api, "media", &Object::freeze(&media))?;
    let playlists = Object::new();
    put(&playlists, "list", &rpc("playlists.list", "libraryId"))?;
    for (name, action, key) in [
        ("read", "playlists.read", "playlistId"),
        ("write", "playlists.write", "name"),
    ] {
        let f = Closure::<dyn Fn(JsValue, JsValue, JsValue) -> Promise>::new(
            move |library: JsValue, name: JsValue, content: JsValue| {
                let params = Object::new();
                let _ = put(&params, "libraryId", &library);
                let _ = put(&params, key, &name);
                if action == "playlists.write" {
                    let _ = put(&params, "content", &content);
                }
                request(action.into(), params.into())
            },
        );
        put(&playlists, name, &f.into_js_value())?;
    }
    put(&api, "playlists", &Object::freeze(&playlists))?;
    let hud = Object::new();
    for (name, method) in [
        ("getState", "hermesHud.getState"),
        ("open", "hermesHud.open"),
        ("close", "hermesHud.close"),
    ] {
        put(&hud, name, &direct(method))?;
    }
    put(&api, "hermesHud", &Object::freeze(&hud))?;
    let desktop = Object::new();
    for (name, method) in [
        ("list", "desktopWindows.list"),
        ("status", "desktopWindows.status"),
        ("detach", "desktopWindows.detach"),
    ] {
        put(&desktop, name, &direct(method))?;
    }
    let attach =
        Closure::<dyn Fn(JsValue, JsValue) -> Promise>::new(|id: JsValue, top: JsValue| {
            let args = Object::new();
            let _ = put(&args, "windowId", &id);
            let _ = put(
                &args,
                "insetTop",
                &if top.is_undefined() {
                    JsValue::from(64)
                } else {
                    top
                },
            );
            request("desktopWindows.attach".into(), args.into())
        });
    put(&desktop, "attach", &attach.into_js_value())?;
    put(&api, "desktopWindows", &Object::freeze(&desktop))?;
    let service = Object::new();
    let call =
        Closure::<dyn Fn(JsValue, JsValue, JsValue) -> Promise>::new(move |id, method, args| {
            let params = Object::new();
            let _ = put(&params, "serviceId", &id);
            let _ = put(&params, "method", &method);
            let _ = put(&params, "params", &args);
            request("service.request".into(), params.into())
        });
    put(&service, "request", &call.into_js_value())?;
    put(&service, "onEvent", &watch(&SERVICES))?;
    put(&api, "service", &Object::freeze(&service))?;
    let canvas = Object::new();
    put(&canvas, "open", &rpc("canvas.open", "contributionId"))?;
    put(&canvas, "setAppearance", &direct("canvas.setAppearance"))?;
    put(&api, "canvas", &Object::freeze(&canvas))?;
    let files = Object::new();
    for (name, action) in [
        ("roots", "files.roots"),
        ("pickFolder", "files.pickFolder"),
        ("revoke", "files.revoke"),
        ("list", "files.list"),
        ("stat", "files.stat"),
        ("readText", "files.readText"),
        ("reveal", "files.reveal"),
    ] {
        put(&files, name, &file_rpc(action))?;
    }
    put(&api, "files", &Object::freeze(&files))?;
    put(&api, "onContext", &watch(&WATCH))?;
    put(&api, "onStorageChange", &watch(&STORAGE))?;
    put(&api, "onVisibilityChange", &watch(&VISIBILITY))?;
    put(
        &api,
        "visibility",
        &Closure::<dyn Fn() -> String>::new(visibility).into_js_value(),
    )?;
    if let Some(document) = window.document() {
        install_file_drop(&document)?;
        let changed = Closure::<dyn Fn()>::new(|| {
            notify(&VISIBILITY, &visibility().into(), &JsValue::UNDEFINED)
        })
        .into_js_value();
        document.add_event_listener_with_callback("visibilitychange", changed.unchecked_ref())?;
    }
    put(
        &window,
        "__canvasTTYReply",
        &Closure::<dyn Fn(JsValue)>::new(deliver).into_js_value(),
    )?;
    put(&window, "CanvasTTYPlugin", &Object::freeze(&api))
}

fn install_file_drop(document: &web_sys::Document) -> Result<(), JsValue> {
    let selected = std::rc::Rc::new(RefCell::new(None::<String>));
    let drag = selected.clone();
    let start = Closure::<dyn Fn(web_sys::DragEvent)>::new(move |event: web_sys::DragEvent| {
        drag.replace(
            event
                .is_trusted()
                .then(|| {
                    event
                        .data_transfer()?
                        .get_data("application/x-canvastty-file")
                        .ok()
                })
                .flatten()
                .filter(|v| !v.is_empty()),
        );
    })
    .into_js_value();
    let ignore = Closure::<dyn FnMut(JsValue)>::new(|_| {});
    let end = Closure::<dyn Fn(web_sys::DragEvent)>::new(move |event: web_sys::DragEvent| {
        let Some(token) = selected.take().filter(|_| event.is_trusted()) else {
            return;
        };
        let params = Object::new();
        let _ = put(&params, "token", &token.into());
        let _ = put(&params, "x", &event.client_x().into());
        let _ = put(&params, "y", &event.client_y().into());
        let _ = request("files.drop".into(), params.into()).catch(&ignore);
    })
    .into_js_value();
    document.add_event_listener_with_callback("dragstart", start.unchecked_ref())?;
    document.add_event_listener_with_callback("dragend", end.unchecked_ref())
}
