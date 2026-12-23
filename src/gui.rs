//! Native GUI shell: tao window + wry WebViews.
//!
//! Layout: one chrome WebView (tab strip + omnibox, served from
//! `katsu://chrome`) on top, and one content WebView per tab below it.
//! Chrome talks to Rust over the WebView IPC channel; navigation is
//! decided by the shared [`FilterEngine`] in the navigation handler, and
//! finished pages get their cosmetic CSS injected from the load handler.
//!
//! This module is only compiled with `--features gui`. The engine stays
//! fully usable (and testable) without it.

use crate::adblock::FilterEngine;
use crate::bookmarks::Bookmarks;
use crate::history::History;
use crate::pages::{route, PageContext};
use crate::settings::Settings;
use crate::tabs::BrowserState;
use crate::url_util;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::{Window, WindowBuilder};
use wry::http::{header::CONTENT_TYPE, Request, Response};
use wry::{WebView, WebViewBuilder};

const CHROME_HEIGHT: f64 = 64.0;
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
                           (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36 KatsuBrowser/0.1";

struct GuiState {
    browser: BrowserState,
    history: History,
    bookmarks: Bookmarks,
    settings: Settings,
    profile: PathBuf,
    chrome: Option<WebView>,
    contents: Vec<(u64, WebView)>,
}

type Shared = Arc<Mutex<GuiState>>;

/// Engine + one-shot bypass live in their own cells so the navigation
/// handler never needs the (potentially held) GUI state lock.
struct SharedRefs {
    engine: Arc<Mutex<FilterEngine>>,
    allow_once: Arc<AtomicBool>,
}

fn load_profile(profile: PathBuf) -> (History, Bookmarks, Settings, FilterEngine) {
    let history = History::load(&profile.join("history.json"));
    let bookmarks = Bookmarks::load(&profile.join("bookmarks.json"));
    let settings = Settings::load(&profile.join("settings.json"));
    let mut engine = FilterEngine::default_engine();
    engine.enabled = settings.adblock_enabled;
    engine.strict = settings.strict_mode;
    if let Ok(added) = engine.load_file(&profile.join("rules.txt")) {
        if added > 0 {
            eprintln!("Katsu: loaded {added} user rules");
        }
    }
    (history, bookmarks, settings, engine)
}

fn persist(state: &GuiState) {
    let _ = state.history.save(&state.profile.join("history.json"));
    let _ = state.bookmarks.save(&state.profile.join("bookmarks.json"));
    let _ = state.settings.save(&state.profile.join("settings.json"));
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::LogicalPosition::new(x, y).into(),
        size: wry::dpi::LogicalSize::new(w, h).into(),
    }
}

fn sync_chrome(state: &Shared, engine: &Arc<Mutex<FilterEngine>>) {
    let Ok(mut guard) = state.lock() else {
        return;
    };
    let engine_enabled = engine.lock().map(|e| e.enabled).unwrap_or(true);
    let blocked = engine.lock().map(|e| e.blocked_count()).unwrap_or(0);
    let script = format!(
        "window.katsuChrome && window.katsuChrome.setState({})",
        chrome_state_json_with(&guard, engine_enabled, blocked)
    );
    if let Some(chrome) = &guard.chrome {
        let _ = chrome.evaluate_script(&script);
    }
}

fn chrome_state_json_with(state: &GuiState, enabled: bool, blocked: u64) -> String {
    let tabs: Vec<crate::json::Value> = state
        .browser
        .tabs
        .iter()
        .map(|tab| {
            crate::json::Value::object(vec![
                ("id".into(), crate::json::Value::int(tab.id as i64)),
                (
                    "title".into(),
                    crate::json::Value::string(if tab.title.is_empty() {
                        tab.url.clone()
                    } else {
                        tab.title.clone()
                    }),
                ),
                ("url".into(), crate::json::Value::string(&tab.url)),
                (
                    "active".into(),
                    crate::json::Value::bool_value(state.browser.active_id == Some(tab.id)),
                ),
                ("pinned".into(), crate::json::Value::bool_value(tab.pinned)),
                (
                    "incognito".into(),
                    crate::json::Value::bool_value(tab.incognito),
                ),
            ])
        })
        .collect();
    crate::json::to_string(&crate::json::Value::object(vec![
        ("tabs".into(), crate::json::Value::array(tabs)),
        (
            "active_url".into(),
            crate::json::Value::string(
                state
                    .browser
                    .active()
                    .map(|t| t.url.clone())
                    .unwrap_or_default(),
            ),
        ),
        (
            "adblock_enabled".into(),
            crate::json::Value::bool_value(enabled),
        ),
        (
            "blocked_count".into(),
            crate::json::Value::int(blocked as i64),
        ),
    ]))
}

fn custom_protocol(
    state: &Shared,
    engine: &Arc<Mutex<FilterEngine>>,
) -> impl Fn(wry::WebViewId<'_>, Request<Vec<u8>>) -> Response<std::borrow::Cow<'static, [u8]>> + 'static
{
    let state = Arc::clone(state);
    let engine = Arc::clone(engine);
    move |_id, request| {
        let uri = request.uri().clone();
        let path = uri.path().to_string();
        let query_url = uri
            .query()
            .and_then(|q| q.split('&').find_map(|pair| pair.strip_prefix("url=")))
            .map(url_util::percent_decode);
        let guard = state.lock().unwrap();
        let enabled = engine.lock().map(|e| e.enabled).unwrap_or(true);
        let blocked = engine.lock().map(|e| e.blocked_count()).unwrap_or(0);
        let ctx = PageContext {
            settings: &guard.settings,
            history: &guard.history,
            bookmarks: &guard.bookmarks,
            browser: &guard.browser,
            adblock_enabled: enabled,
            blocked_count: blocked,
            blocked_url: query_url.as_deref(),
        };
        let (content_type, html) = route(&path, &ctx);
        Response::builder()
            .header(CONTENT_TYPE, content_type)
            .status(200)
            .body(html.into_bytes())
            .unwrap()
            .map(Into::into)
    }
}

enum GuiEvent {
    NewTab { incognito: bool },
}

fn ipc_handler(
    state: &Shared,
    refs: &SharedRefs,
    proxy: tao::event_loop::EventLoopProxy<GuiEvent>,
) -> impl Fn(Request<String>) + 'static {
    let state = Arc::clone(state);
    let engine = Arc::clone(&refs.engine);
    let allow_once = Arc::clone(&refs.allow_once);
    move |request| {
        handle_ipc(&state, &engine, &allow_once, &proxy, request.body());
    }
}

/// Navigate the active tab to `url` (model + WebView), if there is one.
fn navigate_active(guard: &mut GuiState, url: &str) {
    let Some(tab_id) = guard.browser.active_id else {
        return;
    };
    if let Some(tab) = guard.browser.find_mut(tab_id) {
        tab.navigate(url.to_string());
    }
    load_url_for(guard, tab_id, url);
}

/// Load `url` into the WebView of `tab_id`, if present.
fn load_url_for(guard: &mut GuiState, tab_id: u64, url: &str) {
    if let Some((_, webview)) = guard.contents.iter().find(|(id, _)| *id == tab_id) {
        let _ = webview.load_url(url);
    }
}

fn handle_ipc(
    state: &Shared,
    engine: &Arc<Mutex<FilterEngine>>,
    allow_once: &Arc<AtomicBool>,
    proxy: &tao::event_loop::EventLoopProxy<GuiEvent>,
    body: &str,
) {
    let Ok(value) = crate::json::parse(body) else {
        return;
    };
    let Some(cmd) = value
        .get("cmd")
        .and_then(|v| v.as_str().map(str::to_string))
    else {
        return;
    };
    let get_str = |key: &str| value.get(key).and_then(|v| v.as_str().map(str::to_string));

    let mut guard = state.lock().unwrap();
    match cmd.as_str() {
        "navigate" => {
            let Some(raw) = get_str("url") else { return };
            let resolved = resolve(&guard.settings, &raw);
            if resolved.is_empty() {
                return;
            }
            navigate_active(&mut guard, &resolved);
        }
        "new_tab" => {
            // Building a WebView needs the `Window`, which lives in the
            // event-loop closure. Ask the loop to create the tab instead.
            let incognito = value
                .get("incognito")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let _ = proxy.send_event(GuiEvent::NewTab { incognito });
        }
        "navigate_force" => {
            if let Some(raw) = get_str("url") {
                allow_once.store(true, Ordering::SeqCst);
                navigate_active(&mut guard, &raw);
            }
        }
        "back" => {
            let target = guard
                .browser
                .active_id
                .and_then(|id| guard.browser.find_mut(id).and_then(|tab| tab.go_back()));
            if let (Some(url), Some(id)) = (target, guard.browser.active_id) {
                load_url_for(&mut guard, id, &url);
            }
        }
        "forward" => {
            let target = guard
                .browser
                .active_id
                .and_then(|id| guard.browser.find_mut(id).and_then(|tab| tab.go_forward()));
            if let (Some(url), Some(id)) = (target, guard.browser.active_id) {
                load_url_for(&mut guard, id, &url);
            }
        }
        "reload" => {
            if let Some(id) = guard.browser.active_id {
                if let Some((_, webview)) = guard.contents.iter().find(|(cid, _)| *cid == id) {
                    let _ = webview.reload();
                }
            }
        }
        "home" => {
            let homepage = guard.settings.homepage.clone();
            navigate_active(&mut guard, &homepage);
        }
        "close_tab" => {
            let target = get_str("id")
                .and_then(|s| s.parse::<u64>().ok())
                .or(guard.browser.active_id);
            if let Some(id) = target {
                guard.browser.close_tab(id);
                guard.contents.retain(|(cid, _)| *cid != id);
                show_active(&mut guard);
            }
        }
        "activate_tab" => {
            if let Some(id) = get_str("id").and_then(|s| s.parse::<u64>().ok()) {
                guard.browser.activate(id);
                show_active(&mut guard);
            }
        }
        "toggle_adblock" => {
            guard.settings.adblock_enabled = !guard.settings.adblock_enabled;
            if let Ok(mut e) = engine.lock() {
                e.enabled = guard.settings.adblock_enabled;
            }
            persist(&guard);
        }
        "bookmark_toggle" => {
            if let Some(tab) = guard.browser.active().cloned() {
                let title = if tab.title.is_empty() {
                    tab.url.clone()
                } else {
                    tab.title.clone()
                };
                guard.bookmarks.toggle(title, tab.url);
                persist(&guard);
            }
        }
        "remove_bookmark" => {
            if let Some(url) = get_str("url") {
                guard.bookmarks.remove(&url);
                persist(&guard);
            }
        }
        "clear_history" => {
            guard.history.clear();
            persist(&guard);
        }
        "set_setting" => {
            if let (Some(key), Some(raw)) = (get_str("key"), get_str("value")) {
                if guard.settings.set(&key, &raw).is_ok() {
                    if let Ok(mut e) = engine.lock() {
                        e.enabled = guard.settings.adblock_enabled;
                        e.strict = guard.settings.strict_mode;
                    }
                    persist(&guard);
                }
            }
        }
        _ => {}
    }
    drop(guard);
    sync_chrome(state, engine);
}

/// Show only the active tab's WebView (hide the others).
fn show_active(state: &mut GuiState) {
    let active = state.browser.active_id;
    for (id, webview) in &state.contents {
        let _ = webview.set_visible(active == Some(*id));
    }
}

fn resolve(settings: &Settings, input: &str) -> String {
    url_util::resolve_input(input, settings.search_engine.template())
}

fn build_content_webview(
    state: &Shared,
    refs: &SharedRefs,
    proxy: tao::event_loop::EventLoopProxy<GuiEvent>,
    window: &Window,
    tab_id: u64,
    url: &str,
    incognito: bool,
    visible: bool,
) -> wry::Result<WebView> {
    let protocol = custom_protocol(state, &refs.engine);
    let ipc = ipc_handler(state, refs, proxy);
    let engine = Arc::clone(&refs.engine);
    let allow_once = Arc::clone(&refs.allow_once);
    let builder = WebViewBuilder::new()
        .with_url(url)
        .with_user_agent(USER_AGENT)
        .with_incognito(incognito)
        .with_visible(visible)
        .with_custom_protocol("katsu".into(), protocol)
        .with_ipc_handler(ipc)
        .with_navigation_handler(move |uri| {
            if allow_once.swap(false, Ordering::SeqCst) {
                return true;
            }
            if uri.starts_with("katsu://") || uri.starts_with("about:") {
                return true;
            }
            let mut engine = engine.lock().unwrap();
            !engine
                .should_block(&uri, crate::adblock::ResourceType::MainFrame, None)
                .blocked
        })
        .with_on_page_load_handler({
            let state = Arc::clone(state);
            let engine = Arc::clone(&refs.engine);
            move |event, uri| {
                if event != wry::PageLoadEvent::Finished {
                    return;
                }
                let mut guard = state.lock().unwrap();
                if let Some(tab) = guard.browser.find_mut(tab_id) {
                    tab.loading = false;
                }
                let parsed = url_util::parse(&uri);
                let is_web = parsed.as_ref().is_some_and(|p| p.is_http());
                if is_web {
                    let tab_incognito = guard.browser.find(tab_id).is_some_and(|t| t.incognito);
                    if !tab_incognito {
                        let title = parsed.as_ref().map(|p| p.host.clone()).unwrap_or_default();
                        guard.history.record(uri.clone(), title);
                    }
                }
                // Cosmetic filtering: inject ad-hiding CSS for this domain.
                if is_web {
                    if let Some(domain) = parsed.and_then(|p| url_util::domain_of(&p.host)) {
                        let css = engine.lock().map(|e| e.cosmetic_css(&domain)).unwrap_or_default();
                        if !css.is_empty() {
                            if let Some((_, webview)) = guard.contents.iter().find(|(id, _)| *id == tab_id) {
                                let script = format!(
                                    "(() => {{ const s = document.createElement('style'); \
                                     s.textContent = {}; document.head && document.head.appendChild(s); }})()",
                                    crate::json::to_string(&crate::json::Value::string(&css))
                                );
                                let _ = webview.evaluate_script(&script);
                            }
                        }
                    }
                }
                persist(&guard);
                drop(guard);
                sync_chrome(&state, &engine);
            }
        });

    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .expect("GTK window should have a vbox");
        builder.build_gtk(vbox)
    }
    #[cfg(not(target_os = "linux"))]
    {
        builder.build(window)
    }
}

pub fn run() -> wry::Result<()> {
    let profile = crate::profile::profile_dir();
    let (history, bookmarks, settings, engine) = load_profile(profile.clone());
    let state: Shared = Arc::new(Mutex::new(GuiState {
        browser: BrowserState::new(),
        history,
        bookmarks,
        settings,
        profile,
        chrome: None,
        contents: Vec::new(),
    }));
    let refs = SharedRefs {
        engine: Arc::new(Mutex::new(engine)),
        allow_once: Arc::new(AtomicBool::new(false)),
    };

    let event_loop: EventLoop<GuiEvent> = EventLoop::new();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Katsu Browser")
        .with_inner_size(LogicalSize::new(1280, 800))
        .with_min_inner_size(LogicalSize::new(720, 480))
        .build(&event_loop)
        .expect("failed to create window");

    // Chrome (tab strip + omnibox) on top.
    let chrome_builder = WebViewBuilder::new()
        .with_url("katsu://chrome")
        .with_custom_protocol("katsu".into(), custom_protocol(&state, &refs.engine))
        .with_ipc_handler(ipc_handler(&state, &refs, proxy.clone()));
    #[cfg(target_os = "linux")]
    let chrome = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window
            .default_vbox()
            .expect("GTK window should have a vbox");
        chrome_builder.build_gtk(vbox)?
    };
    #[cfg(not(target_os = "linux"))]
    let chrome = {
        let chrome = chrome_builder.build(&window)?;
        if let Ok(size) = window.inner_size() {
            let logical = size.to_logical::<f64>(window.scale_factor());
            let _ = chrome.set_bounds(rect(0.0, 0.0, logical.width, CHROME_HEIGHT));
        }
        chrome
    };

    // First tab: new-tab page.
    let first_tab_id = {
        let mut guard = state.lock().unwrap();
        guard.browser.open_new_tab()
    };
    let first_webview = build_content_webview(
        &state,
        &refs,
        proxy.clone(),
        &window,
        first_tab_id,
        "katsu://newtab",
        false,
        true,
    )?;
    {
        let mut guard = state.lock().unwrap();
        guard.chrome = Some(chrome);
        guard.contents.push((first_tab_id, first_webview));
    }
    sync_chrome(&state, &refs.engine);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Ok(guard) = state.lock() {
                    if guard.settings.clear_on_exit {
                        drop(guard);
                        if let Ok(mut guard) = state.lock() {
                            guard.history.clear();
                            persist(&guard);
                        }
                    } else {
                        persist(&guard);
                    }
                }
                *control_flow = ControlFlow::Exit;
            }
            #[cfg(not(target_os = "linux"))]
            Event::WindowEvent {
                event: WindowEvent::Resized(size),
                ..
            } => {
                let logical = size.to_logical::<f64>(window.scale_factor());
                if let Ok(guard) = state.lock() {
                    if let Some(chrome) = &guard.chrome {
                        let _ = chrome.set_bounds(rect(0.0, 0.0, logical.width, CHROME_HEIGHT));
                    }
                    for (_, webview) in &guard.contents {
                        let _ = webview.set_bounds(rect(
                            0.0,
                            CHROME_HEIGHT,
                            logical.width,
                            (logical.height - CHROME_HEIGHT).max(1.0),
                        ));
                    }
                }
            }
            Event::UserEvent(GuiEvent::NewTab { incognito }) => {
                let tab_id = {
                    let mut guard = state.lock().unwrap();
                    guard.browser.open_tab("katsu://newtab", incognito)
                };
                if let Ok(webview) = build_content_webview(
                    &state,
                    &refs,
                    proxy.clone(),
                    &window,
                    tab_id,
                    "katsu://newtab",
                    incognito,
                    false,
                ) {
                    let mut guard = state.lock().unwrap();
                    guard.contents.push((tab_id, webview));
                    show_active(&mut guard);
                    drop(guard);
                    sync_chrome(&state, &refs.engine);
                }
            }
            _ => {}
        }
    });
    Ok(())
}
