//! Fenovia Browser — native Rust shell embedding the Servo engine.
//!
//! A real browser: Servo renders and runs pages in-process; the chrome
//! (tabs, address bar, bookmarks bar, menu, privacy shield, new-tab page,
//! settings/history/bookmarks/downloads/about) is native egui drawn in
//! Phantom's liquid-glass design. Bookmarks, history, and settings
//! persist under ~/.config/fenovia/.
//!
//! Window/egui integration pattern adapted from servoshell
//! (ports/servoshell/desktop, MPL-2.0): Servo paints into an offscreen
//! context, egui blits it under the chrome. See NOTICE.md.

mod icons;
mod keyutils;
mod liquid;
mod theme;

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Id, Key, LayerId, Order, PaintCallback, Painter,
    Pos2, Rect, Sense, Shape, Stroke, TextEdit, Vec2,
};
use egui_glow::{CallbackFn, EguiGlow};
use euclid::{Point2D, Scale, Size2D};
use icons::{draw_icon, Icon};
use serde::{Deserialize, Serialize};
use servo::{
    DeviceIndependentPixel, DevicePixel, DevicePoint, EventLoopWaker, InputEvent, JSValue,
    LoadStatus, Modifiers, MouseButton as ServoMouseButton, MouseButtonAction, MouseButtonEvent,
    MouseLeftViewportEvent, MouseMoveEvent, OffscreenRenderingContext, RenderingContext, Servo,
    ServoBuilder, UserContentManager, UserScript, WebResourceLoad, WebResourceResponse, WebView,
    WebViewBuilder, WheelDelta, WheelEvent, WheelMode, WindowRenderingContext,
};
use theme::{
    bezier_blob, blob_points, centred_text, draw_favicon, draw_logo, fit_text, focus_glow,
    glass_shadow, gradient_color, inset_highlight, left_text, lerp_color, measure, outfit, palette,
    rounded_fill, rounded_stroke, with_alpha, Palette,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::EventLoop;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::Window;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Web,
    NewTab,
    Settings,
    History,
    Bookmarks,
    Downloads,
    About,
}

impl Page {
    fn address(self) -> &'static str {
        match self {
            Page::Web => "",
            Page::NewTab => "fenovia://newtab",
            Page::Settings => "fenovia://settings",
            Page::History => "fenovia://history",
            Page::Bookmarks => "fenovia://bookmarks",
            Page::Downloads => "fenovia://downloads",
            Page::About => "fenovia://about",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Page::Web => "",
            Page::NewTab => "New tab",
            Page::Settings => "Settings",
            Page::History => "History",
            Page::Bookmarks => "Bookmarks",
            Page::Downloads => "Downloads",
            Page::About => "About Fenovia",
        }
    }
    fn from_address(address: &str) -> Option<Page> {
        match address {
            "fenovia://newtab" => Some(Page::NewTab),
            "fenovia://settings" => Some(Page::Settings),
            "fenovia://history" => Some(Page::History),
            "fenovia://bookmarks" => Some(Page::Bookmarks),
            "fenovia://downloads" => Some(Page::Downloads),
            "fenovia://about" => Some(Page::About),
            _ => None,
        }
    }
}

struct Tab {
    webview: WebView,
    page: Page,
    title: String,
    url: String,
    branch: bool,
    zoom: f32,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct DownloadRecord {
    name: String,
    url: String,
    path: String,
    size: u64,
    status: String,
    when: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct ProvRecord {
    host: String,
    url: String,
    title: String,
    verdict: String,
    branch_of: String,
    when: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Persisted {
    bookmarks: Vec<(String, String)>,
    history: Vec<(String, String, String)>,
    light_theme: bool,
    show_bookmarks_bar: bool,
    #[serde(default)]
    downloads: Vec<DownloadRecord>,
    #[serde(default)]
    provenance: Vec<ProvRecord>,
    #[serde(default)]
    session: Vec<String>,
    #[serde(default)]
    session_active: usize,
    #[serde(default = "default_true")]
    shield_trackers: bool,
    #[serde(default = "default_true")]
    shield_cookies: bool,
    #[serde(default = "default_true")]
    shield_https: bool,
    #[serde(default = "default_dial")]
    dial: String,
}

fn default_true() -> bool {
    true
}
fn default_dial() -> String {
    "shadow".to_string()
}

impl Default for Persisted {
    fn default() -> Self {
        Self {
            bookmarks: [
                ("Servo", "https://servo.org"),
                ("GitHub", "https://github.com"),
                ("MDN", "https://developer.mozilla.org"),
                ("Rust", "https://rust-lang.org"),
                ("Wikipedia", "https://wikipedia.org"),
            ]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
            history: Vec::new(),
            light_theme: false,
            show_bookmarks_bar: true,
            downloads: Vec::new(),
            provenance: Vec::new(),
            session: Vec::new(),
            session_active: 0,
            shield_trackers: true,
            shield_cookies: true,
            shield_https: true,
            dial: "shadow".to_string(),
        }
    }
}

fn state_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("fenovia").join("state.json")
}

fn load_persisted() -> Persisted {
    std::fs::read_to_string(state_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_persisted(state: &Persisted) {
    let path = state_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let _ = std::fs::write(path, text);
    }
}

#[derive(Default, Clone)]
struct Chrome {
    location: String,
    location_dirty: bool,
    location_focused: bool,
    search_text: String,
    find_text: String,
    menu_open: bool,
    shield_open: bool,
    find_open: bool,
    toolbar_height: f32,
    /// Displayed blob (x, width) and its in-flight slide animation
    /// (from, to, start) — .45s cubic-bezier(.3,1.5,.5,1).
    blob_rect: Option<(f32, f32)>,
    blob_anim: Option<((f32, f32), (f32, f32), std::time::Instant)>,
    /// Omni loading sweep start (.sweep.go, .8s).
    sweep_start: Option<std::time::Instant>,
    restore_tabs: bool,
    /// Internal-page scroll (the design scrolls #view).
    page_scroll: f32,
    page_content_h: f32,
}

enum Command {
    Navigate(String),
    NewTab,
    CloseTab(usize),
    ActivateTab(usize),
    Back,
    Forward,
    Reload,
    Home,
    ToggleBookmark,
    OpenPage(Page),
    ToggleTheme,
    WindowMinimize,
    WindowMaximize,
    WindowClose,
    ToggleBookmarksBar,
    Find(String),
    DownloadCurrent,
    Zoom(f32),
    ShieldChanged,
}

struct AppState {
    window: Window,
    servo: Servo,
    offscreen: Rc<OffscreenRenderingContext>,
    egui: RefCell<EguiGlow>,
    tabs: RefCell<Vec<Tab>>,
    active: Cell<usize>,
    chrome: RefCell<Chrome>,
    persisted: RefCell<Persisted>,
    modifiers: Cell<ModifiersState>,
    cursor: Cell<PhysicalPosition<f64>>,
    user_content: Rc<UserContentManager>,
    cookie_script: RefCell<Option<Rc<UserScript>>>,
    blocked: Cell<u64>,
    closed: Cell<bool>,
}

impl AppState {
    fn active_tab_index(&self) -> usize {
        let len = self.tabs.borrow().len();
        self.active.get().min(len.saturating_sub(1))
    }

    fn kick_sweep(&self) {
        self.chrome.borrow_mut().sweep_start = Some(std::time::Instant::now());
    }

    fn new_tab(&self, page: Page, url: Option<Url>) {
        let target = url.unwrap_or_else(|| Url::parse("about:blank").unwrap());
        let webview = WebViewBuilder::new(&self.servo, self.offscreen.clone())
            .url(target.clone())
            .hidpi_scale_factor(Scale::new(self.window.scale_factor() as f32))
            .delegate(Rc::new(Delegate(self as *const AppState)))
            .user_content_manager(self.user_content.clone())
            .build();
        let title = if page == Page::Web {
            host_of(target.as_str())
        } else {
            page.title().to_string()
        };
        self.tabs.borrow_mut().push(Tab {
            webview,
            page,
            title,
            url: target.to_string(),
            branch: false,
            zoom: 1.0,
        });
        self.active.set(self.tabs.borrow().len() - 1);
        {
            let mut c = self.chrome.borrow_mut();
            c.page_scroll = 0.0;
            c.sweep_start = Some(std::time::Instant::now());
        }
        self.sync_chrome_location();
        self.window.request_redraw();
    }

    fn sync_chrome_location(&self) {
        let index = self.active_tab_index();
        let tabs = self.tabs.borrow();
        if let Some(tab) = tabs.get(index) {
            let mut chrome = self.chrome.borrow_mut();
            if !chrome.location_dirty {
                chrome.location = if tab.page == Page::NewTab {
                    String::new()
                } else if tab.page == Page::Web {
                    tab.url.clone()
                } else {
                    tab.page.address().to_string()
                };
            }
        }
    }

    fn navigate_active(&self, address: &str) {
        let mut address = normalize_address(address);
        if self.persisted.borrow().shield_https
            && address.starts_with("http://")
            && !address.starts_with("http://localhost")
            && !address.starts_with("http://127.")
        {
            address = format!("https://{}", &address[7..]);
        }
        if is_download_url(&address) {
            self.start_download(&address);
            self.navigate_active("fenovia://downloads");
            return;
        }
        let index = self.active_tab_index();
        if let Some(page) = Page::from_address(&address) {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.get_mut(index) {
                tab.page = page;
                tab.title = page.title().to_string();
            }
        } else if let Ok(url) = Url::parse(&address) {
            let tabs = self.tabs.borrow();
            if let Some(tab) = tabs.get(index) {
                tab.webview.load(url);
            }
            drop(tabs);
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.get_mut(index) {
                tab.page = Page::Web;
                tab.url = address.clone();
                tab.title = host_of(&address);
            }
            drop(tabs);
            self.record_provenance(&address, "");
        }
        {
            let mut c = self.chrome.borrow_mut();
            c.location_dirty = false;
            c.page_scroll = 0.0;
            c.menu_open = false;
            c.shield_open = false;
            c.sweep_start = Some(std::time::Instant::now());
        }
        self.sync_chrome_location();
        self.window.request_redraw();
    }

    fn apply(&self, command: Command) {
        match command {
            Command::Navigate(address) => self.navigate_active(&address),
            Command::NewTab => self.new_tab(Page::NewTab, None),
            Command::CloseTab(index) => {
                let mut tabs = self.tabs.borrow_mut();
                if index < tabs.len() {
                    tabs.remove(index);
                }
                drop(tabs);
                if self.tabs.borrow().is_empty() {
                    self.new_tab(Page::NewTab, None);
                } else {
                    let active = self.active_tab_index();
                    self.active.set(active);
                    self.sync_chrome_location();
                }
                self.window.request_redraw();
            }
            Command::ActivateTab(index) => {
                self.active.set(index);
                self.chrome.borrow_mut().location_dirty = false;
                self.sync_chrome_location();
                self.window.request_redraw();
            }
            Command::Back => {
                self.kick_sweep();
                self.with_active_webview(|w| w.go_back(1));
            }
            Command::Forward => {
                self.kick_sweep();
                self.with_active_webview(|w| w.go_forward(1));
            }
            Command::Reload => {
                let index = self.active_tab_index();
                let page = self.tabs.borrow().get(index).map(|t| t.page);
                if page == Some(Page::Web) {
                    self.kick_sweep();
                    self.with_active_webview(|w| w.reload());
                } else {
                    self.window.request_redraw();
                }
            }
            Command::Home => self.navigate_active("fenovia://newtab"),
            Command::ToggleBookmark => {
                let index = self.active_tab_index();
                let current = self
                    .tabs
                    .borrow()
                    .get(index)
                    .filter(|t| t.page == Page::Web)
                    .map(|t| (t.title.clone(), t.url.clone()));
                if let Some((title, url)) = current {
                    let mut persisted = self.persisted.borrow_mut();
                    if let Some(pos) = persisted.bookmarks.iter().position(|(_, u)| *u == url) {
                        persisted.bookmarks.remove(pos);
                    } else {
                        persisted.bookmarks.push((title, url));
                    }
                    save_persisted(&persisted);
                }
                self.window.request_redraw();
            }
            Command::OpenPage(page) => self.navigate_active(page.address()),
            Command::WindowMinimize => self.window.set_minimized(true),
            Command::WindowMaximize => self.window.set_maximized(!self.window.is_maximized()),
            Command::WindowClose => {
                self.closed.set(true);
            }
            Command::ToggleTheme => {
                let mut persisted = self.persisted.borrow_mut();
                persisted.light_theme = !persisted.light_theme;
                save_persisted(&persisted);
                self.window.request_redraw();
            }
            Command::ToggleBookmarksBar => {
                let mut persisted = self.persisted.borrow_mut();
                persisted.show_bookmarks_bar = !persisted.show_bookmarks_bar;
                save_persisted(&persisted);
                self.window.request_redraw();
            }
            Command::Find(text) => {
                if !text.is_empty() {
                    let script = format!(
                        "window.find({})",
                        serde_json::to_string(&text).unwrap_or_default()
                    );
                    let index = self.active_tab_index();
                    let tabs = self.tabs.borrow();
                    if let Some(tab) = tabs.get(index) {
                        tab.webview.evaluate_javascript(script, |_| {});
                    }
                }
            }
            Command::DownloadCurrent => {
                let index = self.active_tab_index();
                let url = self
                    .tabs
                    .borrow()
                    .get(index)
                    .filter(|t| t.page == Page::Web)
                    .map(|t| t.url.clone());
                if let Some(url) = url {
                    self.start_download(&url);
                    self.navigate_active("fenovia://downloads");
                }
            }
            Command::Zoom(factor) => {
                let index = self.active_tab_index();
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(index) {
                    tab.zoom = (tab.zoom * factor).clamp(0.3, 3.0);
                    let zoom = tab.zoom;
                    tab.webview
                        .evaluate_javascript(format!("document.body.style.zoom = {zoom}"), |_| {});
                }
                self.window.request_redraw();
            }
            Command::ShieldChanged => {
                save_persisted(&self.persisted.borrow());
                self.apply_shield();
                self.window.request_redraw();
            }
        }
        self.save_session();
    }

    fn save_session(&self) {
        let session: Vec<String> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| {
                if t.page == Page::Web {
                    t.url.clone()
                } else {
                    t.page.address().to_string()
                }
            })
            .collect();
        let mut persisted = self.persisted.borrow_mut();
        persisted.session = session;
        persisted.session_active = self.active_tab_index();
        save_persisted(&persisted);
    }

    fn record_provenance(&self, url: &str, branch_of: &str) {
        if !url.starts_with("http") {
            return;
        }
        let mut persisted = self.persisted.borrow_mut();
        if persisted.provenance.first().map(|p| &p.url) == Some(&url.to_string())
            && branch_of.is_empty()
        {
            return;
        }
        persisted.provenance.insert(
            0,
            ProvRecord {
                host: host_of(url),
                url: url.to_string(),
                title: host_of(url),
                verdict: "UNJUDGED".to_string(),
                branch_of: branch_of.to_string(),
                when: clock_now(),
            },
        );
        persisted.provenance.truncate(300);
        save_persisted(&persisted);
    }

    fn start_download(&self, url: &str) {
        let name = url
            .rsplit('/')
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or("download")
            .split('?')
            .next()
            .unwrap_or("download")
            .to_string();
        let dir = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Downloads");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(&name);
        {
            let mut persisted = self.persisted.borrow_mut();
            persisted.downloads.insert(
                0,
                DownloadRecord {
                    name: name.clone(),
                    url: url.to_string(),
                    path: path.to_string_lossy().to_string(),
                    size: 0,
                    status: "downloading".to_string(),
                    when: clock_now(),
                },
            );
            save_persisted(&persisted);
        }
        let url_owned = url.to_string();
        std::thread::spawn(move || {
            let mut builder = ureq::Agent::config_builder().tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            );
            if let Some(proxy) = ureq::Proxy::try_from_env() {
                builder = builder.proxy(Some(proxy));
            }
            let agent: ureq::Agent = builder.build().into();
            let result = agent.get(&url_owned).call().and_then(|mut response| {
                let mut body = response.body_mut().as_reader();
                let mut file = std::fs::File::create(&path).map_err(|e| ureq::Error::Io(e))?;
                std::io::copy(&mut body, &mut file).map_err(ureq::Error::Io)
            });
            // Record outcome back into state.json.
            let mut persisted = load_persisted();
            if let Some(record) = persisted
                .downloads
                .iter_mut()
                .find(|d| d.url == url_owned && d.status == "downloading")
            {
                match result {
                    Ok(size) => {
                        record.size = size;
                        record.status = "complete".to_string();
                    }
                    Err(error) => {
                        record.status = format!("failed: {error}");
                    }
                }
            }
            save_persisted(&persisted);
        });
    }

    fn apply_shield(&self) {
        let cookies = self.persisted.borrow().shield_cookies;
        let mut slot = self.cookie_script.borrow_mut();
        if cookies && slot.is_none() {
            let script = Rc::new(UserScript::new(
                "try { Object.defineProperty(document, 'cookie', { get: function(){ return ''; }, set: function(){}, configurable: true }); } catch (e) {}".to_string(),
                None,
            ));
            self.user_content.add_script(script.clone());
            *slot = Some(script);
        } else if !cookies {
            if let Some(script) = slot.take() {
                self.user_content.remove_script(script);
            }
        }
    }

    fn with_active_webview<R>(&self, f: impl FnOnce(&WebView) -> R) -> Option<R> {
        let index = self.active_tab_index();
        let tabs = self.tabs.borrow();
        tabs.get(index).map(|tab| f(&tab.webview))
    }
}

/// WebView delegate. Holds a raw pointer back to AppState, which lives
/// for the whole event loop; Servo callbacks fire only while it runs.
struct Delegate(*const AppState);

impl servo::WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, _: WebView) {
        unsafe { &*self.0 }.window.request_redraw();
    }

    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        let state = unsafe { &*self.0 };
        if let Some(title) = title.filter(|t| !t.is_empty()) {
            let mut tabs = state.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.webview.id() == webview.id()) {
                if tab.page == Page::Web {
                    tab.title = title;
                }
            }
        }
        state.window.request_redraw();
    }

    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        let state = unsafe { &*self.0 };
        let request = load.request();
        if state.persisted.borrow().shield_trackers && !request.is_for_main_frame {
            let host = request.url.host_str().unwrap_or_default().to_string();
            if is_tracker_host(&host) {
                state.blocked.set(state.blocked.get() + 1);
                let response = WebResourceResponse::new(request.url.clone().into_url());
                let mut intercepted = load.intercept(response);
                intercepted.finish();
                return;
            }
        }
        // Not intercepted: dropping the load lets it continue as normal.
    }

    fn notify_load_status_changed(&self, _webview: WebView, _status: LoadStatus) {
        unsafe { &*self.0 }.window.request_redraw();
    }

    fn notify_url_changed(&self, webview: WebView, url: Url) {
        let state = unsafe { &*self.0 };
        let url_string = url.to_string();
        eprintln!("[fenovia] {url_string}");
        let mut changed = false;
        {
            let mut tabs = state.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.webview.id() == webview.id()) {
                if tab.page == Page::Web && tab.url != url_string {
                    tab.url = url_string.clone();
                    changed = true;
                }
            }
        }
        if url_string.starts_with("http") {
            let title = host_of(&url_string);
            let mut persisted = state.persisted.borrow_mut();
            if persisted.history.first().map(|(_, u, _)| u) != Some(&url_string) {
                persisted
                    .history
                    .insert(0, (title, url_string.clone(), clock_now()));
                persisted.history.truncate(200);
                save_persisted(&persisted);
            }
        }
        let _ = changed;
        state.record_provenance(&url_string, "");
        state.sync_chrome_location();
        state.window.request_redraw();
    }
}

fn is_download_url(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or(url).to_lowercase();
    [
        ".zip", ".tar.gz", ".tgz", ".gz", ".xz", ".7z", ".rar", ".pdf", ".dmg", ".exe", ".msi",
        ".deb", ".rpm", ".iso", ".img", ".apk", ".mp4", ".mp3", ".mov", ".epub",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

const TRACKER_HOSTS: &[&str] = &[
    "google-analytics.com",
    "googletagmanager.com",
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "facebook.net",
    "connect.facebook.net",
    "analytics.twitter.com",
    "ads-twitter.com",
    "hotjar.com",
    "clarity.ms",
    "mixpanel.com",
    "segment.io",
    "segment.com",
    "amplitude.com",
    "fullstory.com",
    "mouseflow.com",
    "crazyegg.com",
    "optimizely.com",
    "quantserve.com",
    "scorecardresearch.com",
    "adnxs.com",
    "criteo.com",
    "taboola.com",
    "outbrain.com",
    "amazon-adsystem.com",
    "adsrvr.org",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "smartadserver.com",
    "teads.tv",
    "yieldmo.com",
    "matomo.cloud",
    "plausible.io",
    "newrelic.com",
    "nr-data.net",
    "sentry.io",
    "bugsnag.com",
    "logrocket.com",
    "heap.io",
    "kissmetrics.com",
];

fn is_tracker_host(host: &str) -> bool {
    TRACKER_HOSTS
        .iter()
        .any(|tracker| host == *tracker || host.ends_with(&format!(".{tracker}")))
}

fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_else(|| url.to_string())
}

fn normalize_address(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return "fenovia://newtab".to_string();
    }
    if text.contains("://") {
        return text.to_string();
    }
    if !text.contains(' ') && text.contains('.') {
        return format!("https://{text}");
    }
    format!(
        "https://duckduckgo.com/?q={}",
        url::form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>()
    )
}

fn clock_now() -> String {
    time::OffsetDateTime::now_local()
        .map(|t| format!("{:02}:{:02}", t.hour(), t.minute()))
        .unwrap_or_default()
}

fn date_line() -> String {
    match time::OffsetDateTime::now_local() {
        Ok(t) => format!(
            "{:02}:{:02}, {} {} {}",
            t.hour(),
            t.minute(),
            t.weekday(),
            t.day(),
            t.month()
        ),
        Err(_) => String::new(),
    }
}

/// `.ib`: a 34px circular chrome button. Hover raises it
/// (`background:var(--raise)` + inset top highlight); disabled buttons
/// sit at `opacity:.32`.
fn ib_button(
    ui: &mut egui::Ui,
    rect: Rect,
    pal: &Palette,
    icon: Icon,
    enabled: bool,
    icon_size: f32,
) -> egui::Response {
    let response = ui.allocate_rect(rect, Sense::click());
    let painter = ui.painter();
    let hover_fade = ui.ctx().animate_bool_with_time(
        Id::new(("ib-hover", rect.min.x as i32, rect.min.y as i32)),
        response.hovered() && enabled,
        0.2,
    );
    if hover_fade > 0.01 {
        painter.circle_filled(
            rect.center(),
            17.0,
            with_alpha(pal.raise, (pal.raise.a() as f32 * hover_fade) as u8),
        );
        painter.line_segment(
            [
                Pos2::new(rect.center().x - 13.0, rect.top() + 1.5),
                Pos2::new(rect.center().x + 13.0, rect.top() + 1.5),
            ],
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, (46.0 * hover_fade) as u8),
            ),
        );
    }
    if response.has_focus() {
        painter.circle_stroke(rect.center(), 16.0, Stroke::new(2.0_f32, pal.ice));
    }
    let colour = if enabled {
        pal.text
    } else {
        with_alpha(pal.text, 82)
    };
    draw_icon(painter, rect.center(), icon_size, icon, colour);
    response
}

/// The glass surface treatment shared by `.page`, `.pop`, `.search`,
/// `.find` and `.dial b`: shadow, glass fill, 1px line, inset highlight.
fn glass_surface(painter: &Painter, rect: Rect, radius: f32, fill: Color32, pal: &Palette) {
    glass_shadow(painter, rect, radius, pal);
    rounded_fill(painter, rect, radius, fill);
    rounded_stroke(painter, rect, radius, Stroke::new(1.0_f32, pal.line));
    inset_highlight(painter, rect, radius, 36);
}

/// Native-checkbox stand-in: 18px, `accent-color:var(--vio)` when on.
fn paint_checkbox(painter: &Painter, centre: Pos2, checked: bool, pal: &Palette) {
    let rect = Rect::from_center_size(centre, Vec2::new(18.0, 18.0));
    if checked {
        rounded_fill(painter, rect, 3.0, pal.vio);
        let pts = vec![
            centre + Vec2::new(-5.0, 0.5),
            centre + Vec2::new(-1.5, 4.0),
            centre + Vec2::new(5.0, -4.0),
        ];
        painter.add(Shape::line(
            pts,
            Stroke::new(2.0_f32, Color32::from_rgb(255, 255, 255)),
        ));
    } else {
        let fill = if pal.light {
            Color32::from_rgba_unmultiplied(20, 22, 58, 15)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 18)
        };
        rounded_fill(painter, rect, 3.0, fill);
        rounded_stroke(
            painter,
            rect,
            3.0,
            Stroke::new(1.0_f32, with_alpha(pal.dim, 160)),
        );
    }
}

/// `.item select`: ink background, line border, 10px radius, 4px 8px padding.
fn paint_select(painter: &Painter, rect: Rect, text: &str, pal: &Palette) {
    rounded_fill(painter, rect, 10.0, pal.select_bg);
    rounded_stroke(painter, rect, 10.0, Stroke::new(1.0_f32, pal.line));
    let font = outfit(14.0, 400);
    let shown = fit_text(painter, text, font.clone(), rect.width() - 34.0);
    left_text(
        painter,
        Pos2::new(rect.left() + 8.0, rect.center().y),
        &shown,
        font,
        pal.text,
    );
    let cx = rect.right() - 11.0;
    let cy = rect.center().y;
    let pts = vec![
        Pos2::new(cx - 4.0, cy - 2.0),
        Pos2::new(cx, cy + 2.5),
        Pos2::new(cx + 4.0, cy - 2.0),
    ];
    painter.add(Shape::line(pts, Stroke::new(1.5_f32, pal.dim)));
}

/// Visible part of `rect` inside `clip`, for hit-testing scrolled rows.
fn vis_rect(rect: Rect, clip: Rect) -> Option<Rect> {
    let r = rect.intersect(clip);
    if r.is_positive() {
        Some(r)
    } else {
        None
    }
}

impl AppState {
    /// Draw chrome + content for one frame; returns commands to apply.
    /// Layout is manual and absolute: strip 52px, bar 56px (9+38+9),
    /// marks 33px — the stylesheet's exact box sizes.
    fn draw(&self, ui: &mut egui::Ui) -> Vec<Command> {
        let ctx = ui.ctx().clone();
        let mut commands = Vec::new();
        let light = self.persisted.borrow().light_theme;
        let pal = palette(light);
        {
            let mut visuals = if light {
                egui::Visuals::light()
            } else {
                egui::Visuals::dark()
            };
            visuals.window_fill = pal.ink;
            visuals.panel_fill = pal.glass;
            visuals.override_text_color = Some(pal.text);
            visuals.selection.bg_fill = pal.vio;
            visuals.widgets.inactive.bg_fill = pal.omni;
            visuals.widgets.inactive.corner_radius = CornerRadius::same(19);
            visuals.widgets.hovered.bg_fill = pal.raise;
            visuals.widgets.hovered.corner_radius = CornerRadius::same(19);
            visuals.widgets.active.bg_fill = pal.raise;
            visuals.widgets.active.corner_radius = CornerRadius::same(19);
            ctx.set_visuals(visuals);
        }
        if !liquid::still() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        let show_marks_cfg = self.persisted.borrow().show_bookmarks_bar;
        let active_index = self.active_tab_index();
        let tab_infos: Vec<(String, Page, bool, bool)> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| {
                (
                    t.title.clone(),
                    t.page,
                    t.webview.can_go_back(),
                    t.webview.can_go_forward(),
                )
            })
            .collect();
        let active_page = tab_infos
            .get(active_index)
            .map(|(_, p, _, _)| *p)
            .unwrap_or(Page::NewTab);
        let (can_back, can_forward) = tab_infos
            .get(active_index)
            .map(|(_, _, b, f)| (*b, *f))
            .unwrap_or((false, false));
        let bookmarks = self.persisted.borrow().bookmarks.clone();
        let history = self.persisted.borrow().history.clone();
        let current_url = self
            .tabs
            .borrow()
            .get(active_index)
            .map(|t| t.url.clone())
            .unwrap_or_default();
        let bookmarked = bookmarks.iter().any(|(_, u)| *u == current_url);

        let mut chrome = self.chrome.borrow().clone();
        let full = ui.available_rect_before_wrap();
        let narrow = full.width() < 700.0;
        let show_marks = show_marks_cfg && !narrow;
        let strip_h = 52.0f32;
        let bar_h = 56.0f32;
        let marks_h = if show_marks { 33.0 } else { 0.0 };
        let top_h = strip_h + bar_h + marks_h;
        chrome.toolbar_height = top_h;
        let content_rect = Rect::from_min_max(Pos2::new(full.min.x, full.min.y + top_h), full.max);

        // Liquid field behind everything (translucent chrome lets it show).
        let t_now = ctx.input(|i| i.time) as f32;
        let mouse = match ctx.input(|i| i.pointer.latest_pos()) {
            Some(pos) => {
                let k = full.width().min(full.height()).max(1.0);
                Vec2::new(
                    (pos.x * 2.0 - full.width()) / k,
                    (full.height() - pos.y * 2.0) / k,
                )
            }
            None => Vec2::new(9.0, 9.0),
        };
        liquid::paint(
            &ctx.layer_painter(LayerId::background()),
            full,
            pal.ink,
            light,
            if liquid::still() { 8.0 } else { t_now + 8.0 },
            mouse,
        );

        // ---- Tab strip (.strip, 52px, bottom-aligned tabs) ----
        let strip_rect = Rect::from_min_size(full.min, Vec2::new(full.width(), strip_h));
        ui.painter()
            .rect_filled(strip_rect, CornerRadius::ZERO, pal.strip);
        let logo_rect = Rect::from_min_size(
            Pos2::new(full.min.x + 12.0, full.min.y + (strip_h - 30.0) / 2.0),
            Vec2::new(30.0, 30.0),
        );
        draw_logo(ui.painter(), logo_rect);
        let tabs_x0 = full.min.x + 12.0 + 30.0 + 8.0;
        let win_w = if narrow { 0.0 } else { 106.0 };
        let win_x = full.max.x - 12.0 - win_w;
        let avail_tabs = (if narrow { full.max.x - 12.0 } else { win_x }) - tabs_x0 - 34.0 - 8.0;
        let n = tab_infos.len();
        let tab_w = if n > 0 {
            (avail_tabs / n as f32).min(200.0).max(0.0)
        } else {
            0.0
        };
        let tabs_end = tabs_x0 + tab_w * n as f32;
        let tab_y = full.min.y + strip_h - 42.0;

        // The sliding blob behind the active tab.
        if n > 0 && tab_w > 0.0 {
            let idx = active_index.min(n - 1);
            let target = (tabs_x0 + tab_w * idx as f32, tab_w);
            let now = std::time::Instant::now();
            let displayed = match chrome.blob_anim {
                Some((from, to, start)) => {
                    let p = start.elapsed().as_secs_f32() / 0.45;
                    if p >= 1.0 {
                        chrome.blob_anim = None;
                        to
                    } else {
                        let e = bezier_blob(p);
                        (from.0 + (to.0 - from.0) * e, from.1 + (to.1 - from.1) * e)
                    }
                }
                None => match chrome.blob_rect {
                    Some(cur)
                        if (cur.0 - target.0).abs() > 0.5 || (cur.1 - target.1).abs() > 0.5 =>
                    {
                        if !liquid::still() {
                            chrome.blob_anim = Some((cur, target, now));
                        }
                        cur
                    }
                    Some(cur) => cur,
                    None => target,
                },
            };
            chrome.blob_rect = Some(displayed);
            let (bx, bw) = displayed;
            let blob_rect = Rect::from_min_size(Pos2::new(bx, tab_y), Vec2::new(bw, 42.0));
            let painter = ui.painter();
            // Ears: quarter-discs flaring 16px either side of the blob.
            let ear = |cx: f32, flip: bool, pts: &mut Vec<Pos2>| {
                for i in 0..=10 {
                    let a = (i as f32 / 10.0) * std::f32::consts::FRAC_PI_2;
                    let (sin, cos) = (a.sin(), a.cos());
                    if flip {
                        pts.push(Pos2::new(cx - 16.0 * cos, tab_y + 26.0 + 16.0 * sin));
                    } else {
                        pts.push(Pos2::new(cx + 16.0 * cos, tab_y + 26.0 + 16.0 * sin));
                    }
                }
            };
            let mut left_pts = Vec::new();
            ear(bx - 16.0, false, &mut left_pts);
            left_pts.push(Pos2::new(bx, tab_y + 42.0));
            painter.add(Shape::convex_polygon(left_pts, pal.glass, Stroke::NONE));
            let mut right_pts = Vec::new();
            ear(bx + bw + 16.0, true, &mut right_pts);
            right_pts.push(Pos2::new(bx + bw, tab_y + 42.0));
            painter.add(Shape::convex_polygon(right_pts, pal.glass, Stroke::NONE));
            painter.rect_filled(
                blob_rect,
                CornerRadius {
                    nw: 18,
                    ne: 18,
                    sw: 0,
                    se: 0,
                },
                pal.glass,
            );
            inset_highlight(painter, blob_rect, 18.0, 72);
        }

        let tab_pad_l = if narrow { 10.0 } else { 14.0 };
        let title_gap = if narrow { 5.0 } else { 9.0 };
        for (index, (title, _, _, _)) in tab_infos.iter().enumerate() {
            if tab_w <= 0.0 {
                break;
            }
            let rect = Rect::from_min_size(
                Pos2::new(tabs_x0 + tab_w * index as f32, tab_y),
                Vec2::new(tab_w, 42.0),
            );
            let selected = index == active_index;
            let resp = ui.allocate_rect(rect, Sense::click());
            let show_close = !narrow || selected;
            let close_rect = Rect::from_center_size(
                Pos2::new(rect.right() - 10.0 - 11.0, rect.center().y),
                Vec2::new(22.0, 22.0),
            );
            let close_resp = if show_close {
                Some(ui.allocate_rect(close_rect, Sense::click()))
            } else {
                None
            };
            let painter = ui.painter();
            if let Some(cr) = &close_resp {
                if cr.hovered() {
                    painter.circle_filled(close_rect.center(), 11.0, pal.raise);
                }
            }
            let initial = title
                .chars()
                .next()
                .unwrap_or('F')
                .to_uppercase()
                .to_string();
            draw_favicon(
                painter,
                Pos2::new(rect.left() + tab_pad_l + 9.0, rect.center().y),
                18.0,
                &initial,
                &pal,
            );
            let text_x = rect.left() + tab_pad_l + 18.0 + title_gap;
            let text_max = if show_close {
                close_rect.left() - 6.0 - text_x
            } else {
                rect.right() - 10.0 - text_x
            }
            .max(0.0);
            let colour = if selected || resp.hovered() {
                pal.text
            } else {
                pal.dim
            };
            let shown = fit_text(painter, title, outfit(14.0, 400), text_max);
            left_text(
                painter,
                Pos2::new(text_x, rect.center().y),
                &shown,
                outfit(14.0, 400),
                colour,
            );
            if let Some(cr) = &close_resp {
                draw_icon(painter, close_rect.center(), 14.0, Icon::Close, pal.text);
                if cr.clicked() {
                    commands.push(Command::CloseTab(index));
                    continue;
                }
            }
            if resp.clicked() {
                commands.push(Command::ActivateTab(index));
            }
        }

        // New tab (.ib after the tab wrap) and window controls (.win).
        let new_rect = Rect::from_min_size(
            Pos2::new(tabs_end + 8.0, full.min.y + strip_h - 34.0),
            Vec2::new(34.0, 34.0),
        );
        if ib_button(ui, new_rect, &pal, Icon::Plus, true, 18.0).clicked() {
            commands.push(Command::NewTab);
        }
        if !narrow {
            let win_y = full.min.y + (strip_h - 34.0) / 2.0;
            let mk =
                |dx: f32| Rect::from_min_size(Pos2::new(win_x + dx, win_y), Vec2::new(34.0, 34.0));
            if ib_button(ui, mk(0.0), &pal, Icon::Minus, true, 14.0).clicked() {
                commands.push(Command::WindowMinimize);
            }
            if ib_button(ui, mk(36.0), &pal, Icon::Square, true, 14.0).clicked() {
                commands.push(Command::WindowMaximize);
            }
            if ib_button(ui, mk(72.0), &pal, Icon::Close, true, 14.0).clicked() {
                commands.push(Command::WindowClose);
            }
        }

        // ---- Toolbar (.bar) ----
        let bar_y = full.min.y + strip_h;
        let bar_rect =
            Rect::from_min_size(Pos2::new(full.min.x, bar_y), Vec2::new(full.width(), bar_h));
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::ZERO, pal.glass);
        let btn_y = bar_y + (bar_h - 34.0) / 2.0;
        let btn = |x: f32| Rect::from_min_size(Pos2::new(x, btn_y), Vec2::new(34.0, 34.0));
        let mut bx = full.min.x + 12.0;
        if ib_button(ui, btn(bx), &pal, Icon::Back, can_back, 18.0).clicked() && can_back {
            commands.push(Command::Back);
        }
        bx += 38.0;
        if !narrow
            && ib_button(ui, btn(bx), &pal, Icon::Forward, can_forward, 18.0).clicked()
            && can_forward
        {
            commands.push(Command::Forward);
        }
        if !narrow {
            bx += 38.0;
        }
        if ib_button(ui, btn(bx), &pal, Icon::Reload, true, 18.0).clicked() {
            commands.push(Command::Reload);
        }
        bx += 38.0;
        if !narrow {
            if ib_button(ui, btn(bx), &pal, Icon::Home, true, 18.0).clicked() {
                commands.push(Command::Home);
            }
            bx += 38.0;
        }
        // Right cluster: history/downloads (.wide), shield, menu.
        let right_count = if narrow { 2 } else { 4 };
        let right_w = right_count as f32 * 34.0 + (right_count as f32 - 1.0) * 4.0;
        let right_x = full.max.x - 12.0 - right_w;
        let omni_x = bx + 4.0 + 6.0;
        let omni_w = (right_x - 4.0 - 6.0 - omni_x).max(120.0);
        let omni_y = bar_y + 9.0;
        let omni_rect = Rect::from_min_size(Pos2::new(omni_x, omni_y), Vec2::new(omni_w, 38.0));
        rounded_fill(ui.painter(), omni_rect, 19.0, pal.omni);
        draw_icon(
            ui.painter(),
            Pos2::new(omni_x + 15.0 + 9.0, omni_y + 19.0),
            18.0,
            Icon::Search,
            pal.text,
        );
        let star_rect = Rect::from_min_size(
            Pos2::new(omni_rect.right() - 3.0 - 34.0, omni_y + 2.0),
            Vec2::new(34.0, 34.0),
        );
        let input_x = omni_x + 15.0 + 18.0 + 9.0;
        let input_rect = Rect::from_min_size(
            Pos2::new(input_x, omni_y),
            Vec2::new((star_rect.left() - 2.0 - input_x).max(10.0), 38.0),
        );
        let field = {
            let edit = TextEdit::singleline(&mut chrome.location)
                .id(Id::new("location"))
                .hint_text("Search or enter address")
                .vertical_align(Align::Center)
                .font(outfit(14.0, 400))
                .text_color(pal.text)
                .frame(Frame::default());
            ui.put(input_rect, edit)
        };
        chrome.location_focused = field.has_focus();
        if field.changed() {
            chrome.location_dirty = true;
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            commands.push(Command::Navigate(chrome.location.clone()));
        }
        // Border + focus glow + loading sweep over the omni box.
        let painter = ui.painter();
        let focus_fade =
            ctx.animate_bool_with_time(Id::new("omni-focus"), chrome.location_focused, 0.3);
        rounded_stroke(
            painter,
            omni_rect,
            19.0,
            Stroke::new(1.0_f32, lerp_color(pal.line, pal.vio, focus_fade)),
        );
        if focus_fade > 0.01 {
            focus_glow(painter, omni_rect, 19.0, &pal, 3.0, 26.0, focus_fade);
        }
        if let Some(start) = chrome.sweep_start {
            let p = start.elapsed().as_secs_f32() / 0.8;
            if p >= 1.0 {
                chrome.sweep_start = None;
            } else {
                let ease_out = |x: f32| 1.0 - (1.0 - x).powi(3);
                let wfrac = if p < 0.9 { ease_out(p / 0.9) } else { 1.0 };
                let alpha = if p > 0.9 { 1.0 - (p - 0.9) / 0.1 } else { 1.0 };
                let sw = omni_w * wfrac;
                let clip = painter.with_clip_rect(omni_rect);
                let steps = 48;
                for i in 0..steps {
                    let sx = omni_x + sw * (i as f32 / steps as f32);
                    let colour = with_alpha(
                        gradient_color((i as f32 + 0.5) / steps as f32),
                        (alpha * 255.0) as u8,
                    );
                    clip.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(sx, omni_y + 36.0),
                            Vec2::new(sw / steps as f32 + 1.0, 2.0),
                        ),
                        CornerRadius::ZERO,
                        colour,
                    );
                }
            }
        }
        // Star (bookmark toggle) inside the omni, right-aligned.
        let star_resp = ui.allocate_rect(star_rect, Sense::click());
        if star_resp.hovered() {
            ui.painter()
                .circle_filled(star_rect.center(), 17.0, pal.raise);
        }
        let star_colour = if bookmarked { pal.dawn } else { pal.text };
        draw_icon(
            ui.painter(),
            star_rect.center(),
            18.0,
            Icon::Star,
            star_colour,
        );
        if star_resp.clicked() {
            commands.push(Command::ToggleBookmark);
        }

        let menu_btn_rect;
        let shield_btn_rect;
        let mut rx = right_x;
        if !narrow {
            if ib_button(ui, btn(rx), &pal, Icon::History, true, 18.0).clicked() {
                commands.push(Command::OpenPage(Page::History));
            }
            rx += 38.0;
            if ib_button(ui, btn(rx), &pal, Icon::Downloads, true, 18.0).clicked() {
                commands.push(Command::OpenPage(Page::Downloads));
            }
            rx += 38.0;
        }
        shield_btn_rect = btn(rx);
        if ib_button(ui, shield_btn_rect, &pal, Icon::Shield, true, 18.0).clicked() {
            chrome.shield_open = !chrome.shield_open;
            chrome.menu_open = false;
        }
        rx += 38.0;
        menu_btn_rect = btn(rx);
        if ib_button(ui, menu_btn_rect, &pal, Icon::Menu, true, 18.0).clicked() {
            chrome.menu_open = !chrome.menu_open;
            chrome.shield_open = false;
        }

        // ---- Bookmarks bar (.marks) ----
        if show_marks {
            let marks_y = bar_y + bar_h;
            let marks_rect = Rect::from_min_size(
                Pos2::new(full.min.x, marks_y),
                Vec2::new(full.width(), marks_h),
            );
            ui.painter()
                .rect_filled(marks_rect, CornerRadius::ZERO, pal.glass);
            ui.painter().line_segment(
                [
                    Pos2::new(full.min.x, marks_y + marks_h - 0.5),
                    Pos2::new(full.max.x, marks_y + marks_h - 0.5),
                ],
                Stroke::new(1.0_f32, pal.line),
            );
            let font = outfit(13.0, 400);
            let mut mx = full.min.x + 12.0;
            for (name, url) in &bookmarks {
                if mx > full.max.x - 12.0 {
                    break;
                }
                let w = measure(ui.painter(), name, font.clone()) + 22.0;
                let rect = Rect::from_min_size(Pos2::new(mx, marks_y), Vec2::new(w, 25.0));
                let resp = ui.allocate_rect(rect, Sense::click());
                if resp.hovered() {
                    rounded_fill(ui.painter(), rect, 12.0, pal.raise);
                }
                left_text(
                    ui.painter(),
                    Pos2::new(mx + 11.0, marks_y + 12.5),
                    name,
                    font.clone(),
                    if resp.hovered() { pal.text } else { pal.dim },
                );
                if resp.clicked() {
                    commands.push(Command::Navigate(url.clone()));
                }
                mx += w + 2.0;
            }
        }

        // ---- Content ----
        if active_page == Page::Web {
            self.paint_webview(&ctx, content_rect);
        } else {
            self.draw_internal_page(
                ui,
                content_rect,
                active_page,
                &pal,
                &bookmarks,
                &history,
                &mut chrome,
                &mut commands,
            );
        }

        // ---- Floating pops (.pop, .find) ----
        let mut menu_rect_opt = None;
        let mut shield_rect_opt = None;
        if chrome.menu_open {
            menu_rect_opt = self.draw_menu_pop(&ctx, &pal, &mut chrome, &mut commands, top_h);
        }
        if chrome.shield_open {
            shield_rect_opt = self.draw_shield_pop(&ctx, &pal, &mut chrome, &mut commands, top_h);
        }
        if chrome.find_open {
            self.draw_find_pop(
                &ctx,
                &pal,
                &mut chrome,
                &mut commands,
                top_h,
                active_page,
                &bookmarks,
                &history,
            );
        }
        let clicked_pos = ctx.input(|i| {
            if i.pointer.primary_clicked() {
                i.pointer.latest_pos()
            } else {
                None
            }
        });
        if let Some(pos) = clicked_pos {
            if chrome.menu_open
                && !menu_btn_rect.contains(pos)
                && !menu_rect_opt.map(|r| r.contains(pos)).unwrap_or(false)
            {
                chrome.menu_open = false;
            }
            if chrome.shield_open
                && !shield_btn_rect.contains(pos)
                && !shield_rect_opt.map(|r| r.contains(pos)).unwrap_or(false)
            {
                chrome.shield_open = false;
            }
        }

        *self.chrome.borrow_mut() = chrome;
        commands
    }

    fn paint_webview(&self, ctx: &egui::Context, rect: Rect) {
        let scale = ctx.pixels_per_point();
        let size = Size2D::<f32, DeviceIndependentPixel>::new(rect.width(), rect.height())
            * Scale::<f32, DeviceIndependentPixel, DevicePixel>::new(scale);
        let index = self.active_tab_index();
        {
            let tabs = self.tabs.borrow();
            if let Some(tab) = tabs.get(index) {
                if size != tab.webview.size().to_f32() {
                    tab.webview
                        .resize(PhysicalSize::new(size.width as u32, size.height as u32));
                }
                self.offscreen
                    .make_current()
                    .expect("offscreen context current");
                tab.webview.paint();
                self.offscreen.present();
            }
        }
        if let Some(render_to_parent) = self.offscreen.render_to_parent_callback() {
            ctx.layer_painter(LayerId::background()).add(PaintCallback {
                rect,
                callback: Arc::new(CallbackFn::new(move |info, painter| {
                    let clip = info.viewport_in_pixels();
                    let rect_in_parent = euclid::Rect::new(
                        Point2D::new(clip.left_px, clip.from_bottom_px),
                        Size2D::new(clip.width_px, clip.height_px),
                    );
                    render_to_parent(painter.gl(), rect_in_parent)
                })),
            });
        }
    }

    /// A `.item` list row: gradient favicon, title over dim URL, dim
    /// right-aligned meta. Title click navigates.
    #[allow(clippy::too_many_arguments)]
    fn list_row(
        &self,
        ui: &mut egui::Ui,
        painter: &Painter,
        clip: Rect,
        row: Rect,
        title: &str,
        url: &str,
        right: &str,
        pal: &Palette,
        commands: &mut Vec<Command>,
    ) {
        let initial = title
            .chars()
            .next()
            .unwrap_or('F')
            .to_uppercase()
            .to_string();
        draw_favicon(
            painter,
            Pos2::new(row.left() + 4.0 + 9.0, row.center().y),
            18.0,
            &initial,
            pal,
        );
        let tx = row.left() + 4.0 + 18.0 + 12.0;
        let right_w = if right.is_empty() {
            0.0
        } else {
            measure(painter, right, outfit(12.0, 400)) + 12.0
        };
        let avail = (row.right() - 4.0 - right_w - tx).max(0.0);
        let title_font = outfit(14.0, 400);
        let shown_t = fit_text(painter, title, title_font.clone(), avail);
        let tw = measure(painter, &shown_t, title_font.clone());
        let shown_u = fit_text(painter, url, outfit(12.0, 400), avail);
        let ty = row.top() + 12.0 + 10.0;
        let uy = ty + 10.0 + 9.0;
        left_text(painter, Pos2::new(tx, ty), &shown_t, title_font, pal.text);
        left_text(
            painter,
            Pos2::new(tx, uy),
            &shown_u,
            outfit(12.0, 400),
            pal.dim,
        );
        let trect = Rect::from_min_size(Pos2::new(tx, ty - 10.0), Vec2::new(tw, 20.0));
        if let Some(v) = vis_rect(trect, clip) {
            if ui.allocate_rect(v, Sense::click()).clicked() {
                commands.push(Command::Navigate(url.to_owned()));
            }
        }
        if !right.is_empty() {
            painter.text(
                Pos2::new(row.right() - 4.0, row.center().y),
                Align2::RIGHT_CENTER,
                right,
                outfit(12.0, 400),
                pal.dim,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_newtab(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        pal: &Palette,
        bookmarks: &[(String, String)],
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
    ) {
        let painter = ui.painter().clone();
        let cx = rect.center().x;
        let word_size = (rect.width() * 0.07).clamp(40.0, 62.0);
        let word_h = word_size * 1.15;
        let date_h = 14.0 * 1.45;
        let dials_n = bookmarks.len().min(6);
        let dial_col_h = 60.0 + 9.0 + 13.0 * 1.45;
        let total = 104.0 + 6.0 + word_h + date_h + 26.0 + 58.0 + 30.0 + dial_col_h;
        let start_y = (rect.min.y + (rect.height() - total) / 2.0).max(rect.min.y + 28.0);

        let float_off = if liquid::still() {
            0.0
        } else {
            let t = ui.ctx().input(|i| i.time) as f32;
            let phase = (t % 6.0) / 6.0;
            -9.0 * (0.5 - 0.5 * (2.0 * std::f32::consts::PI * phase).cos())
        };
        let hero_rect = Rect::from_center_size(
            Pos2::new(cx, start_y + 52.0 + float_off),
            Vec2::new(104.0, 104.0),
        );
        draw_logo(&painter, hero_rect);

        let word_y = start_y + 104.0 + 6.0;
        centred_text(
            &painter,
            Pos2::new(cx, word_y + word_h / 2.0),
            "Fenovia",
            outfit(word_size, 600),
            pal.text,
        );
        let date_y = word_y + word_h;
        centred_text(
            &painter,
            Pos2::new(cx, date_y + date_h / 2.0),
            &date_line(),
            outfit(14.0, 400),
            pal.dim,
        );

        let search_y = date_y + date_h + 26.0;
        let search_w = 580.0f32.min((rect.width() - 40.0).max(0.0));
        let search_rect = Rect::from_min_size(
            Pos2::new(cx - search_w / 2.0, search_y),
            Vec2::new(search_w, 58.0),
        );
        glass_surface(&painter, search_rect, 29.0, pal.glass, pal);
        draw_icon(
            &painter,
            Pos2::new(search_rect.left() + 22.0 + 9.0, search_y + 29.0),
            18.0,
            Icon::Search,
            pal.text,
        );
        let input_rect = Rect::from_min_size(
            Pos2::new(search_rect.left() + 52.0, search_y),
            Vec2::new((search_w - 52.0 - 22.0).max(10.0), 58.0),
        );
        let field = {
            let edit = TextEdit::singleline(&mut chrome.search_text)
                .id(Id::new("bigsearch"))
                .hint_text("Search the web")
                .vertical_align(Align::Center)
                .font(outfit(14.0, 400))
                .text_color(pal.text)
                .frame(Frame::default());
            ui.put(input_rect, edit)
        };
        let search_fade =
            ui.ctx()
                .animate_bool_with_time(Id::new("bigsearch-focus"), field.has_focus(), 0.3);
        if search_fade > 0.01 {
            rounded_stroke(
                &painter,
                search_rect,
                29.0,
                Stroke::new(1.0_f32, lerp_color(pal.line, pal.vio, search_fade)),
            );
            focus_glow(&painter, search_rect, 29.0, pal, 4.0, 44.0, search_fade);
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            commands.push(Command::Navigate(chrome.search_text.clone()));
            chrome.search_text.clear();
        }

        let dial_top = search_y + 58.0 + 30.0;
        if dials_n > 0 {
            let row_w = dials_n as f32 * 84.0 + (dials_n as f32 - 1.0) * 18.0;
            let mut dx = cx - row_w / 2.0;
            for (i, (name, url)) in bookmarks[..dials_n].iter().enumerate() {
                let col = Rect::from_min_size(Pos2::new(dx, dial_top), Vec2::new(84.0, dial_col_h));
                let resp = ui.allocate_rect(col, Sense::click());
                let morph =
                    ui.ctx()
                        .animate_bool_with_time(Id::new(("dial", i)), resp.hovered(), 0.5);
                let bsize = 60.0 * (1.0 + 0.06 * morph);
                let bcentre = Pos2::new(col.center().x, dial_top + 30.0 - 4.0 * morph);
                let brect = Rect::from_center_size(bcentre, Vec2::new(bsize, bsize));
                for i in (1..=12u32).rev() {
                    let grow = i as f32 * 3.0;
                    let frac = i as f32 / 12.0;
                    let alpha = (2.0 + 10.0 * (1.0 - frac)) as u8;
                    painter.circle_filled(
                        bcentre + Vec2::new(0.0, 16.0),
                        bsize / 2.0 + grow,
                        with_alpha(pal.shadow, alpha),
                    );
                }
                painter.add(Shape::convex_polygon(
                    blob_points(brect, morph),
                    pal.glass,
                    Stroke::new(1.0_f32, pal.line),
                ));
                let initial = name
                    .chars()
                    .next()
                    .unwrap_or('F')
                    .to_uppercase()
                    .to_string();
                centred_text(&painter, bcentre, &initial, outfit(21.0, 500), pal.text);
                let label_font = outfit(13.0, 400);
                let shown = fit_text(&painter, name, label_font.clone(), 84.0);
                centred_text(
                    &painter,
                    Pos2::new(col.center().x, dial_top + 60.0 + 9.0 + 9.0),
                    &shown,
                    label_font,
                    pal.text,
                );
                if resp.clicked() {
                    commands.push(Command::Navigate(url.clone()));
                }
                dx += 84.0 + 18.0;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_internal_page(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        page: Page,
        pal: &Palette,
        bookmarks: &[(String, String)],
        history: &[(String, String, String)],
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
    ) {
        if page == Page::NewTab {
            self.draw_newtab(ui, rect, pal, bookmarks, chrome, commands);
            return;
        }
        let painter = ui.painter().with_clip_rect(rect);
        let card_w = (rect.width() - 24.0).min(700.0).max(10.0);
        let inner_w = (card_w - 52.0).max(10.0);
        let lh = |s: f32| s * 1.45;
        let header_h = 28.0 + lh(27.0) + 14.0;
        let row_h_list = 12.0 + lh(14.0) + lh(12.0) + 12.0 + 1.0;
        let downloads = if page == Page::Downloads {
            self.persisted.borrow().downloads.clone()
        } else {
            Vec::new()
        };
        let rows_h = match page {
            Page::Settings => 53.0 + 53.0 + 62.0 + 62.0,
            Page::About => {
                let text = "Fenovia Browser 1.0.2. Pages are rendered by the Servo engine \
                     in-process and shown here; the interface itself is one \
                     surface shared by you and the Resident.";
                painter
                    .layout(text.to_owned(), outfit(14.0, 400), pal.dim, inner_w)
                    .size()
                    .y
            }
            Page::Bookmarks => {
                if bookmarks.is_empty() {
                    lh(14.0)
                } else {
                    row_h_list * bookmarks.len() as f32
                }
            }
            Page::History => {
                if history.is_empty() {
                    lh(14.0)
                } else {
                    row_h_list * history.len() as f32
                }
            }
            Page::Downloads => {
                if downloads.is_empty() {
                    lh(14.0)
                } else {
                    80.0 * downloads.len() as f32
                }
            }
            _ => 0.0,
        };
        let card_h = header_h + rows_h + 28.0;
        chrome.page_content_h = card_h + 56.0;
        let max_scroll = (chrome.page_content_h - rect.height()).max(0.0);
        chrome.page_scroll = chrome.page_scroll.clamp(0.0, max_scroll);
        let card_rect = Rect::from_min_size(
            Pos2::new(
                rect.min.x + (rect.width() - card_w) / 2.0,
                rect.min.y + 28.0 - chrome.page_scroll,
            ),
            Vec2::new(card_w, card_h),
        );
        glass_surface(&painter, card_rect, 26.0, pal.glass, pal);
        let ix = card_rect.left() + 26.0;
        let mut y = card_rect.top() + 28.0;
        left_text(
            &painter,
            Pos2::new(ix, y + lh(27.0) / 2.0),
            page.title(),
            outfit(27.0, 500),
            pal.text,
        );
        y += lh(27.0) + 14.0;
        let border = |painter: &Painter, yy: f32| {
            painter.line_segment(
                [Pos2::new(ix, yy - 0.5), Pos2::new(ix + inner_w, yy - 0.5)],
                Stroke::new(1.0_f32, pal.line),
            );
        };
        match page {
            Page::Settings => {
                let (light_now, marks_now) = {
                    let p = self.persisted.borrow();
                    (p.light_theme, p.show_bookmarks_bar)
                };
                // Appearance + select
                let row_h = 53.0;
                let row = Rect::from_min_size(Pos2::new(ix, y), Vec2::new(inner_w, row_h));
                left_text(
                    &painter,
                    Pos2::new(ix + 4.0, row.center().y),
                    "Appearance",
                    outfit(14.0, 400),
                    pal.text,
                );
                let label = if light_now { "Light" } else { "Dark" };
                let sel_w = measure(&painter, label, outfit(14.0, 400)) + 42.0;
                let sel = Rect::from_min_size(
                    Pos2::new(row.right() - 4.0 - sel_w, row.center().y - 14.0),
                    Vec2::new(sel_w, 28.0),
                );
                paint_select(&painter, sel, label, pal);
                if let Some(v) = vis_rect(sel, rect) {
                    if ui.allocate_rect(v, Sense::click()).clicked() {
                        commands.push(Command::ToggleTheme);
                    }
                }
                border(&painter, y + row_h);
                y += row_h;
                // Search engine (single option in the design)
                let row2 = Rect::from_min_size(Pos2::new(ix, y), Vec2::new(inner_w, row_h));
                left_text(
                    &painter,
                    Pos2::new(ix + 4.0, row2.center().y),
                    "Search engine",
                    outfit(14.0, 400),
                    pal.text,
                );
                let sel_w = measure(&painter, "DuckDuckGo", outfit(14.0, 400)) + 42.0;
                let sel = Rect::from_min_size(
                    Pos2::new(row2.right() - 4.0 - sel_w, row2.center().y - 14.0),
                    Vec2::new(sel_w, 28.0),
                );
                paint_select(&painter, sel, "DuckDuckGo", pal);
                border(&painter, y + row_h);
                y += row_h;
                // Toggles
                let toggles: [(&str, &str, bool, bool); 2] = [
                    (
                        "Show bookmarks bar",
                        "Below the address bar",
                        marks_now,
                        true,
                    ),
                    (
                        "Restore tabs on start",
                        "Reopen your last session",
                        chrome.restore_tabs,
                        false,
                    ),
                ];
                for (i, (title, sub, on, is_marks)) in toggles.iter().enumerate() {
                    let row_h = 62.0;
                    let row = Rect::from_min_size(Pos2::new(ix, y), Vec2::new(inner_w, row_h));
                    let ty = y + 12.0 + lh(14.0) / 2.0;
                    let sy = ty + lh(14.0) / 2.0 + lh(12.0) / 2.0;
                    left_text(
                        &painter,
                        Pos2::new(ix + 4.0, ty),
                        title,
                        outfit(14.0, 400),
                        pal.text,
                    );
                    left_text(
                        &painter,
                        Pos2::new(ix + 4.0, sy),
                        sub,
                        outfit(12.0, 400),
                        pal.dim,
                    );
                    let ccentre = Pos2::new(row.right() - 4.0 - 9.0, row.center().y);
                    paint_checkbox(&painter, ccentre, *on, pal);
                    if let Some(v) = vis_rect(row, rect) {
                        if ui.allocate_rect(v, Sense::click()).clicked() {
                            if *is_marks {
                                commands.push(Command::ToggleBookmarksBar);
                            } else {
                                chrome.restore_tabs = !chrome.restore_tabs;
                            }
                        }
                    }
                    if i == 0 {
                        border(&painter, y + row_h);
                    }
                    y += row_h;
                }
            }
            Page::About => {
                let text = "Fenovia Browser 1.0.2. Pages are rendered by the Servo engine \
                     in-process and shown here; the interface itself is one \
                     surface shared by you and the Resident.";
                let galley = painter.layout(text.to_owned(), outfit(14.0, 400), pal.dim, inner_w);
                painter.galley(Pos2::new(ix, y), galley, pal.dim);
            }
            Page::Bookmarks => {
                if bookmarks.is_empty() {
                    let text = "No bookmarks yet. Press the star in the address bar to add one.";
                    let galley =
                        painter.layout(text.to_owned(), outfit(14.0, 400), pal.dim, inner_w);
                    painter.galley(Pos2::new(ix, y), galley, pal.dim);
                } else {
                    for (i, (name, url)) in bookmarks.iter().enumerate() {
                        let row =
                            Rect::from_min_size(Pos2::new(ix, y), Vec2::new(inner_w, row_h_list));
                        self.list_row(ui, &painter, rect, row, name, url, "", pal, commands);
                        if i + 1 < bookmarks.len() {
                            border(&painter, y + row_h_list);
                        }
                        y += row_h_list;
                    }
                }
            }
            Page::History => {
                if history.is_empty() {
                    let text = "No history yet. Pages you visit appear here.";
                    let galley =
                        painter.layout(text.to_owned(), outfit(14.0, 400), pal.dim, inner_w);
                    painter.galley(Pos2::new(ix, y), galley, pal.dim);
                } else {
                    for (i, (title, url, when)) in history.iter().enumerate() {
                        let row =
                            Rect::from_min_size(Pos2::new(ix, y), Vec2::new(inner_w, row_h_list));
                        self.list_row(ui, &painter, rect, row, title, url, when, pal, commands);
                        if i + 1 < history.len() {
                            border(&painter, y + row_h_list);
                        }
                        y += row_h_list;
                    }
                }
            }
            Page::Downloads => {
                if downloads.is_empty() {
                    let text = "No downloads yet. Files you save appear here.";
                    let galley =
                        painter.layout(text.to_owned(), outfit(14.0, 400), pal.dim, inner_w);
                    painter.galley(Pos2::new(ix, y), galley, pal.dim);
                } else {
                    for (i, record) in downloads.iter().enumerate() {
                        let row_h = 80.0;
                        let row = Rect::from_min_size(Pos2::new(ix, y), Vec2::new(inner_w, row_h));
                        let initial = record
                            .name
                            .chars()
                            .next()
                            .unwrap_or('F')
                            .to_uppercase()
                            .to_string();
                        draw_favicon(
                            &painter,
                            Pos2::new(row.left() + 4.0 + 9.0, row.center().y),
                            18.0,
                            &initial,
                            pal,
                        );
                        let tx = row.left() + 4.0 + 18.0 + 12.0;
                        let avail = (row.right() - 4.0 - tx).max(0.0);
                        let ty = y + 12.0 + lh(14.0) / 2.0;
                        let sy = ty + lh(14.0) / 2.0 + lh(12.0) / 2.0;
                        let py = sy + lh(12.0) / 2.0 + lh(12.0) / 2.0;
                        left_text(
                            &painter,
                            Pos2::new(tx, ty),
                            &fit_text(&painter, &record.name, outfit(14.0, 400), avail),
                            outfit(14.0, 400),
                            pal.text,
                        );
                        let meta = format!(
                            "{} · {} · {} bytes",
                            record.status, record.when, record.size
                        );
                        left_text(
                            &painter,
                            Pos2::new(tx, sy),
                            &fit_text(&painter, &meta, outfit(12.0, 400), avail),
                            outfit(12.0, 400),
                            pal.dim,
                        );
                        left_text(
                            &painter,
                            Pos2::new(tx, py),
                            &fit_text(&painter, &record.path, outfit(12.0, 400), avail),
                            outfit(12.0, 400),
                            pal.dim,
                        );
                        if i + 1 < downloads.len() {
                            border(&painter, y + row_h);
                        }
                        y += row_h;
                    }
                }
            }
            _ => {}
        }
    }

    fn draw_menu_pop(
        &self,
        ctx: &egui::Context,
        pal: &Palette,
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
        _top_h: f32,
    ) -> Option<Rect> {
        let items: [(&str, &str, Command); 9] = [
            ("New tab", "Alt+T", Command::NewTab),
            (
                "Close tab",
                "Alt+W",
                Command::CloseTab(self.active_tab_index()),
            ),
            ("Find in page", "Alt+F", Command::Find(String::new())),
            ("Switch light or dark", "", Command::ToggleTheme),
            ("Bookmarks", "", Command::OpenPage(Page::Bookmarks)),
            ("History", "", Command::OpenPage(Page::History)),
            ("Downloads", "", Command::OpenPage(Page::Downloads)),
            ("Settings", "", Command::OpenPage(Page::Settings)),
            ("About Fenovia", "", Command::OpenPage(Page::About)),
        ];
        let pop_w = 270.0f32;
        let pop_h = 8.0 + 9.0 * 34.0 + 8.0;
        let margin = 28.0f32;
        let content = ctx.content_rect();
        let px = content.max.x - 10.0 - pop_w;
        let py = content.min.y + 104.0;
        let mut result = None;
        egui::Area::new(Id::new("fenovia-menu"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(px - margin, py - 8.0))
            .constrain(false)
            .show(ctx, |ui| {
                let (area_rect, _) = ui.allocate_exact_size(
                    Vec2::new(pop_w + 2.0 * margin, pop_h + 16.0),
                    Sense::hover(),
                );
                let pop_rect = Rect::from_min_size(
                    Pos2::new(area_rect.left() + margin, area_rect.top() + 8.0),
                    Vec2::new(pop_w, pop_h),
                );
                glass_surface(ui.painter(), pop_rect, 20.0, pal.pop, pal);
                let mut y = pop_rect.top() + 8.0;
                for (label, shortcut, cmd) in items {
                    let row = Rect::from_min_size(
                        Pos2::new(pop_rect.left() + 8.0, y),
                        Vec2::new(pop_w - 16.0, 34.0),
                    );
                    let resp = ui.allocate_rect(row, Sense::click_and_drag());
                    if resp.hovered() {
                        rounded_fill(ui.painter(), row, 12.0, pal.raise);
                    }
                    left_text(
                        ui.painter(),
                        Pos2::new(row.left() + 10.0, row.center().y),
                        label,
                        outfit(14.0, 400),
                        pal.text,
                    );
                    if !shortcut.is_empty() {
                        let f = outfit(12.0, 400);
                        let w = measure(ui.painter(), shortcut, f.clone());
                        left_text(
                            ui.painter(),
                            Pos2::new(row.right() - 10.0 - w, row.center().y),
                            shortcut,
                            f,
                            pal.dim,
                        );
                    }
                    if resp.clicked() {
                        if label == "Find in page" {
                            chrome.find_open = true;
                        } else {
                            commands.push(cmd);
                        }
                        chrome.menu_open = false;
                    }
                    y += 34.0;
                }
                result = Some(pop_rect);
            });
        result
    }

    fn draw_shield_pop(
        &self,
        ctx: &egui::Context,
        pal: &Palette,
        _chrome: &mut Chrome,
        commands: &mut Vec<Command>,
        _top_h: f32,
    ) -> Option<Rect> {
        let flags = {
            let p = self.persisted.borrow();
            [p.shield_trackers, p.shield_cookies, p.shield_https]
        };
        let labels = [
            "Block trackers",
            "Block third-party cookies",
            "Upgrade to HTTPS",
        ];
        let pop_w = 270.0f32;
        let pop_h = 8.0 + 34.0 + 3.0 * 45.0 + 8.0;
        let margin = 28.0f32;
        let content = ctx.content_rect();
        let px = content.max.x - 10.0 - pop_w;
        let py = content.min.y + 104.0;
        let mut result = None;
        egui::Area::new(Id::new("fenovia-shield"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(px - margin, py - 8.0))
            .constrain(false)
            .show(ctx, |ui| {
                let (area_rect, _) = ui.allocate_exact_size(
                    Vec2::new(pop_w + 2.0 * margin, pop_h + 16.0),
                    Sense::hover(),
                );
                let pop_rect = Rect::from_min_size(
                    Pos2::new(area_rect.left() + margin, area_rect.top() + 8.0),
                    Vec2::new(pop_w, pop_h),
                );
                glass_surface(ui.painter(), pop_rect, 20.0, pal.pop, pal);
                let ix = pop_rect.left() + 8.0;
                let iw = pop_w - 16.0;
                left_text(
                    ui.painter(),
                    Pos2::new(ix + 10.0, pop_rect.top() + 8.0 + 17.0),
                    "Privacy shield",
                    outfit(15.0, 600),
                    pal.text,
                );
                let mut y = pop_rect.top() + 8.0 + 34.0;
                for (i, (label, on)) in labels.iter().zip(flags.iter()).enumerate() {
                    let row = Rect::from_min_size(Pos2::new(ix, y), Vec2::new(iw, 45.0));
                    left_text(
                        ui.painter(),
                        Pos2::new(ix + 4.0, row.center().y),
                        label,
                        outfit(14.0, 400),
                        pal.text,
                    );
                    let ccentre = Pos2::new(row.right() - 4.0 - 9.0, row.center().y);
                    paint_checkbox(ui.painter(), ccentre, *on, pal);
                    if ui.allocate_rect(row, Sense::click_and_drag()).clicked() {
                        let mut p = self.persisted.borrow_mut();
                        match i {
                            0 => p.shield_trackers = !p.shield_trackers,
                            1 => p.shield_cookies = !p.shield_cookies,
                            _ => p.shield_https = !p.shield_https,
                        }
                        drop(p);
                        commands.push(Command::ShieldChanged);
                    }
                    if i < 2 {
                        ui.painter().line_segment(
                            [
                                Pos2::new(ix, y + 45.0 - 0.5),
                                Pos2::new(ix + iw, y + 45.0 - 0.5),
                            ],
                            Stroke::new(1.0_f32, pal.line),
                        );
                    }
                    y += 45.0;
                }
                result = Some(pop_rect);
            });
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_find_pop(
        &self,
        ctx: &egui::Context,
        pal: &Palette,
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
        top_h: f32,
        page: Page,
        bookmarks: &[(String, String)],
        history: &[(String, String, String)],
    ) {
        let query = chrome.find_text.trim().to_lowercase();
        let hits = if query.is_empty() {
            String::new()
        } else {
            let mut hay = String::new();
            match page {
                Page::Bookmarks => {
                    for (n, u) in bookmarks {
                        hay.push_str(&format!("{n} {u} "));
                    }
                }
                Page::History => {
                    for (t, u, w) in history {
                        hay.push_str(&format!("{t} {u} {w} "));
                    }
                }
                Page::Settings => {
                    hay.push_str("Settings Appearance Dark Light Search engine DuckDuckGo Show bookmarks bar Below the address bar Restore tabs on start Reopen your last session");
                }
                Page::About => {
                    hay.push_str(
                        "About Fenovia Fenovia Browser Pages are rendered by the Servo engine",
                    );
                }
                Page::Downloads => {
                    let p = self.persisted.borrow();
                    hay.push_str("Downloads");
                    for d in &p.downloads {
                        hay.push_str(&format!(" {} {} {}", d.name, d.path, d.status));
                    }
                }
                Page::NewTab => {
                    hay.push_str("Fenovia Search the web");
                    for (n, u) in bookmarks {
                        hay.push_str(&format!(" {n} {u}"));
                    }
                }
                Page::Web => {}
            }
            let count = hay.to_lowercase().matches(&query).count();
            if count > 0 {
                format!("{count} found")
            } else {
                String::new()
            }
        };
        let hits_w = if hits.is_empty() {
            0.0
        } else {
            measure(
                &ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("fenovia-hits"))),
                &hits,
                outfit(14.0, 400),
            ) + 6.0
        };
        let pop_w = 12.0 + 170.0 + 6.0 + hits_w + 18.0 + 12.0;
        let pop_h = 34.0f32;
        let margin = 28.0f32;
        let content = ctx.content_rect();
        let px = content.max.x - 14.0 - pop_w;
        let py = content.min.y + top_h + 10.0;
        egui::Area::new(Id::new("fenovia-find"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(px - margin, py - 8.0))
            .constrain(false)
            .show(ctx, |ui| {
                let (area_rect, _) = ui.allocate_exact_size(
                    Vec2::new(pop_w + 2.0 * margin, pop_h + 16.0),
                    Sense::hover(),
                );
                let pop_rect = Rect::from_min_size(
                    Pos2::new(area_rect.left() + margin, area_rect.top() + 8.0),
                    Vec2::new(pop_w, pop_h),
                );
                glass_surface(ui.painter(), pop_rect, 20.0, pal.pop, pal);
                let input_rect = Rect::from_min_size(
                    Pos2::new(pop_rect.left() + 12.0, pop_rect.top() + 2.0),
                    Vec2::new(170.0, pop_h - 4.0),
                );
                let field = {
                    let edit = TextEdit::singleline(&mut chrome.find_text)
                        .id(Id::new("findinput"))
                        .hint_text("Find in page")
                        .vertical_align(Align::Center)
                        .font(outfit(14.0, 400))
                        .text_color(pal.text)
                        .frame(Frame::default());
                    ui.put(input_rect, edit)
                };
                if field.changed() && !chrome.find_text.is_empty() {
                    commands.push(Command::Find(chrome.find_text.clone()));
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    commands.push(Command::Find(chrome.find_text.clone()));
                }
                if !hits.is_empty() {
                    left_text(
                        ui.painter(),
                        Pos2::new(input_rect.right() + 6.0, pop_rect.center().y),
                        &hits,
                        outfit(14.0, 400),
                        pal.dim,
                    );
                }
                let close_rect = Rect::from_center_size(
                    Pos2::new(pop_rect.right() - 12.0 - 9.0, pop_rect.center().y),
                    Vec2::new(18.0, 18.0),
                );
                let resp = ui.allocate_rect(close_rect, Sense::click());
                draw_icon(
                    ui.painter(),
                    close_rect.center(),
                    18.0,
                    Icon::Close,
                    pal.text,
                );
                if resp.clicked() {
                    chrome.find_open = false;
                    chrome.find_text.clear();
                }
            });
    }
}

enum App {
    Initial { waker: Waker, start: String },
    Running(Rc<AppState>),
}

impl ApplicationHandler<WakerEvent> for App {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let App::Initial { waker, start } = self else {
            return;
        };
        let display_handle = event_loop
            .display_handle()
            .expect("Failed to get display handle");
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("Fenovia")
                    .with_inner_size(LogicalSize::new(1280.0, 800.0)),
            )
            .expect("Failed to create winit Window");
        let window_handle = window.window_handle().expect("Failed to get window handle");
        let inner_size = window.inner_size();

        let window_context = Rc::new(
            WindowRenderingContext::new(display_handle, window_handle, inner_size)
                .expect("Could not create RenderingContext for window."),
        );
        window_context
            .make_current()
            .expect("Could not make window context current");
        let offscreen = Rc::new(window_context.offscreen_context(inner_size));

        let egui = EguiGlow::new(event_loop, offscreen.glow_gl_api(), None, None, false);
        egui.egui_ctx.set_visuals(egui::Visuals::dark());
        egui.egui_ctx.set_fonts(theme::font_definitions());
        egui.egui_ctx.options_mut(|options| {
            options.zoom_with_keyboard = false;
        });

        let servo = ServoBuilder::default()
            .event_loop_waker(Box::new(waker.clone()))
            .build();
        servo.setup_logging();

        let user_content = Rc::new(UserContentManager::new(&servo));
        let state = Rc::new(AppState {
            window,
            servo,
            offscreen,
            egui: RefCell::new(egui),
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            chrome: RefCell::new(Chrome {
                toolbar_height: 128.0,
                restore_tabs: true,
                ..Default::default()
            }),
            persisted: RefCell::new(load_persisted()),
            modifiers: Cell::new(ModifiersState::empty()),
            cursor: Cell::new(PhysicalPosition::new(0.0, 0.0)),
            user_content,
            cookie_script: RefCell::new(None),
            blocked: Cell::new(0),
            closed: Cell::new(false),
        });
        state.apply_shield();

        if start.is_empty() {
            // Restore the previous session when launched bare.
            let (session, session_active) = {
                let persisted = state.persisted.borrow();
                (persisted.session.clone(), persisted.session_active)
            };
            if session.is_empty() {
                state.new_tab(Page::NewTab, None);
            } else {
                for entry in &session {
                    match Page::from_address(entry) {
                        Some(page) => state.new_tab(page, None),
                        None => state.new_tab(Page::Web, Url::parse(entry).ok()),
                    }
                }
                state.active.set(session_active.min(session.len() - 1));
                state.chrome.borrow_mut().location_dirty = false;
                state.sync_chrome_location();
            }
        } else if start == "fenovia://newtab" {
            state.new_tab(Page::NewTab, None);
        } else {
            let address = normalize_address(start);
            if is_download_url(&address) {
                state.new_tab(Page::Downloads, None);
                state.start_download(&address);
            } else {
                match Page::from_address(&address) {
                    Some(page) => state.new_tab(page, None),
                    None => state.new_tab(Page::Web, Url::parse(&address).ok()),
                }
            }
        }
        *self = App::Running(state);
    }

    fn user_event(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop, _event: WakerEvent) {
        if let App::Running(state) = self {
            state.servo.spin_event_loop();
            state.window.request_redraw();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &winit::event_loop::ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        let App::Running(state) = self else { return };
        if state.closed.get() {
            event_loop.exit();
            return;
        }
        state.servo.spin_event_loop();

        if let WindowEvent::Resized(new_size) = event {
            state.offscreen.parent_context().resize(new_size);
            state.window.request_redraw();
        }
        if event == WindowEvent::RedrawRequested {
            state.paint_frame();
            return;
        }
        if event == WindowEvent::CloseRequested {
            event_loop.exit();
            return;
        }

        let toolbar_height = state.chrome.borrow().toolbar_height;
        let scale = state.window.scale_factor() as f32;
        let cursor = state.cursor.get();
        let over_chrome = (cursor.y as f32 / scale) < toolbar_height
            || state.chrome.borrow().menu_open
            || state.chrome.borrow().shield_open
            || state.chrome.borrow().find_open;
        let location_focused = state.chrome.borrow().location_focused;

        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                state.cursor.set(*position);
                // egui always sees moves (hover states); page sees them below chrome.
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
                if !over_chrome {
                    state.send_mouse_move(*position, toolbar_height, scale);
                }
                state.window.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => {
                state.with_active_webview(|webview| {
                    webview.notify_input_event(InputEvent::MouseLeftViewport(
                        MouseLeftViewportEvent::default(),
                    ))
                });
            }
            WindowEvent::MouseInput {
                state: element_state,
                button,
                ..
            } => {
                if over_chrome {
                    let response = state
                        .egui
                        .borrow_mut()
                        .on_window_event(&state.window, &event);
                    if response.repaint {
                        state.window.request_redraw();
                    }
                } else {
                    let mouse_button = match button {
                        MouseButton::Left => ServoMouseButton::Primary,
                        MouseButton::Right => ServoMouseButton::Secondary,
                        MouseButton::Middle => ServoMouseButton::Auxiliary,
                        MouseButton::Back => ServoMouseButton::Back,
                        MouseButton::Forward => ServoMouseButton::Forward,
                        MouseButton::Other(value) => ServoMouseButton::Other(*value),
                    };
                    let action = match element_state {
                        ElementState::Pressed => MouseButtonAction::Down,
                        ElementState::Released => MouseButtonAction::Up,
                    };
                    let point: DevicePoint =
                        Point2D::new(cursor.x as f32, cursor.y as f32 - toolbar_height * scale);
                    state.with_active_webview(|webview| {
                        webview.set_focused(true);
                        webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                            action,
                            mouse_button,
                            point.into(),
                        )))
                    });
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if over_chrome {
                    let _ = state
                        .egui
                        .borrow_mut()
                        .on_window_event(&state.window, &event);
                } else if state
                    .tabs
                    .borrow()
                    .get(state.active_tab_index())
                    .map(|t| t.page)
                    != Some(Page::Web)
                {
                    let dy = match delta {
                        MouseScrollDelta::LineDelta(_, dy) => *dy * 76.0,
                        MouseScrollDelta::PixelDelta(d) => d.y as f32,
                    };
                    let mut c = state.chrome.borrow_mut();
                    c.page_scroll = (c.page_scroll - dy).max(0.0);
                    drop(c);
                } else {
                    let (delta_x, delta_y, mode) = match delta {
                        MouseScrollDelta::LineDelta(dx, dy) => {
                            ((dx * 76.0) as f64, (dy * 76.0) as f64, WheelMode::DeltaLine)
                        }
                        MouseScrollDelta::PixelDelta(delta) => {
                            (delta.x, delta.y, WheelMode::DeltaPixel)
                        }
                    };
                    let point: DevicePoint =
                        Point2D::new(cursor.x as f32, cursor.y as f32 - toolbar_height * scale);
                    state.with_active_webview(|webview| {
                        webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                            WheelDelta {
                                x: delta_x,
                                y: delta_y,
                                z: 0.0,
                                mode,
                            },
                            point.into(),
                            Modifiers::default(),
                        )))
                    });
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers.set(modifiers.state());
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
            }
            WindowEvent::KeyboardInput {
                event: key_event, ..
            } => {
                // Browser shortcuts first.
                let mods = state.modifiers.get();
                if key_event.state == ElementState::Pressed {
                    use winit::keyboard::{Key as WKey, NamedKey};
                    let handled = match &key_event.logical_key {
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "t" => {
                            state.apply(Command::NewTab);
                            true
                        }
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "w" => {
                            state.apply(Command::CloseTab(state.active_tab_index()));
                            true
                        }
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "f" => {
                            state.chrome.borrow_mut().find_open = true;
                            true
                        }
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "l" => {
                            state.chrome.borrow_mut().location_focused = true;
                            true
                        }
                        WKey::Named(NamedKey::ArrowLeft) if mods.alt_key() => {
                            state.apply(Command::Back);
                            true
                        }
                        WKey::Named(NamedKey::ArrowRight) if mods.alt_key() => {
                            state.apply(Command::Forward);
                            true
                        }
                        WKey::Character(c) if mods.control_key() && c.as_str() == "r" => {
                            state.apply(Command::Reload);
                            true
                        }
                        WKey::Character(c)
                            if mods.control_key() && (c.as_str() == "=" || c.as_str() == "+") =>
                        {
                            state.apply(Command::Zoom(1.1));
                            true
                        }
                        WKey::Character(c) if mods.control_key() && c.as_str() == "-" => {
                            state.apply(Command::Zoom(0.9));
                            true
                        }
                        WKey::Named(NamedKey::Escape) => {
                            let mut chrome = state.chrome.borrow_mut();
                            chrome.menu_open = false;
                            chrome.shield_open = false;
                            chrome.find_open = false;
                            true
                        }
                        _ => false,
                    };
                    if handled {
                        state.window.request_redraw();
                        return;
                    }
                }
                let active_page = state
                    .tabs
                    .borrow()
                    .get(state.active_tab_index())
                    .map(|t| t.page)
                    .unwrap_or(Page::NewTab);
                if location_focused || active_page != Page::Web {
                    let response = state
                        .egui
                        .borrow_mut()
                        .on_window_event(&state.window, &event);
                    if response.repaint {
                        state.window.request_redraw();
                    }
                } else {
                    let keyboard_event =
                        keyutils::keyboard_event_from_winit(key_event, state.modifiers.get());
                    state.with_active_webview(|webview| {
                        webview.notify_input_event(InputEvent::Keyboard(keyboard_event))
                    });
                }
            }
            _ => {
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
            }
        }
        state.window.request_redraw();
    }
}

impl AppState {
    fn send_mouse_move(&self, position: PhysicalPosition<f64>, toolbar_height: f32, scale: f32) {
        let point: DevicePoint = Point2D::new(
            position.x as f32,
            position.y as f32 - toolbar_height * scale,
        );
        self.with_active_webview(|webview| {
            webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(point.into())))
        });
    }

    fn paint_frame(&self) {
        self.offscreen
            .make_current()
            .expect("offscreen context current");
        let mut commands = Vec::new();
        {
            let mut egui = self.egui.borrow_mut();
            egui.run(&self.window, |ui| {
                commands = self.draw(ui);
            });
        }
        for command in commands {
            self.apply(command);
        }
        self.offscreen
            .make_current()
            .expect("offscreen context current");
        self.offscreen.parent_context().prepare_for_rendering();
        self.egui.borrow_mut().paint(&self.window);
        self.offscreen.parent_context().present();
    }
}

#[derive(Clone)]
struct Waker(winit::event_loop::EventLoopProxy<WakerEvent>);
#[derive(Debug)]
struct WakerEvent;

impl Waker {
    fn new(event_loop: &EventLoop<WakerEvent>) -> Self {
        Self(event_loop.create_proxy())
    }
}

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(Self(self.0.clone()))
    }

    fn wake(&self) {
        let _ = self.0.send_event(WakerEvent);
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("Failed to install crypto provider");
    let start = std::env::args().nth(1).unwrap_or_default();
    let event_loop = EventLoop::with_user_event()
        .build()
        .expect("Failed to create EventLoop");
    let mut app = App::Initial {
        waker: Waker::new(&event_loop),
        start,
    };
    Ok(event_loop.run_app(&mut app)?)
}
