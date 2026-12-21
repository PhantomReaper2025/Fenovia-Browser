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

mod keyutils;

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use egui::{
    Align, Button, Color32, CornerRadius, FontId, Frame, Id, Key, LayerId, Layout, Margin,
    Order, PaintCallback, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit,
    Vec2,
};
use egui_glow::{CallbackFn, EguiGlow};
use euclid::{Point2D, Scale, Size2D};
use serde::{Deserialize, Serialize};
use servo::{
    DeviceIndependentPixel, DevicePixel, DevicePoint, EventLoopWaker, InputEvent, Modifiers,
    MouseButton as ServoMouseButton, MouseButtonAction, MouseButtonEvent,
    JSValue, LoadStatus, MouseLeftViewportEvent, MouseMoveEvent, OffscreenRenderingContext,
    RenderingContext, Servo, ServoBuilder, UserContentManager, UserScript, WebResourceLoad,
    WebResourceResponse, WebView, WebViewBuilder, WheelDelta, WheelEvent, WheelMode,
    WindowRenderingContext,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::EventLoop;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::Window;

// Phantom's liquid-glass palette (ui/index.html).
const INK: Color32 = Color32::from_rgb(4, 5, 11);
const GLASS: Color32 = Color32::from_rgba_premultiplied(14, 17, 36, 200);
const RAISE: Color32 = Color32::from_rgba_premultiplied(120, 140, 255, 31);
const LINE: Color32 = Color32::from_rgba_premultiplied(160, 180, 255, 41);
const TEXT: Color32 = Color32::from_rgb(238, 241, 255);
const DIM: Color32 = Color32::from_rgb(154, 163, 204);
const ICE: Color32 = Color32::from_rgb(66, 220, 255);
const DAWN: Color32 = Color32::from_rgb(255, 106, 213);
const VIO: Color32 = Color32::from_rgb(122, 92, 255);
const LIGHT_INK: Color32 = Color32::from_rgb(238, 240, 255);
const LIGHT_TEXT: Color32 = Color32::from_rgb(20, 22, 58);
const LIGHT_DIM: Color32 = Color32::from_rgb(85, 91, 136);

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

#[derive(Default)]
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
        self.chrome.borrow_mut().location_dirty = false;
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
            },
            Command::ActivateTab(index) => {
                self.active.set(index);
                self.chrome.borrow_mut().location_dirty = false;
                self.sync_chrome_location();
                self.window.request_redraw();
            },
            Command::Back => { self.with_active_webview(|w| w.go_back(1)); },
            Command::Forward => { self.with_active_webview(|w| w.go_forward(1)); },
            Command::Reload => {
                let index = self.active_tab_index();
                let page = self.tabs.borrow().get(index).map(|t| t.page);
                if page == Some(Page::Web) {
                    self.with_active_webview(|w| w.reload());
                } else {
                    self.window.request_redraw();
                }
            },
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
            },
            Command::OpenPage(page) => self.navigate_active(page.address()),
            Command::WindowMinimize => self.window.set_minimized(true),
            Command::WindowMaximize => {
                self.window.set_maximized(!self.window.is_maximized())
            },
            Command::WindowClose => {
                self.closed.set(true);
            },
            Command::ToggleTheme => {
                let mut persisted = self.persisted.borrow_mut();
                persisted.light_theme = !persisted.light_theme;
                save_persisted(&persisted);
                self.window.request_redraw();
            },
            Command::ToggleBookmarksBar => {
                let mut persisted = self.persisted.borrow_mut();
                persisted.show_bookmarks_bar = !persisted.show_bookmarks_bar;
                save_persisted(&persisted);
                self.window.request_redraw();
            },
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
            },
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
            },
            Command::Zoom(factor) => {
                let index = self.active_tab_index();
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(index) {
                    tab.zoom = (tab.zoom * factor).clamp(0.3, 3.0);
                    let zoom = tab.zoom;
                    tab.webview.evaluate_javascript(
                        format!("document.body.style.zoom = {zoom}"),
                        |_| {},
                    );
                }
                self.window.request_redraw();
            },
            Command::ShieldChanged => {
                save_persisted(&self.persisted.borrow());
                self.apply_shield();
                self.window.request_redraw();
            },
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
                let mut file = std::fs::File::create(&path)
                    .map_err(|e| ureq::Error::Io(e))?;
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
                    },
                    Err(error) => {
                        record.status = format!("failed: {error}");
                    },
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
        ".zip", ".tar.gz", ".tgz", ".gz", ".xz", ".7z", ".rar", ".pdf", ".dmg", ".exe",
        ".msi", ".deb", ".rpm", ".iso", ".img", ".apk", ".mp4", ".mp3", ".mov", ".epub",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

const TRACKER_HOSTS: &[&str] = &[
    "google-analytics.com", "googletagmanager.com", "doubleclick.net",
    "googlesyndication.com", "googleadservices.com", "facebook.net",
    "connect.facebook.net", "analytics.twitter.com", "ads-twitter.com",
    "hotjar.com", "clarity.ms", "mixpanel.com", "segment.io", "segment.com",
    "amplitude.com", "fullstory.com", "mouseflow.com", "crazyegg.com",
    "optimizely.com", "quantserve.com", "scorecardresearch.com",
    "adnxs.com", "criteo.com", "taboola.com", "outbrain.com",
    "amazon-adsystem.com", "adsrvr.org", "pubmatic.com", "rubiconproject.com",
    "openx.net", "smartadserver.com", "teads.tv", "yieldmo.com",
    "matomo.cloud", "plausible.io", "newrelic.com", "nr-data.net",
    "sentry.io", "bugsnag.com", "logrocket.com", "heap.io", "kissmetrics.com",
];

fn is_tracker_host(host: &str) -> bool {
    TRACKER_HOSTS
        .iter()
        .any(|tracker| host == *tracker || host.ends_with(&format!(".{tracker}")))
}



fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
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

struct Palette {
    ink: Color32,
    glass: Color32,
    text: Color32,
    dim: Color32,
}

fn palette(light: bool) -> Palette {
    if light {
        Palette {
            ink: LIGHT_INK,
            glass: Color32::from_rgba_premultiplied(255, 255, 255, 200),
            text: LIGHT_TEXT,
            dim: LIGHT_DIM,
        }
    } else {
        Palette {
            ink: INK,
            glass: GLASS,
            text: TEXT,
            dim: DIM,
        }
    }
}

/// The gradient F mark, drawn with painter strokes.
fn gradient_color(t: f32) -> Color32 {
    // Phantom's logo gradient: #7a5cff -> #22d3ff -> #ff6ad5.
    let stops = [(122.0, 92.0, 255.0), (34.0, 211.0, 255.0), (255.0, 106.0, 213.0)];
    let (a, b, f) = if t < 0.5 {
        (stops[0], stops[1], t * 2.0)
    } else {
        (stops[1], stops[2], (t - 0.5) * 2.0)
    };
    Color32::from_rgb(
        (a.0 + (b.0 - a.0) * f) as u8,
        (a.1 + (b.1 - a.1) * f) as u8,
        (a.2 + (b.2 - a.2) * f) as u8,
    )
}

fn draw_logo(painter: &egui::Painter, rect: Rect) {
    // His exact paths, sampled smooth with the gradient along them.
    let s = rect.width() / 64.0;
    let p = |x: f32, y: f32| Pos2::new(rect.min.x + x * s, rect.min.y + y * s);
    let cubic = |a: (f32, f32), b: (f32, f32), c: (f32, f32), d: (f32, f32)| {
        (0..=24)
            .map(|i| {
                let t = i as f32 / 24.0;
                let u = 1.0 - t;
                p(
                    u * u * u * a.0 + 3.0 * u * u * t * b.0 + 3.0 * u * t * t * c.0 + t * t * t * d.0,
                    u * u * u * a.1 + 3.0 * u * u * t * b.1 + 3.0 * u * t * t * c.1 + t * t * t * d.1,
                )
            })
            .collect::<Vec<_>>()
    };
    let mut main = vec![p(19.0, 55.0), p(19.0, 25.0)];
    main.extend(cubic((19.0, 25.0), (19.0, 13.0), (28.0, 8.0), (37.0, 11.0)));
    main.extend(cubic((37.0, 11.0), (45.0, 14.0), (50.0, 12.0), (55.0, 8.0)));
    let bar = cubic((19.0, 36.0), (27.0, 30.0), (33.0, 40.0), (43.0, 33.0));
    let draw_path = |points: &[Pos2], width: f32, glow: bool, t0: f32, t1: f32| {
        for (i, pair) in points.windows(2).enumerate() {
            let t = t0 + (t1 - t0) * (i as f32 / points.len() as f32);
            let color = gradient_color(t);
            let color = if glow {
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36)
            } else {
                color
            };
            painter.line_segment([pair[0], pair[1]], Stroke::new(width, color));
            painter.circle_filled(pair[0], width / 2.0, color);
        }
        if let Some(last) = points.last() {
            painter.circle_filled(*last, width / 2.0, gradient_color(t1));
        }
    };
    draw_path(&main, 17.0 * s, true, 0.0, 1.0);
    draw_path(&bar, 16.0 * s, true, 0.3, 0.72);
    draw_path(&main, 11.0 * s, false, 0.0, 1.0);
    draw_path(&bar, 10.0 * s, false, 0.3, 0.72);
    painter.circle_filled(p(52.0, 29.0), 7.0 * s, Color32::from_rgba_unmultiplied(255, 106, 213, 36));
    painter.circle_filled(p(52.0, 29.0), 4.5 * s, gradient_color(0.85));
}

/// Liquid background: his WebGL fields — deep blue right, violet top,
/// teal below, a cyan rim down the left.
fn draw_liquid(painter: &egui::Painter, rect: Rect, light: bool) {
    let painter = &painter.with_clip_rect(rect);
    let pal = palette(light);
    painter.rect_filled(rect, CornerRadius::ZERO, pal.ink);
    let fields: [(f32, f32, f32, (u8, u8, u8), u8); 6] = [
        (0.98, 0.42, 0.58, (24, 46, 196), 128),
        (0.74, 0.10, 0.52, (62, 28, 168), 118),
        (0.52, 1.08, 0.58, (0, 92, 124), 112),
        (0.98, 1.08, 0.42, (96, 26, 150), 92),
        (0.16, 0.98, 0.42, (0, 70, 108), 84),
        (0.42, 0.52, 0.48, (24, 34, 132), 64),
    ];
    for (fx, fy, fr, (r, g, b), peak) in fields {
        let center = Pos2::new(
            rect.min.x + rect.width() * fx,
            rect.min.y + rect.height() * fy,
        );
        let radius = rect.width().max(rect.height()) * fr;
        for i in (1..=48).rev() {
            let f = i as f32 / 48.0;
            let alpha = (peak as f32 * (1.0 - f) * (1.0 - f)) as u8;
            painter.circle_filled(
                center,
                radius * f,
                Color32::from_rgba_unmultiplied(r, g, b, alpha),
            );
        }
    }
    // Cyan rim streak, left side.
    let rim: Vec<Pos2> = (0..=32)
        .map(|i| {
            let t = i as f32 / 32.0;
            Pos2::new(
                rect.min.x + rect.width() * (0.10 + 0.10 * (t * 2.6).sin()),
                rect.min.y + rect.height() * t,
            )
        })
        .collect();
    for point in &rim {
        painter.circle_filled(
            *point,
            34.0,
            Color32::from_rgba_unmultiplied(40, 170, 230, 6),
        );
        painter.circle_filled(
            *point,
            10.0,
            Color32::from_rgba_unmultiplied(70, 195, 245, 10),
        );
    }
}


#[derive(Clone, Copy, PartialEq)]
enum Icon {
    Back,
    Forward,
    Reload,
    Home,
    History,
    Downloads,
    Shield,
    Search,
    Star,
    Menu,
}

fn draw_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    // Phantom's icon paths, 24-unit grid scaled into the button.
    let scale = 18.0 / 24.0;
    let origin = Pos2::new(rect.center().x - 9.0, rect.center().y - 9.0);
    let p = |x: f32, y: f32| Pos2::new(origin.x + x * scale, origin.y + y * scale);
    let stroke = Stroke::new(1.7_f32 * scale, color);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            stroke,
        ));
    };
    match icon {
        Icon::Back => {
            line(&[(19.0, 12.0), (5.0, 12.0)]);
            line(&[(11.0, 6.0), (5.0, 12.0), (11.0, 18.0)]);
        },
        Icon::Forward => {
            line(&[(5.0, 12.0), (19.0, 12.0)]);
            line(&[(13.0, 6.0), (19.0, 12.0), (13.0, 18.0)]);
        },
        Icon::Reload => {
            let points: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let a = -0.9 + (i as f32 / 24.0) * std::f32::consts::TAU * 0.86;
                    p(12.0 + 8.0 * a.cos(), 12.0 + 8.0 * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            line(&[(20.0, 4.0), (20.0, 11.0), (13.0, 11.0)]);
        },
        Icon::Home => {
            line(&[
                (4.0, 11.0),
                (12.0, 4.0),
                (20.0, 11.0),
                (20.0, 20.0),
                (15.0, 20.0),
                (15.0, 14.0),
                (9.0, 14.0),
                (9.0, 20.0),
                (4.0, 20.0),
                (4.0, 11.0),
            ]);
        },
        Icon::History => {
            painter.circle_stroke(p(12.0, 12.0), 8.0 * scale, stroke);
            line(&[(12.0, 8.0), (12.0, 12.0), (15.0, 14.0)]);
        },
        Icon::Downloads => {
            line(&[(12.0, 4.0), (12.0, 15.0)]);
            line(&[(7.0, 10.0), (12.0, 15.0), (17.0, 10.0)]);
            line(&[(5.0, 20.0), (19.0, 20.0)]);
        },
        Icon::Shield => {
            line(&[
                (12.0, 3.0),
                (5.0, 6.0),
                (5.0, 12.0),
                (7.0, 17.0),
                (12.0, 21.0),
                (17.0, 17.0),
                (19.0, 12.0),
                (19.0, 6.0),
                (12.0, 3.0),
            ]);
        },
        Icon::Search => {
            painter.circle_stroke(p(11.0, 11.0), 7.0 * scale, stroke);
            line(&[(20.0, 20.0), (16.0, 16.0)]);
        },
        Icon::Star => {
            line(&[
                (12.0, 4.0),
                (14.4, 9.0),
                (20.0, 9.7),
                (16.0, 13.6),
                (17.0, 19.0),
                (12.0, 16.3),
                (7.0, 19.0),
                (8.0, 13.6),
                (4.0, 9.7),
                (9.6, 9.0),
                (12.0, 4.0),
            ]);
        },
        Icon::Menu => {
            for x in [5.0, 12.0, 19.0] {
                painter.circle_filled(p(x, 12.0), 1.6 * scale, color);
            }
        },
    }
}

fn icon_button_drawn(ui: &mut egui::Ui, icon: Icon, pal: &Palette, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(34.0, 34.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() && enabled {
            ui.painter().circle_filled(rect.center(), 16.0, RAISE);
        }
        let color = if enabled { pal.text } else { pal.dim };
        draw_icon(ui.painter(), rect, icon, color);
    }
    response
}

fn icon_button(ui: &mut egui::Ui, glyph: &str, pal: &Palette, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        Button::new(RichText::new(glyph).size(16.0).color(pal.text))
            .frame(false)
            .min_size(Vec2::new(34.0, 34.0)),
    )
}

impl AppState {
    /// Draw chrome + content for one frame; returns commands to apply.
    fn draw(&self, ui: &mut egui::Ui) -> Vec<Command> {
        let ctx = &ui.ctx().clone();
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
            visuals.widgets.inactive.bg_fill =
                Color32::from_rgba_unmultiplied(10, 12, 28, 160);
            visuals.widgets.inactive.corner_radius = CornerRadius::same(18);
            visuals.widgets.hovered.bg_fill = RAISE;
            visuals.widgets.hovered.corner_radius = CornerRadius::same(18);
            visuals.widgets.active.bg_fill = RAISE;
            visuals.widgets.active.corner_radius = CornerRadius::same(18);
            visuals.selection.bg_fill = VIO;
            ctx.set_visuals(visuals);
        }
        let show_marks = self.persisted.borrow().show_bookmarks_bar;
        let active_index = self.active_tab_index();

        // Snapshot tab/bookmark data so no RefCell borrow spans the UI.
        let tab_infos: Vec<(String, Page, bool, bool, bool)> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| {
                (
                    t.title.clone(),
                    t.page,
                    t.webview.can_go_back(),
                    t.webview.can_go_forward(),
                    t.page == Page::Web
                        && t.webview.load_status() != LoadStatus::Complete,
                )
            })
            .collect();
        let active_page = tab_infos
            .get(active_index)
            .map(|(_, p, _, _, _)| *p)
            .unwrap_or(Page::NewTab);
        let (can_back, can_forward, loading) = tab_infos
            .get(active_index)
            .map(|(_, _, b, f, l)| (*b, *f, *l))
            .unwrap_or((false, false, false));
        let bookmarks = self.persisted.borrow().bookmarks.clone();
        let history = self.persisted.borrow().history.clone();
        let current_url = self
            .tabs
            .borrow()
            .get(active_index)
            .map(|t| t.url.clone())
            .unwrap_or_default();
        let bookmarked = bookmarks.iter().any(|(_, u)| *u == current_url);

        let mut chrome = self.chrome.borrow_mut();

        // ---- Tab strip ----
        let strip = Panel::top("tabstrip")
            .frame(
                Frame::default()
                    .fill(Color32::from_rgb(7, 8, 18))
                    .inner_margin(Margin::symmetric(12, 6)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    let (logo_rect, _) =
                        ui.allocate_exact_size(Vec2::new(30.0, 30.0), Sense::hover());
                    draw_logo(ui.painter(), logo_rect);
                    ui.add_space(6.0);
                    for (index, (title, _, _, _, tab_loading)) in tab_infos.iter().enumerate() {
                        let selected = index == active_index;
                        let fill = if selected { pal.glass } else { Color32::TRANSPARENT };
                        let frame = Frame::default()
                            .fill(fill)
                            .stroke(if selected {
                                Stroke::new(1.0_f32, LINE)
                            } else {
                                Stroke::NONE
                            })
                            .corner_radius(CornerRadius {
                                nw: 18,
                                ne: 18,
                                sw: 0,
                                se: 0,
                            })
                            .inner_margin(Margin::symmetric(12, 8));
                        frame.show(ui, |ui| {
                            ui.set_width(200.0);
                            ui.horizontal(|ui| {
                                let initial = title
                                    .chars()
                                    .next()
                                    .unwrap_or('F')
                                    .to_uppercase()
                                    .to_string();
                                let (fav_rect, _) = ui
                                    .allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
                                ui.painter().circle_filled(fav_rect.center(), 9.0, ICE);
                                ui.painter().text(
                                    fav_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    initial,
                                    FontId::proportional(10.0),
                                    Color32::from_rgb(6, 8, 20),
                                );
                                if *tab_loading {
                                    ui.spinner();
                                }
                                let label = ui.add(
                                    Button::new(
                                        RichText::new(truncate(title, 22)).color(if selected {
                                            pal.text
                                        } else {
                                            pal.dim
                                        }),
                                    )
                                    .frame(false),
                                );
                                if label.clicked() {
                                    commands.push(Command::ActivateTab(index));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .add(
                                            Button::new(RichText::new("×").color(pal.dim))
                                                .frame(false),
                                        )
                                        .clicked()
                                    {
                                        commands.push(Command::CloseTab(index));
                                    }
                                });
                            });
                        });
                    }
                    if icon_button(ui, "+", &pal, true).clicked() {
                        commands.push(Command::NewTab);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(ui, "×", &pal, true).clicked() {
                            commands.push(Command::WindowClose);
                        }
                        if icon_button(ui, "▢", &pal, true).clicked() {
                            commands.push(Command::WindowMaximize);
                        }
                        if icon_button(ui, "–", &pal, true).clicked() {
                            commands.push(Command::WindowMinimize);
                        }
                    });
                });
            });

        // ---- Toolbar ----
        let toolbar = Panel::top("toolbar")
            .frame(
                Frame::default()
                    .fill(Color32::from_rgb(13, 15, 34))
                    .inner_margin(Margin::symmetric(12, 9)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    if icon_button_drawn(ui, Icon::Back, &pal, can_back).clicked() {
                        commands.push(Command::Back);
                    }
                    if icon_button_drawn(ui, Icon::Forward, &pal, can_forward).clicked() {
                        commands.push(Command::Forward);
                    }
                    if icon_button_drawn(ui, Icon::Reload, &pal, true).clicked() {
                        commands.push(Command::Reload);
                    }
                    if icon_button_drawn(ui, Icon::Home, &pal, true).clicked() {
                        commands.push(Command::Home);
                    }
                    ui.add_space(6.0);
                    let star_color = if bookmarked { DAWN } else { pal.text };
                    let address_width = (ui.available_width() - 186.0).max(160.0);
                    let omni = Frame::default()
                        .fill(Color32::from_rgba_unmultiplied(0, 0, 0, 71))
                        .stroke(Stroke::new(1.0_f32, LINE))
                        .corner_radius(CornerRadius::same(19))
                        .inner_margin(Margin::symmetric(15, 0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (search_rect, _) = ui.allocate_exact_size(
                                    Vec2::new(18.0, 38.0),
                                    Sense::hover(),
                                );
                                draw_icon(ui.painter(), search_rect, Icon::Search, pal.text);
                                ui.add_space(9.0);
                                let field = ui.add_sized(
                                    Vec2::new(address_width - 90.0, 38.0),
                                    TextEdit::singleline(&mut chrome.location)
                                        .id(Id::new("location"))
                                        .hint_text("Search or enter address")
                                        .frame(Frame::default())
                                        .margin(Margin::symmetric(0, 10)),
                                );
                                let (star_rect, star_response) = ui.allocate_exact_size(
                                    Vec2::new(34.0, 38.0),
                                    Sense::click(),
                                );
                                draw_icon(ui.painter(), star_rect, Icon::Star, star_color);
                                (field, star_response)
                            })
                            .inner
                        })
                        .inner;
                    let (field, star_response) = omni;
                    chrome.location_focused = field.has_focus();
                    if field.changed() {
                        chrome.location_dirty = true;
                    }
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        commands.push(Command::Navigate(chrome.location.clone()));
                    }
                    if star_response.clicked() {
                        commands.push(Command::ToggleBookmark);
                    }
                    ui.add_space(6.0);
                    if icon_button_drawn(ui, Icon::History, &pal, true).clicked() {
                        commands.push(Command::OpenPage(Page::History));
                    }
                    if icon_button_drawn(ui, Icon::Downloads, &pal, true).clicked() {
                        commands.push(Command::OpenPage(Page::Downloads));
                    }
                    if icon_button_drawn(ui, Icon::Shield, &pal, true).clicked() {
                        chrome.shield_open = !chrome.shield_open;
                        chrome.menu_open = false;
                    }
                    if icon_button_drawn(ui, Icon::Menu, &pal, true).clicked() {
                        chrome.menu_open = !chrome.menu_open;
                        chrome.shield_open = false;
                    }
                });
            });

        // ---- Bookmarks bar ----
        let mut marks_bottom = toolbar.response.rect.max.y;
        if show_marks {
            let marks = Panel::top("marks")
                .frame(
                    Frame::default()
                        .fill(Color32::from_rgb(13, 15, 34))
                        .stroke(Stroke::new(1.0_f32, LINE))
                        .inner_margin(Margin::symmetric(12, 4)),
                )
                .show_inside(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (name, url) in &bookmarks {
                            if ui
                                .add(
                                    Button::new(RichText::new(name).size(13.0).color(pal.dim))
                                        .frame(false),
                                )
                                .clicked()
                            {
                                commands.push(Command::Navigate(url.clone()));
                            }
                        }
                    });
                });
            marks_bottom = marks.response.rect.max.y;
        }
        chrome.toolbar_height = marks_bottom.max(strip.response.rect.max.y);
        if loading {
            let bar = Panel::top("loading")
                .frame(Frame::default().fill(pal.ink).inner_margin(Margin::ZERO))
                .show_inside(ui, |ui| {
                    ui.add(egui::ProgressBar::new(0.6).desired_height(2.0).animate(true));
                });
            chrome.toolbar_height = bar.response.rect.max.y;
        }

        // ---- Popups (right panels: the webview blit covers floating areas) ----
        if chrome.menu_open {
            self.draw_menu(ui, &pal, &mut commands);
        }
        if chrome.shield_open {
            self.draw_shield(ui, &pal, &mut commands);
        }
        if chrome.find_open {
            self.draw_find(ui, &pal, &mut chrome, &mut commands);
        }

        // ---- Content ----
        let content_rect = ui.available_rect_before_wrap();
        if active_page == Page::Web {
            self.paint_webview(ctx, content_rect);
        } else {
            self.draw_internal_page(
                ui,
                content_rect,
                active_page,
                &pal,
                light,
                &bookmarks,
                &history,
                &mut chrome,
                &mut commands,
            );
        }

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
                    tab.webview.resize(PhysicalSize::new(
                        size.width as u32,
                        size.height as u32,
                    ));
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

    #[allow(clippy::too_many_arguments)]
    fn draw_internal_page(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        page: Page,
        pal: &Palette,
        light: bool,
        bookmarks: &[(String, String)],
        history: &[(String, String, String)],
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
    ) {
        draw_liquid(&ui.ctx().layer_painter(LayerId::background()), rect, light);
        egui::CentralPanel::default()
            .frame(Frame::default().fill(Color32::TRANSPARENT))
            .show_inside(ui, |ui| {
                if page == Page::NewTab {
                    ui.vertical_centered(|ui| {
                        ui.add_space((rect.height() * 0.16).max(24.0));
                        let (logo_rect, _) =
                            ui.allocate_exact_size(Vec2::new(104.0, 104.0), Sense::hover());
                        draw_logo(ui.painter(), logo_rect);
                        ui.label(
                            RichText::new("Fenovia")
                                .size(62.0)
                                .strong()
                                .color(pal.text),
                        );
                        ui.label(RichText::new(date_line()).size(14.0).color(pal.dim));
                        ui.add_space(22.0);
                        let search_width = 580.0_f32.min(rect.width() - 40.0);
                        let search = ui.horizontal(|ui| {
                            ui.add_space(((rect.width() - search_width) / 2.0).max(0.0));
                        Frame::default()
                            .fill(Color32::from_rgba_unmultiplied(14, 17, 36, 140))
                            .stroke(Stroke::new(1.0_f32, LINE))
                            .corner_radius(CornerRadius::same(29))
                            .inner_margin(Margin::symmetric(22, 0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (icon_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(18.0, 58.0),
                                        Sense::hover(),
                                    );
                                    draw_icon(ui.painter(), icon_rect, Icon::Search, pal.text);
                                    ui.add_space(12.0);
                                    ui.add_sized(
                                        Vec2::new(
                                            search_width - 74.0,
                                            58.0,
                                        ),
                                        TextEdit::singleline(&mut chrome.search_text)
                                            .id(Id::new("bigsearch"))
                                            .hint_text("Search the web")
                                            .frame(Frame::default())
                                            .margin(Margin::symmetric(0, 18)),
                                    )
                                })
                                .inner
                            })
                            .inner
                        })
                        .inner;
                        if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            commands.push(Command::Navigate(chrome.search_text.clone()));
                            chrome.search_text.clear();
                        }
                        ui.add_space(28.0);
                        ui.horizontal(|ui| {
                            let dials = &bookmarks[..bookmarks.len().min(6)];
                            let total = dials.len() as f32 * 96.0;
                            ui.add_space(((rect.width() - total) / 2.0).max(0.0));
                            for (name, url) in dials {
                                ui.vertical(|ui| {
                                    let initial = name
                                        .chars()
                                        .next()
                                        .unwrap_or('F')
                                        .to_uppercase()
                                        .to_string();
                                    let button = ui.add_sized(
                                        Vec2::new(60.0, 60.0),
                                        Button::new(
                                            RichText::new(initial).size(21.0).color(pal.text),
                                        )
                                        .fill(Color32::from_rgba_unmultiplied(14, 17, 36, 165))
                                        .stroke(Stroke::new(1.0_f32, LINE))
                                        .corner_radius(CornerRadius::same(28)),
                                    );
                                    if button.clicked() {
                                        commands.push(Command::Navigate(url.clone()));
                                    }
                                    ui.label(RichText::new(name).size(13.0).color(pal.text));
                                });
                                ui.add_space(14.0);
                            }
                        });
                    });
                    return;
                }

                // Glass card pages: settings / history / bookmarks / downloads / about.
                let card_width = 700.0_f32.min(rect.width() - 24.0);
                ui.horizontal(|ui| {
                    ui.add_space(((rect.width() - card_width) / 2.0 - 26.0).max(0.0));
                    ui.vertical(|ui| {
                    ui.add_space(28.0);
                    Frame::default()
                        .fill(pal.glass)
                        .stroke(Stroke::new(1.0_f32, LINE))
                        .corner_radius(CornerRadius::same(26))
                        .inner_margin(Margin::symmetric(26, 24))
                        .show(ui, |ui| {
                            ui.set_width(card_width);
                            ui.label(
                                RichText::new(page.title())
                                    .size(27.0)
                                    .color(pal.text),
                            );
                            ui.add_space(14.0);
                            match page {
                                Page::Settings => {
                                    let persisted = self.persisted.borrow();
                                    let mut light_now = persisted.light_theme;
                                    let mut marks_now = persisted.show_bookmarks_bar;
                                    drop(persisted);
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Appearance").color(pal.text));
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let label = if light_now { "Light" } else { "Dark" };
                                                if ui.button(label).clicked() {
                                                    light_now = !light_now;
                                                    commands.push(Command::ToggleTheme);
                                                }
                                            },
                                        );
                                    });
                                    ui.separator();
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new("Show bookmarks bar")
                                                    .color(pal.text),
                                            );
                                            ui.label(
                                                RichText::new("Below the address bar")
                                                    .size(12.0)
                                                    .color(pal.dim),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui.checkbox(&mut marks_now, "").changed() {
                                                    commands
                                                        .push(Command::ToggleBookmarksBar);
                                                }
                                            },
                                        );
                                    });
                                    ui.separator();
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new("Search engine").color(pal.text));
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new("DuckDuckGo").color(pal.dim),
                                                );
                                            },
                                        );
                                    });
                                    ui.separator();
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new("Restore tabs on start")
                                                    .color(pal.text),
                                            );
                                            ui.label(
                                                RichText::new("Reopen your last session")
                                                    .size(12.0)
                                                    .color(pal.dim),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let mut restore = true;
                                                ui.checkbox(&mut restore, "");
                                            },
                                        );
                                    });
                                },
                                Page::History => {
                                    if history.is_empty() {
                                        ui.label(
                                            RichText::new(
                                                "No history yet. Pages you visit appear here.",
                                            )
                                            .color(pal.dim),
                                        );
                                    }
                                    ScrollArea::vertical()
                                        .max_height(rect.height() - 220.0)
                                        .show(ui, |ui| {
                                            for (title, url, when) in history {
                                                ui.horizontal(|ui| {
                                                    if ui
                                                        .add(
                                                            Button::new(
                                                                RichText::new(title)
                                                                    .color(pal.text),
                                                            )
                                                            .frame(false),
                                                        )
                                                        .clicked()
                                                    {
                                                        commands.push(Command::Navigate(
                                                            url.clone(),
                                                        ));
                                                    }
                                                    ui.label(
                                                        RichText::new(url)
                                                            .size(12.0)
                                                            .color(pal.dim),
                                                    );
                                                    ui.with_layout(
                                                        Layout::right_to_left(Align::Center),
                                                        |ui| {
                                                            ui.label(
                                                                RichText::new(when)
                                                                    .size(12.0)
                                                                    .color(pal.dim),
                                                            );
                                                        },
                                                    );
                                                });
                                                ui.separator();
                                            }
                                        });
                                },
                                Page::Bookmarks => {
                                    if bookmarks.is_empty() {
                                        ui.label(
                                            RichText::new(
                                                "No bookmarks yet. Press the star in the address bar to add one.",
                                            )
                                            .color(pal.dim),
                                        );
                                    }
                                    for (name, url) in bookmarks {
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(
                                                    Button::new(
                                                        RichText::new(name).color(pal.text),
                                                    )
                                                    .frame(false),
                                                )
                                                .clicked()
                                            {
                                                commands.push(Command::Navigate(url.clone()));
                                            }
                                            ui.label(
                                                RichText::new(url).size(12.0).color(pal.dim),
                                            );
                                        });
                                        ui.separator();
                                    }
                                },
                                Page::Downloads => {
                                    let downloads = self.persisted.borrow().downloads.clone();
                                    if downloads.is_empty() {
                                        ui.label(
                                            RichText::new(
                                                "No downloads yet. Download links and files you save appear here, in ~/Downloads.",
                                            )
                                            .color(pal.dim),
                                        );
                                    }
                                    for record in &downloads {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                ui.label(
                                                    RichText::new(&record.name).color(pal.text),
                                                );
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{} · {} · {} bytes",
                                                        record.status, record.when, record.size
                                                    ))
                                                    .size(12.0)
                                                    .color(pal.dim),
                                                );
                                                ui.label(
                                                    RichText::new(&record.path)
                                                        .size(12.0)
                                                        .color(pal.dim),
                                                );
                                            });
                                        });
                                        ui.separator();
                                    }
                                },
                                Page::About => {
                                    ui.label(
                                        RichText::new(
                                            "Fenovia Browser 0.4 — the window-way out of Verdvia. \
                                             Native Rust shell, Servo engine in-process, one surface \
                                             embedded natively in Rust.",
                                        )
                                        .color(pal.dim),
                                    );
                                },
                                _ => {},
                            }
                        });
                    });
                });
            });
    }



    fn draw_menu(&self, ui: &mut egui::Ui, pal: &Palette, commands: &mut Vec<Command>) {
        Panel::right("menu")
            .exact_size(290.0)
            .frame(Frame::default().inner_margin(Margin::symmetric(10, 6)))
            .show_inside(ui, |ui| {
                Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(14, 17, 38, 235))
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(8, 8))
                    .show(ui, |ui| {
                        ui.set_width(254.0);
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
                    for (label, shortcut, command) in items {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    Button::new(RichText::new(label).color(pal.text))
                                        .frame(false),
                                )
                                .clicked()
                            {
                                if label == "Find in page" {
                                    self.chrome.borrow_mut().find_open = true;
                                } else {
                                    commands.push(command);
                                }
                                self.chrome.borrow_mut().menu_open = false;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(shortcut).size(12.0).color(pal.dim));
                            });
                        });
                    }
                    });
            });
    }

    fn draw_shield(&self, ui: &mut egui::Ui, pal: &Palette, commands: &mut Vec<Command>) {
        Panel::right("shield")
            .exact_size(290.0)
            .frame(Frame::default().inner_margin(Margin::symmetric(10, 6)))
            .show_inside(ui, |ui| {
                Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(14, 17, 38, 235))
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(8, 8))
                    .show(ui, |ui| {
                        ui.set_width(254.0);
                    ui.label(
                        RichText::new("Privacy shield")
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    let mut persisted_guard = self.persisted.borrow_mut();
                    let persisted = &mut *persisted_guard;
                    let rows: [(&str, &mut bool); 3] = [
                        ("Block trackers", &mut persisted.shield_trackers),
                        ("Block third-party cookies", &mut persisted.shield_cookies),
                        ("Upgrade to HTTPS", &mut persisted.shield_https),
                    ];
                    let mut changed = false;
                    for (label, flag) in rows {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).color(pal.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.checkbox(flag, "").changed() {
                                    changed = true;
                                }
                            });
                        });
                        ui.separator();
                    }
                    drop(persisted_guard);
                    if changed {
                        commands.push(Command::ShieldChanged);
                    }
                    });
            });
    }

    fn draw_find(
        &self,
        ui: &mut egui::Ui,
        pal: &Palette,
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
    ) {
        Panel::right("find")
            .exact_size(290.0)
            .frame(Frame::default().inner_margin(Margin::symmetric(10, 6)))
            .show_inside(ui, |ui| {
                Frame::default()
                    .fill(Color32::from_rgba_unmultiplied(14, 17, 38, 235))
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(8, 8))
                    .show(ui, |ui| {
                        ui.set_width(254.0);
                    ui.horizontal(|ui| {
                        let field = ui.add_sized(
                            Vec2::new(180.0, 28.0),
                            TextEdit::singleline(&mut chrome.find_text)
                                .id(Id::new("findinput"))
                                .hint_text("Find in page"),
                        );
                        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            commands.push(Command::Find(chrome.find_text.clone()));
                        }
                        if ui
                            .add(Button::new(RichText::new("×").color(pal.dim)).frame(false))
                            .clicked()
                        {
                            chrome.find_open = false;
                        }
                    });
                    });
            });
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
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
        egui.egui_ctx
            .set_visuals(egui::Visuals::dark());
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
            || state.chrome.borrow().find_open
;
        let location_focused = state.chrome.borrow().location_focused;

        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                state.cursor.set(*position);
                // egui always sees moves (hover states); page sees them below chrome.
                let _ = state.egui.borrow_mut().on_window_event(&state.window, &event);
                if !over_chrome {
                    state.send_mouse_move(*position, toolbar_height, scale);
                }
                state.window.request_redraw();
            },
            WindowEvent::CursorLeft { .. } => {
                state.with_active_webview(|webview| {
                    webview.notify_input_event(InputEvent::MouseLeftViewport(
                        MouseLeftViewportEvent::default(),
                    ))
                });
            },
            WindowEvent::MouseInput { state: element_state, button, .. } => {
                if over_chrome {
                    let response =
                        state.egui.borrow_mut().on_window_event(&state.window, &event);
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
                    let point: DevicePoint = Point2D::new(
                        cursor.x as f32,
                        cursor.y as f32 - toolbar_height * scale,
                    );
                    state.with_active_webview(|webview| {
                        webview.set_focused(true);
                        webview.notify_input_event(InputEvent::MouseButton(
                            MouseButtonEvent::new(action, mouse_button, point.into()),
                        ))
                    });
                }
            },
            WindowEvent::MouseWheel { delta, .. } => {
                if over_chrome {
                    let _ = state.egui.borrow_mut().on_window_event(&state.window, &event);
                } else {
                    let (delta_x, delta_y, mode) = match delta {
                        MouseScrollDelta::LineDelta(dx, dy) => {
                            ((dx * 76.0) as f64, (dy * 76.0) as f64, WheelMode::DeltaLine)
                        },
                        MouseScrollDelta::PixelDelta(delta) => {
                            (delta.x, delta.y, WheelMode::DeltaPixel)
                        },
                    };
                    let point: DevicePoint = Point2D::new(
                        cursor.x as f32,
                        cursor.y as f32 - toolbar_height * scale,
                    );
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
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers.set(modifiers.state());
                let _ = state.egui.borrow_mut().on_window_event(&state.window, &event);
            },
            WindowEvent::KeyboardInput { event: key_event, .. } => {
                // Browser shortcuts first.
                let mods = state.modifiers.get();
                if key_event.state == ElementState::Pressed {
                    use winit::keyboard::{Key as WKey, NamedKey};
                    let handled = match &key_event.logical_key {
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "t" => {
                            state.apply(Command::NewTab);
                            true
                        },
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "w" => {
                            state.apply(Command::CloseTab(state.active_tab_index()));
                            true
                        },
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "f" => {
                            state.chrome.borrow_mut().find_open = true;
                            true
                        },
                        WKey::Character(c) if mods.alt_key() && c.as_str() == "l" => {
                            state.chrome.borrow_mut().location_focused = true;
                            true
                        },
                        WKey::Named(NamedKey::ArrowLeft) if mods.alt_key() => {
                            state.apply(Command::Back);
                            true
                        },
                        WKey::Named(NamedKey::ArrowRight) if mods.alt_key() => {
                            state.apply(Command::Forward);
                            true
                        },
                        WKey::Character(c) if mods.control_key() && c.as_str() == "r" => {
                            state.apply(Command::Reload);
                            true
                        },
                        WKey::Character(c)
                            if mods.control_key() && (c.as_str() == "=" || c.as_str() == "+") =>
                        {
                            state.apply(Command::Zoom(1.1));
                            true
                        },
                        WKey::Character(c) if mods.control_key() && c.as_str() == "-" => {
                            state.apply(Command::Zoom(0.9));
                            true
                        },
                        WKey::Named(NamedKey::Escape) => {
                            let mut chrome = state.chrome.borrow_mut();
                            chrome.menu_open = false;
                            chrome.shield_open = false;
                            chrome.find_open = false;
                            true
                        },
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
                    let response =
                        state.egui.borrow_mut().on_window_event(&state.window, &event);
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
            },
            _ => {
                let _ = state.egui.borrow_mut().on_window_event(&state.window, &event);
            },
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
