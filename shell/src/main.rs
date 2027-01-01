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

mod downloads;
#[allow(dead_code)]
mod filters;
mod icons;
mod keyutils;
mod liquid;
mod page_error;
mod profile_lock;
mod shortcuts;
mod storage;
mod suggest;
mod theme;
mod url_util;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;

use downloads::DownloadRecord;
use page_error::{ErrorKind, PageError};

use egui::{
    text::{CCursor, CCursorRange},
    Align, Align2, Color32, CornerRadius, Frame, Id, Key, LayerId, Order, PaintCallback, Painter,
    Pos2, Rect, Sense, Shape, Stroke, TextEdit, Vec2,
};
use egui_glow::{CallbackFn, EguiGlow};
use euclid::{Point2D, Scale, Size2D};
use icons::{draw_icon, Icon};
use serde::{Deserialize, Serialize};
use servo::{
    CompositionEvent, CompositionState, DeviceIndependentPixel, DevicePixel, DevicePoint,
    EventLoopWaker, ImeEvent, InputEvent, LoadStatus, Modifiers, MouseButton as ServoMouseButton,
    MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent,
    OffscreenRenderingContext, RenderingContext, Servo, ServoBuilder, UserContentManager,
    UserScript, WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder, WebViewId,
    WheelDelta, WheelEvent, WheelMode, WindowRenderingContext,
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
use winit::window::{Fullscreen, Window};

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

#[derive(Clone, Debug)]
struct HttpsFallback {
    original: Url,
    upgraded: Url,
}

struct Tab {
    webview: WebView,
    id: WebViewId,
    page: Page,
    title: Arc<str>,
    url: String,
    zoom: f32,
    needs_paint: bool,
    focused: bool,
    shown: bool,
    size: (u32, u32),
    https_fallback: Option<HttpsFallback>,
    fallback_in_progress: bool,
    error: Option<PageError>,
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
    #[serde(default)]
    closed_tabs: Vec<String>,
    #[serde(default = "default_true")]
    shield_trackers: bool,
    #[serde(default = "default_true")]
    shield_cookies: bool,
    #[serde(default = "default_true")]
    shield_https: bool,
    #[serde(default = "default_dial")]
    dial: String,
    #[serde(default = "default_true")]
    restore_tabs: bool,
    #[serde(default = "default_search_engine")]
    search_engine: String,
}

fn default_true() -> bool {
    true
}
fn default_dial() -> String {
    "shadow".to_string()
}
fn default_search_engine() -> String {
    "DuckDuckGo".to_string()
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
            closed_tabs: Vec::new(),
            shield_trackers: true,
            shield_cookies: true,
            shield_https: true,
            dial: "shadow".to_string(),
            restore_tabs: true,
            search_engine: default_search_engine(),
        }
    }
}

fn load_persisted() -> Persisted {
    storage::load_json(&storage::state_path())
}

fn save_persisted(state: &Persisted) {
    let _ = storage::save_json(&storage::state_path(), state);
}

/// A blob slide in flight: (from, to, start), each end as (x, width).
type BlobAnim = ((f32, f32), (f32, f32), std::time::Instant);

#[derive(Default, Clone)]
struct Chrome {
    location: String,
    location_dirty: bool,
    location_focused: bool,
    suggestions: suggest::OmniboxSuggestions,
    suggestion_rect: Option<Rect>,
    focus_location_requested: bool,
    focus_search_requested: bool,
    search_text: String,
    find_text: String,
    menu_open: bool,
    shield_open: bool,
    find_open: bool,
    focus_find_requested: bool,
    menu_rect: Option<Rect>,
    shield_rect: Option<Rect>,
    find_rect: Option<Rect>,
    toolbar_height: f32,
    /// Displayed blob (x, width) and its in-flight slide animation
    /// (from, to, start) — .45s cubic-bezier(.3,1.5,.5,1).
    blob_rect: Option<(f32, f32)>,
    blob_anim: Option<BlobAnim>,
    /// Omni loading sweep start (.sweep.go, .8s).
    sweep_start: Option<std::time::Instant>,
    /// Internal-page scroll (the design scrolls #view).
    page_scroll: f32,
    page_content_h: f32,
}

enum Command {
    Navigate(String),
    NewTab,
    CloseTab(usize),
    ReopenClosedTab,
    CycleTab(i32),
    ActivateTab(usize),
    Back,
    Forward,
    Reload,
    HardReload,
    Home,
    ToggleBookmark,
    OpenPage(Page),
    ToggleTheme,
    WindowMinimize,
    WindowMaximize,
    WindowClose,
    ToggleFullscreen,
    ToggleBookmarksBar,
    Find(String),
    DownloadCurrent,
    CancelDownload(String),
    RemoveDownload(String),
    ClearHistory,
    Zoom(f32),
    ZoomReset,
    ErrorRetry,
    ErrorContinueHttp,
    ErrorBack,
    ShieldChanged,
    ToggleRestoreTabs,
    CycleSearchEngine,
}

struct AppState {
    window: Window,
    servo: Servo,
    offscreen: Rc<OffscreenRenderingContext>,
    downloads: downloads::DownloadManager,
    cookie_requests: std::sync::mpsc::Receiver<downloads::CookieRequest>,
    filters: filters::FilterList,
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
    window_focused: Cell<bool>,
    occluded: Cell<bool>,
    pressed_web: Cell<Option<(WebViewId, ServoMouseButton)>>,
    pointer_in_page: Cell<bool>,
    ime_composing: Cell<bool>,
    frames_drawn: Cell<u64>,
    frames_painted: Cell<u64>,
    frames_ready_active: Cell<u64>,
    frames_ready_ignored: Cell<u64>,
    stats_next: Cell<Option<std::time::Instant>>,
    test_error_injected: Cell<bool>,
}

fn stats_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        let Some(value) = std::env::var_os("FENOVIA_STATS") else {
            return false;
        };
        let normalized = value.to_string_lossy().trim().to_ascii_lowercase();
        !matches!(normalized.as_str(), "" | "0" | "false" | "no" | "off")
    })
}

fn test_error_mode() -> Option<ErrorKind> {
    static MODE: std::sync::OnceLock<Option<ErrorKind>> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        let value = std::env::var_os("FENOVIA_TEST_ERROR")?;
        let normalized = value.to_string_lossy().trim().to_ascii_lowercase();
        if matches!(normalized.as_str(), "" | "0" | "false" | "no" | "off") {
            return None;
        }
        if normalized == "crash" {
            Some(ErrorKind::Crash)
        } else {
            Some(ErrorKind::Load)
        }
    })
}

const COOKIE_SHIELD_SCRIPT: &str = r#"(function(){
  try {
    var parts = document.cookie ? document.cookie.split(';') : [];
    var dir = location.pathname.replace(/\/[^\/]*$/, '/') || '/';
    var paths = dir === '/' ? ['/'] : ['/', dir];
    for (var i = 0; i < parts.length; i++) {
      var name = parts[i].split('=')[0].trim();
      if (!name) continue;
      for (var j = 0; j < paths.length; j++) {
        document.cookie = name + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=' + paths[j];
      }
    }
  } catch (e) {}
  try {
    Object.defineProperty(document, 'cookie', {
      get: function() { return ''; },
      set: function(_value) {},
      configurable: true
    });
  } catch (e) {}
})();"#;

fn shield_log_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        let Some(value) = std::env::var_os("FENOVIA_SHIELD_LOG") else {
            return false;
        };
        let normalized = value.to_string_lossy().trim().to_ascii_lowercase();
        !matches!(normalized.as_str(), "" | "0" | "false" | "no" | "off")
    })
}

fn resource_type_for(
    destination: content_security_policy::Destination,
    websocket_handshake: bool,
) -> filters::ResourceType {
    use content_security_policy::Destination::*;
    match destination {
        Document => filters::ResourceType::Document,
        Frame | IFrame => filters::ResourceType::Subdocument,
        Script | Worker | SharedWorker | ServiceWorker | AudioWorklet | PaintWorklet => {
            filters::ResourceType::Script
        }
        Style | Xslt => filters::ResourceType::Stylesheet,
        Image => filters::ResourceType::Image,
        Font => filters::ResourceType::Font,
        Audio | Video | Track => filters::ResourceType::Media,
        Report => filters::ResourceType::Ping,
        None if websocket_handshake => filters::ResourceType::WebSocket,
        None => filters::ResourceType::XmlHttpRequest,
        Embed | Object | Manifest | Json | Text | WebIdentity => filters::ResourceType::Other,
    }
}

impl AppState {
    fn active_tab_index(&self) -> usize {
        let len = self.tabs.borrow().len();
        self.active.get().min(len.saturating_sub(1))
    }

    fn active_page(&self) -> Page {
        let index = self.active_tab_index();
        self.tabs
            .borrow()
            .get(index)
            .map(|tab| tab.page)
            .unwrap_or(Page::NewTab)
    }

    fn active_web_content(&self) -> bool {
        let index = self.active_tab_index();
        self.tabs
            .borrow()
            .get(index)
            .map(|tab| tab.page == Page::Web && tab.error.is_none())
            .unwrap_or(false)
    }

    fn active_error(&self) -> Option<PageError> {
        let index = self.active_tab_index();
        self.tabs
            .borrow()
            .get(index)
            .and_then(|tab| tab.error.clone())
    }

    fn secure_target(&self, url: &Url) -> (Url, Option<HttpsFallback>) {
        let shield_https = self.persisted.borrow().shield_https;
        // A granted HTTP exception is one navigation only, never a host-wide
        // change to the HTTPS-first policy.
        let target = url_util::secure_navigation_target(url, shield_https, &HashSet::new());
        let fallback = if target.upgraded {
            Some(HttpsFallback {
                original: url.clone(),
                upgraded: target.url.clone(),
            })
        } else {
            None
        };
        (target.url, fallback)
    }

    fn cursor_over_chrome_or_popup(&self, position: PhysicalPosition<f64>, scale: f32) -> bool {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let pos = Pos2::new(position.x as f32 / scale, position.y as f32 / scale);
        let chrome = self.chrome.borrow();
        if pos.y < chrome.toolbar_height
            || chrome
                .suggestion_rect
                .is_some_and(|rect| rect.contains(pos))
        {
            return true;
        }
        if chrome.menu_open {
            if let Some(rect) = chrome.menu_rect {
                if rect.contains(pos) {
                    return true;
                }
            }
        }
        if chrome.shield_open {
            if let Some(rect) = chrome.shield_rect {
                if rect.contains(pos) {
                    return true;
                }
            }
        }
        if chrome.find_open {
            if let Some(rect) = chrome.find_rect {
                if rect.contains(pos) {
                    return true;
                }
            }
        }
        false
    }

    fn egui_wants_keyboard(&self) -> bool {
        self.egui.borrow().egui_ctx.egui_wants_keyboard_input()
    }

    fn kick_sweep(&self) {
        self.chrome.borrow_mut().sweep_start = Some(std::time::Instant::now());
    }

    fn active_webview(&self) -> Option<WebView> {
        let index = self.active_tab_index();
        self.tabs.borrow().get(index).map(|tab| tab.webview.clone())
    }

    fn with_active_webview<R>(&self, f: impl FnOnce(&WebView) -> R) -> Option<R> {
        let webview = self.active_webview()?;
        Some(f(&webview))
    }

    fn sync_webview_focus(&self) {
        let index = self.active_tab_index();
        let window_focused = self.window_focused.get();
        let suspended = self.occluded.get() || self.window.is_minimized() == Some(true);
        let mut visibility_updates = Vec::new();
        let mut focus_updates = Vec::new();
        let mut shown_any = false;
        {
            let mut tabs = self.tabs.borrow_mut();
            for (i, tab) in tabs.iter_mut().enumerate() {
                let active_web = i == index && tab.page == Page::Web && tab.error.is_none();
                let desired_shown = active_web && !suspended;
                let desired_focused = window_focused && active_web && !suspended;
                if tab.shown != desired_shown {
                    tab.shown = desired_shown;
                    visibility_updates.push((tab.webview.clone(), desired_shown));
                    if desired_shown {
                        tab.needs_paint = true;
                        shown_any = true;
                    }
                }
                if tab.focused != desired_focused {
                    tab.focused = desired_focused;
                    focus_updates.push((tab.webview.clone(), desired_focused));
                }
            }
        }
        for (webview, shown) in visibility_updates {
            if shown {
                webview.show();
            } else {
                webview.hide();
            }
        }
        for (webview, focused) in focus_updates {
            webview.set_focused(focused);
        }
        if shown_any {
            self.window.request_redraw();
        }
    }

    fn update_window_title(&self) {
        let index = self.active_tab_index();
        let title = self.tabs.borrow().get(index).map(|tab| tab.title.clone());
        let text = match title {
            Some(title) if !title.is_empty() => format!("{} — Fenovia", title.as_ref()),
            _ => "Fenovia".to_string(),
        };
        self.window.set_title(&text);
    }

    fn surrender_focus(&self, ids: &[&str]) {
        let egui = self.egui.borrow();
        for id in ids {
            let id = *id;
            egui.egui_ctx
                .memory_mut(|mem| mem.surrender_focus(Id::new(id)));
        }
    }

    fn new_tab(&self, page: Page, url: Option<Url>) {
        self.pressed_web.set(None);
        self.pointer_in_page.set(false);
        self.ime_composing.set(false);
        let (target, https_fallback) = match (page, url) {
            (Page::Web, Some(requested)) => {
                let (target, fallback) = self.secure_target(&requested);
                (target, fallback)
            }
            (_, url) => (
                url.unwrap_or_else(|| Url::parse("about:blank").unwrap()),
                None,
            ),
        };
        let webview = WebViewBuilder::new(&self.servo, self.offscreen.clone())
            .url(target.clone())
            .hidpi_scale_factor(Scale::new(self.window.scale_factor() as f32))
            .delegate(Rc::new(Delegate(self as *const AppState)))
            .user_content_manager(self.user_content.clone())
            .build();
        let title: Arc<str> = Arc::from(if page == Page::Web {
            url_util::host_of(target.as_str())
        } else {
            page.title().to_string()
        });
        let webview_id = webview.id();
        {
            let mut tabs = self.tabs.borrow_mut();
            tabs.push(Tab {
                webview: webview.clone(),
                id: webview_id,
                page,
                title,
                url: target.to_string(),
                zoom: 1.0,
                needs_paint: true,
                focused: true,
                shown: true,
                size: (0, 0),
                https_fallback,
                fallback_in_progress: false,
                error: None,
            });
        }
        let index = self.tabs.borrow().len() - 1;
        self.active.set(index);
        {
            let mut c = self.chrome.borrow_mut();
            c.page_scroll = 0.0;
            c.sweep_start = Some(std::time::Instant::now());
            c.location_dirty = false;
            c.suggestions.clear();
            c.suggestion_rect = None;
            c.location_focused = false;
            c.menu_open = false;
            c.shield_open = false;
            c.find_open = false;
            c.focus_find_requested = false;
            c.focus_location_requested = false;
            c.focus_search_requested = page == Page::NewTab;
            c.menu_rect = None;
            c.shield_rect = None;
            c.find_rect = None;
        }
        self.sync_chrome_location();
        self.sync_webview_focus();
        self.update_window_title();
        self.window.request_redraw();
    }

    fn sync_chrome_location(&self) {
        let index = self.active_tab_index();
        let location = self.tabs.borrow().get(index).map(|tab| {
            if tab.page == Page::NewTab {
                String::new()
            } else if tab.page == Page::Web {
                tab.url.clone()
            } else {
                tab.page.address().to_string()
            }
        });
        if let Some(location) = location {
            let mut chrome = self.chrome.borrow_mut();
            if !chrome.location_dirty {
                chrome.location = location;
            }
        }
    }

    fn navigate_active(&self, address: &str) {
        let search_engine = self.persisted.borrow().search_engine.clone();
        let address = url_util::normalize_address(address, &search_engine);
        let resolved = match Url::parse(&address) {
            Ok(parsed) => {
                let (target, fallback) = self.secure_target(&parsed);
                (Some(target), fallback)
            }
            Err(_) => (None, None),
        };
        let (target_url, https_fallback) = resolved;
        if let Some(target) = &target_url {
            let canonical = target.to_string();
            if url_util::is_download_url(&canonical) {
                self.start_download(&canonical);
                self.navigate_active("fenovia://downloads");
                return;
            }
        }
        let index = self.active_tab_index();
        if let Some(page) = Page::from_address(&address) {
            {
                let mut tabs = self.tabs.borrow_mut();
                if let Some(tab) = tabs.get_mut(index) {
                    tab.page = page;
                    tab.title = Arc::from(page.title());
                    tab.error = None;
                    tab.https_fallback = None;
                    tab.fallback_in_progress = false;
                    tab.needs_paint = true;
                }
            }
        } else if let Some(target) = target_url {
            let canonical = target.to_string();
            let loaded = {
                let mut tabs = self.tabs.borrow_mut();
                tabs.get_mut(index).map(|tab| {
                    tab.page = Page::Web;
                    tab.url = canonical.clone();
                    tab.title = Arc::from(url_util::host_of(&canonical));
                    tab.error = None;
                    tab.https_fallback = https_fallback;
                    tab.fallback_in_progress = false;
                    tab.needs_paint = true;
                    (tab.webview.clone(), tab.zoom)
                })
            };
            if let Some((webview, zoom)) = loaded {
                webview.load(target);
                if (zoom - 1.0).abs() > 0.001 {
                    webview.set_page_zoom(zoom);
                }
            }
            self.record_provenance(&canonical, "");
        }
        self.pointer_in_page.set(false);
        {
            let mut c = self.chrome.borrow_mut();
            c.location_dirty = false;
            c.suggestions.clear();
            c.suggestion_rect = None;
            c.page_scroll = 0.0;
            c.menu_open = false;
            c.shield_open = false;
            c.sweep_start = Some(std::time::Instant::now());
        }
        self.sync_chrome_location();
        self.sync_webview_focus();
        self.update_window_title();
        self.window.request_redraw();
    }

    fn find_in_page(&self, backwards: bool) {
        let text = self.chrome.borrow().find_text.clone();
        if text.trim().is_empty() {
            {
                let mut chrome = self.chrome.borrow_mut();
                chrome.find_open = true;
                chrome.focus_find_requested = true;
                chrome.menu_open = false;
                chrome.shield_open = false;
            }
            self.window.request_redraw();
            return;
        }
        if !self.active_web_content() {
            return;
        }
        let script = format!(
            "window.find({}, false, {}, true)",
            serde_json::to_string(&text).unwrap_or_default(),
            backwards
        );
        if let Some(webview) = self.active_webview() {
            webview.evaluate_javascript(script, |_| {});
        }
    }

    fn handle_shortcut(&self, shortcut: shortcuts::Shortcut) {
        use shortcuts::Shortcut;
        match shortcut {
            Shortcut::NewTab => self.apply(Command::NewTab),
            Shortcut::CloseTab => self.apply(Command::CloseTab(self.active_tab_index())),
            Shortcut::ReopenClosedTab => self.apply(Command::ReopenClosedTab),
            Shortcut::NextTab => self.apply(Command::CycleTab(1)),
            Shortcut::PrevTab => self.apply(Command::CycleTab(-1)),
            Shortcut::FocusLocation => {
                {
                    let mut chrome = self.chrome.borrow_mut();
                    chrome.location_dirty = false;
                    chrome.suggestions.clear();
                    chrome.suggestion_rect = None;
                    chrome.menu_open = false;
                    chrome.shield_open = false;
                    chrome.find_open = false;
                    chrome.focus_find_requested = false;
                    chrome.menu_rect = None;
                    chrome.shield_rect = None;
                    chrome.find_rect = None;
                }
                self.sync_chrome_location();
                self.chrome.borrow_mut().focus_location_requested = true;
                self.window.request_redraw();
            }
            Shortcut::Find => {
                {
                    let mut chrome = self.chrome.borrow_mut();
                    chrome.find_open = true;
                    chrome.focus_find_requested = true;
                    chrome.menu_open = false;
                    chrome.shield_open = false;
                }
                self.window.request_redraw();
            }
            Shortcut::FindNext => self.find_in_page(false),
            Shortcut::FindPrev => self.find_in_page(true),
            Shortcut::Back => self.apply(Command::Back),
            Shortcut::Forward => self.apply(Command::Forward),
            Shortcut::Reload => self.apply(Command::Reload),
            Shortcut::HardReload => self.apply(Command::HardReload),
            Shortcut::Home => self.apply(Command::Home),
            Shortcut::BookmarkPage => self.apply(Command::ToggleBookmark),
            Shortcut::ToggleBookmarksBar => self.apply(Command::ToggleBookmarksBar),
            Shortcut::OpenHistory => self.apply(Command::OpenPage(Page::History)),
            Shortcut::OpenDownloads => self.apply(Command::OpenPage(Page::Downloads)),
            Shortcut::OpenBookmarks => self.apply(Command::OpenPage(Page::Bookmarks)),
            Shortcut::OpenSettings => self.apply(Command::OpenPage(Page::Settings)),
            Shortcut::SavePage => self.apply(Command::DownloadCurrent),
            Shortcut::ZoomIn => self.apply(Command::Zoom(1.1)),
            Shortcut::ZoomOut => self.apply(Command::Zoom(0.9)),
            Shortcut::ZoomReset => self.apply(Command::ZoomReset),
            Shortcut::Fullscreen => self.apply(Command::ToggleFullscreen),
            Shortcut::Escape => {
                {
                    let mut chrome = self.chrome.borrow_mut();
                    chrome.menu_open = false;
                    chrome.shield_open = false;
                    chrome.find_open = false;
                    chrome.focus_find_requested = false;
                    chrome.focus_location_requested = false;
                    chrome.location_focused = false;
                    chrome.location_dirty = false;
                    chrome.suggestions.clear();
                    chrome.suggestion_rect = None;
                    chrome.menu_rect = None;
                    chrome.shield_rect = None;
                    chrome.find_rect = None;
                }
                self.surrender_focus(&["findinput", "location", "bigsearch"]);
                self.sync_chrome_location();
                if self.active_web_content() {
                    if let Some(webview) = self.active_webview() {
                        webview.set_focused(true);
                    }
                }
                self.sync_webview_focus();
                self.window.request_redraw();
            }
        }
    }

    fn activate_tab(&self, index: usize) {
        let valid = index < self.tabs.borrow().len();
        if !valid {
            return;
        }
        self.pressed_web.set(None);
        self.pointer_in_page.set(false);
        self.ime_composing.set(false);
        self.active.set(index);
        let page = {
            let mut tabs = self.tabs.borrow_mut();
            match tabs.get_mut(index) {
                Some(tab) => {
                    tab.needs_paint = true;
                    tab.page
                }
                None => return,
            }
        };
        {
            let mut chrome = self.chrome.borrow_mut();
            chrome.location_dirty = false;
            chrome.suggestions.clear();
            chrome.suggestion_rect = None;
            chrome.location_focused = false;
            chrome.menu_open = false;
            chrome.shield_open = false;
            chrome.find_open = false;
            chrome.focus_find_requested = false;
            chrome.focus_location_requested = false;
            chrome.focus_search_requested = page == Page::NewTab;
            chrome.menu_rect = None;
            chrome.shield_rect = None;
            chrome.find_rect = None;
        }
        self.sync_chrome_location();
        self.sync_webview_focus();
        self.update_window_title();
        self.window.request_redraw();
    }

    fn apply(&self, command: Command) {
        let should_save = !matches!(
            &command,
            Command::Find(_)
                | Command::Zoom(_)
                | Command::ZoomReset
                | Command::Back
                | Command::Forward
                | Command::Reload
                | Command::HardReload
                | Command::ErrorRetry
                | Command::ErrorContinueHttp
                | Command::ErrorBack
                | Command::CancelDownload(_)
                | Command::RemoveDownload(_)
                | Command::WindowMinimize
                | Command::WindowMaximize
                | Command::ToggleFullscreen
        );
        match command {
            Command::Navigate(address) => {
                self.navigate_active(&address);
                self.surrender_focus(&["location", "bigsearch"]);
                self.chrome.borrow_mut().location_focused = false;
            }
            Command::NewTab => self.new_tab(Page::NewTab, None),
            Command::CloseTab(index) => {
                self.pressed_web.set(None);
                self.pointer_in_page.set(false);
                self.ime_composing.set(false);
                let closed_entry = {
                    let tabs = self.tabs.borrow();
                    tabs.get(index).map(|tab| {
                        if tab.page == Page::Web {
                            tab.url.clone()
                        } else {
                            tab.page.address().to_string()
                        }
                    })
                };
                if let Some(entry) = closed_entry {
                    let mut persisted = self.persisted.borrow_mut();
                    persisted.closed_tabs.push(entry);
                    if persisted.closed_tabs.len() > 20 {
                        persisted.closed_tabs.remove(0);
                    }
                }
                let old_active = self.active.get();
                let empty = {
                    let mut tabs = self.tabs.borrow_mut();
                    if index < tabs.len() {
                        tabs.remove(index);
                    }
                    let len = tabs.len();
                    if len == 0 {
                        true
                    } else {
                        let new_active = if index < old_active {
                            old_active.saturating_sub(1)
                        } else if index == old_active {
                            index.min(len - 1)
                        } else {
                            old_active
                        };
                        self.active.set(new_active.min(len - 1));
                        false
                    }
                };
                if empty {
                    self.new_tab(Page::NewTab, None);
                } else {
                    let active = self.active_tab_index();
                    let page = {
                        let mut tabs = self.tabs.borrow_mut();
                        match tabs.get_mut(active) {
                            Some(tab) => {
                                tab.needs_paint = true;
                                tab.page
                            }
                            None => Page::NewTab,
                        }
                    };
                    {
                        let mut chrome = self.chrome.borrow_mut();
                        chrome.location_dirty = false;
                        chrome.suggestions.clear();
                        chrome.suggestion_rect = None;
                        chrome.focus_search_requested = page == Page::NewTab;
                    }
                    self.sync_chrome_location();
                    self.sync_webview_focus();
                    self.update_window_title();
                    self.window.request_redraw();
                }
            }
            Command::ReopenClosedTab => {
                let entry = {
                    let mut persisted = self.persisted.borrow_mut();
                    persisted.closed_tabs.pop()
                };
                if let Some(entry) = entry {
                    if let Some(page) = Page::from_address(&entry) {
                        self.new_tab(page, None);
                    } else if let Ok(url) = Url::parse(&entry) {
                        self.new_tab(Page::Web, Some(url));
                    }
                }
            }
            Command::CycleTab(delta) => {
                let len = self.tabs.borrow().len();
                if len > 1 {
                    let cur = self.active_tab_index();
                    let next = (cur as i32 + delta).rem_euclid(len as i32) as usize;
                    self.activate_tab(next);
                }
            }
            Command::ActivateTab(index) => self.activate_tab(index),
            Command::Back => {
                if self.active_page() == Page::Web {
                    if self.active_error().is_some() {
                        self.back_from_error();
                    } else {
                        self.kick_sweep();
                        self.with_active_webview(|w| w.go_back(1));
                    }
                } else {
                    self.window.request_redraw();
                }
            }
            Command::Forward => {
                if self.active_page() == Page::Web {
                    if self.active_error().is_none() {
                        self.kick_sweep();
                        self.with_active_webview(|w| w.go_forward(1));
                    }
                } else {
                    self.window.request_redraw();
                }
            }
            Command::Reload => {
                if self.active_error().is_some() {
                    self.retry_active_error();
                } else {
                    let index = self.active_tab_index();
                    let page = self.tabs.borrow().get(index).map(|t| t.page);
                    if page == Some(Page::Web) {
                        self.kick_sweep();
                        self.with_active_webview(|w| w.reload());
                    } else {
                        self.window.request_redraw();
                    }
                }
            }
            Command::HardReload => {
                if self.active_error().is_some() {
                    self.retry_active_error();
                } else {
                    let index = self.active_tab_index();
                    let page = self.tabs.borrow().get(index).map(|t| t.page);
                    if page == Some(Page::Web) {
                        self.kick_sweep();
                        self.with_active_webview(|w| w.reload());
                    } else {
                        self.window.request_redraw();
                    }
                }
            }
            Command::ErrorRetry => self.retry_active_error(),
            Command::ErrorContinueHttp => self.continue_insecure_active_error(),
            Command::ErrorBack => self.back_from_error(),
            Command::Home => self.navigate_active("fenovia://newtab"),
            Command::ToggleBookmark => {
                let index = self.active_tab_index();
                let current = {
                    let tabs = self.tabs.borrow();
                    tabs.get(index)
                        .filter(|t| t.page == Page::Web)
                        .map(|t| (t.title.as_ref().to_string(), t.url.clone()))
                };
                if let Some((title, url)) = current {
                    let mut persisted = self.persisted.borrow_mut();
                    if let Some(pos) = persisted.bookmarks.iter().position(|(_, u)| *u == url) {
                        persisted.bookmarks.remove(pos);
                    } else {
                        persisted.bookmarks.push((title, url));
                    }
                }
                self.window.request_redraw();
            }
            Command::OpenPage(page) => self.navigate_active(page.address()),
            Command::WindowMinimize => self.window.set_minimized(true),
            Command::WindowMaximize => self.window.set_maximized(!self.window.is_maximized()),
            Command::WindowClose => {
                self.closed.set(true);
            }
            Command::ToggleFullscreen => {
                let is_full = self.window.fullscreen().is_some();
                self.window.set_fullscreen(if is_full {
                    None
                } else {
                    Some(Fullscreen::Borderless(None))
                });
                self.window.request_redraw();
            }
            Command::ToggleTheme => {
                {
                    let mut persisted = self.persisted.borrow_mut();
                    persisted.light_theme = !persisted.light_theme;
                }
                self.window.request_redraw();
            }
            Command::ToggleBookmarksBar => {
                {
                    let mut persisted = self.persisted.borrow_mut();
                    persisted.show_bookmarks_bar = !persisted.show_bookmarks_bar;
                }
                self.window.request_redraw();
            }
            Command::ToggleRestoreTabs => {
                {
                    let mut persisted = self.persisted.borrow_mut();
                    persisted.restore_tabs = !persisted.restore_tabs;
                }
                self.window.request_redraw();
            }
            Command::CycleSearchEngine => {
                {
                    let mut persisted = self.persisted.borrow_mut();
                    let next = url_util::next_search_engine(&persisted.search_engine).to_string();
                    persisted.search_engine = next;
                }
                self.window.request_redraw();
            }
            Command::Find(text) => {
                if !text.is_empty() && self.active_web_content() {
                    let script = format!(
                        "window.find({})",
                        serde_json::to_string(&text).unwrap_or_default()
                    );
                    if let Some(webview) = self.active_webview() {
                        webview.evaluate_javascript(script, |_| {});
                    }
                }
            }
            Command::DownloadCurrent => {
                let index = self.active_tab_index();
                let url = {
                    let tabs = self.tabs.borrow();
                    tabs.get(index)
                        .filter(|t| t.page == Page::Web)
                        .map(|t| t.url.clone())
                };
                if let Some(url) = url {
                    self.start_download(&url);
                    self.navigate_active("fenovia://downloads");
                }
            }
            Command::CancelDownload(path) => {
                self.downloads.cancel(&path);
                self.sync_downloads();
                self.window.request_redraw();
            }
            Command::RemoveDownload(path) => {
                self.downloads.remove(&path);
                self.sync_downloads();
                self.window.request_redraw();
            }
            Command::ClearHistory => {
                {
                    let mut persisted = self.persisted.borrow_mut();
                    persisted.history.clear();
                }
                self.window.request_redraw();
            }
            Command::Zoom(factor) => {
                if self.active_web_content() {
                    let index = self.active_tab_index();
                    let changed = {
                        let mut tabs = self.tabs.borrow_mut();
                        tabs.get_mut(index).map(|tab| {
                            tab.zoom = (tab.zoom * factor).clamp(0.3, 3.0);
                            tab.needs_paint = true;
                            (tab.webview.clone(), tab.zoom)
                        })
                    };
                    if let Some((webview, zoom)) = changed {
                        webview.set_page_zoom(zoom);
                    }
                }
                self.window.request_redraw();
            }
            Command::ZoomReset => {
                if self.active_web_content() {
                    let index = self.active_tab_index();
                    let webview = {
                        let mut tabs = self.tabs.borrow_mut();
                        tabs.get_mut(index).map(|tab| {
                            tab.zoom = 1.0;
                            tab.needs_paint = true;
                            tab.webview.clone()
                        })
                    };
                    if let Some(webview) = webview {
                        webview.set_page_zoom(1.0);
                    }
                }
                self.window.request_redraw();
            }
            Command::ShieldChanged => {
                self.apply_shield();
                self.window.request_redraw();
            }
        }
        if should_save {
            self.save_session();
        }
    }

    fn save_session(&self) {
        let session: Vec<String> = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .map(|t| {
                    if t.page == Page::Web {
                        t.url.clone()
                    } else {
                        t.page.address().to_string()
                    }
                })
                .collect()
        };
        let session_active = self.active_tab_index();
        let records = self.downloads.records();
        let mut persisted = self.persisted.borrow_mut();
        persisted.session = session;
        persisted.session_active = session_active;
        if self.downloads.changed_from(&persisted.downloads) {
            persisted.downloads = records;
        }
        save_persisted(&persisted);
    }

    fn record_provenance(&self, url: &str, branch_of: &str) -> bool {
        let parsed = match normalized_url(url) {
            Some(parsed) if matches!(parsed.scheme(), "http" | "https") => parsed,
            _ => return false,
        };
        let canonical = parsed.to_string();
        let host = url_util::host_of(&canonical);
        let mut persisted = self.persisted.borrow_mut();
        if branch_of.is_empty() {
            if let Some(first) = persisted.provenance.first() {
                if same_url_ignoring_fragment(&first.url, &canonical) {
                    return false;
                }
            }
        }
        persisted.provenance.insert(
            0,
            ProvRecord {
                host: host.clone(),
                url: canonical,
                title: host,
                verdict: "UNJUDGED".to_string(),
                branch_of: branch_of.to_string(),
                when: clock_now(),
            },
        );
        persisted.provenance.truncate(300);
        true
    }

    fn update_history_title(&self, url: &str, title: &str) {
        let title = title.trim();
        if url.is_empty() || title.is_empty() {
            return;
        }
        let mut persisted = self.persisted.borrow_mut();
        let mut changed = false;
        if let Some(entry) = persisted
            .history
            .iter_mut()
            .find(|(_, u, _)| same_url(u, url))
        {
            if entry.0.as_str() != title {
                entry.0 = title.to_string();
                changed = true;
            }
        }
        if changed {
            save_persisted(&persisted);
        }
    }

    fn start_download(&self, url: &str) {
        let _ = self.downloads.start(url, &clock_now());
        self.sync_downloads();
    }

    /// Pass the download workers' cookie questions to Servo. The answers arrive
    /// in a later `spin_event_loop`, so the UI never waits for them.
    fn answer_cookie_requests(&self) {
        while let Ok(request) = self.cookie_requests.try_recv() {
            let reply = request.reply;
            self.servo.site_data_manager().cookies_for_url_async(
                request.url,
                servo::CookieSource::HTTP,
                move |cookies| {
                    let pairs: Vec<String> = cookies
                        .iter()
                        .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
                        .collect();
                    let _ = reply.send((!pairs.is_empty()).then(|| pairs.join("; ")));
                },
            );
        }
    }

    fn sync_downloads(&self) {
        let records = self.downloads.records();
        let mut persisted = self.persisted.borrow_mut();
        if self.downloads.changed_from(&persisted.downloads) {
            persisted.downloads = records;
            save_persisted(&persisted);
        }
    }

    fn retry_active_error(&self) {
        let index = self.active_tab_index();
        let captured = {
            let tabs = self.tabs.borrow();
            tabs.get(index).and_then(|tab| {
                tab.error
                    .as_ref()
                    .map(|error| (error.retry_url.clone(), tab.url.clone(), tab.zoom))
            })
        };
        let Some((retry_url, fallback_url, _zoom)) = captured else {
            return;
        };
        let parsed = Url::parse(&retry_url)
            .or_else(|_| Url::parse(&fallback_url))
            .ok();
        let Some(parsed) = parsed else {
            return;
        };
        let (target, https_fallback) = self.secure_target(&parsed);
        let canonical = target.to_string();
        let loaded = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.get_mut(index).map(|tab| {
                tab.error = None;
                tab.https_fallback = https_fallback;
                tab.fallback_in_progress = false;
                tab.page = Page::Web;
                tab.url = canonical.clone();
                tab.title = Arc::from(url_util::host_of(&canonical));
                tab.needs_paint = true;
                (tab.webview.clone(), tab.zoom)
            })
        };
        if let Some((webview, zoom)) = loaded {
            webview.load(target);
            if (zoom - 1.0).abs() > 0.001 {
                webview.set_page_zoom(zoom);
            }
        }
        self.record_provenance(&canonical, "");
        self.pointer_in_page.set(false);
        self.pressed_web.set(None);
        self.kick_sweep();
        self.sync_chrome_location();
        self.sync_webview_focus();
        self.update_window_title();
        self.save_session();
        self.window.request_redraw();
    }

    /// Open the exact original HTTP URL only after the user selects the
    /// warning card's explicit insecure action. No session-wide downgrade.
    fn continue_insecure_active_error(&self) {
        let index = self.active_tab_index();
        let target = {
            let tabs = self.tabs.borrow();
            tabs.get(index)
                .and_then(|tab| tab.error.as_ref())
                .and_then(PageError::http_fallback)
                .and_then(|url| Url::parse(url).ok())
        };
        let Some(target) = target.filter(|url| {
            url.scheme() == "http"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        }) else {
            return;
        };
        let canonical = target.to_string();
        let loaded = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.get_mut(index).map(|tab| {
                tab.error = None;
                tab.https_fallback = None;
                tab.fallback_in_progress = true;
                tab.url = canonical.clone();
                tab.title = Arc::from(url_util::host_of(&canonical));
                tab.needs_paint = true;
                tab.webview.clone()
            })
        };
        if let Some(webview) = loaded {
            self.pointer_in_page.set(false);
            self.pressed_web.set(None);
            webview.load(target);
            self.kick_sweep();
            self.sync_chrome_location();
            self.sync_webview_focus();
            self.update_window_title();
            self.save_session();
            self.window.request_redraw();
        }
    }

    fn back_from_error(&self) {
        let index = self.active_tab_index();
        let webview = {
            let tabs = self.tabs.borrow();
            tabs.get(index).and_then(|tab| {
                if tab.error.is_some() {
                    Some(tab.webview.clone())
                } else {
                    None
                }
            })
        };
        let Some(webview) = webview else {
            return;
        };
        if !webview.can_go_back() {
            return;
        }
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.get_mut(index) {
                tab.error = None;
                tab.https_fallback = None;
                tab.fallback_in_progress = false;
                tab.needs_paint = true;
                tab.title = Arc::from(url_util::host_of(&tab.url));
            }
        }
        self.pointer_in_page.set(false);
        self.pressed_web.set(None);
        self.kick_sweep();
        webview.go_back(1);
        self.sync_chrome_location();
        self.sync_webview_focus();
        self.update_window_title();
        self.save_session();
        self.window.request_redraw();
    }

    fn handle_servo_load_error(&self, webview: &WebView, title: &str) -> bool {
        let id = webview.id();
        let webview_url = webview.url().map(|url| {
            normalized_url(url.as_str())
                .map(|parsed| parsed.to_string())
                .unwrap_or_else(|| url.to_string())
        });
        let snapshot = {
            let tabs = self.tabs.borrow();
            tabs.iter()
                .find(|tab| tab.id == id && tab.page == Page::Web)
                .map(|tab| {
                    (
                        tab.url.clone(),
                        tab.https_fallback.clone(),
                        tab.fallback_in_progress,
                        tab.error.is_some(),
                    )
                })
        };
        let Some((tab_url, fallback, fallback_in_progress, has_error)) = snapshot else {
            return false;
        };
        if has_error {
            return true;
        }
        let failed_url = match webview_url {
            Some(url) if is_http_url(&url) => url,
            _ => tab_url,
        };
        let mut error = if fallback_in_progress {
            PageError::https_fallback_failed(failed_url.clone(), failed_url.clone())
        } else {
            match PageError::from_servo_error_title(title, failed_url.clone(), failed_url.clone()) {
                Some(error) => error,
                None => return false,
            }
        };
        if let Some(fb) = fallback {
            if same_url(&failed_url, fb.upgraded.as_str())
                && fb.original.scheme() == "http"
                && fb.original.username().is_empty()
                && fb.original.password().is_none()
            {
                // This only offers a button for generic load failures; the
                // error model rejects certificate failures and failed retries.
                error = error.with_http_fallback(fb.original.as_str());
            }
        }
        {
            let mut tabs = self.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                tab.error = Some(error.clone());
                tab.title = Arc::from(error.heading());
                tab.needs_paint = false;
                tab.https_fallback = None;
                tab.fallback_in_progress = false;
                tab.url = failed_url;
            }
        }
        self.pointer_in_page.set(false);
        self.pressed_web.set(None);
        self.save_session();
        self.update_window_title();
        self.sync_webview_focus();
        self.window.request_redraw();
        true
    }

    fn apply_shield(&self) {
        let cookies = self.persisted.borrow().shield_cookies;
        let script_to_add = {
            let mut slot = self.cookie_script.borrow_mut();
            if cookies && slot.is_none() {
                let script = Rc::new(UserScript::new(COOKIE_SHIELD_SCRIPT.to_string(), None));
                *slot = Some(script.clone());
                Some(script)
            } else {
                None
            }
        };
        if let Some(script) = script_to_add {
            self.servo.site_data_manager().clear_cookies(None);
            self.user_content.add_script(script);
        }
        if !cookies {
            let script_to_remove = { self.cookie_script.borrow_mut().take() };
            if let Some(script) = script_to_remove {
                self.user_content.remove_script(script);
            }
        }
    }

    fn handle_web_resource(&self, source: &str, load: WebResourceLoad) {
        let shield_trackers = self.persisted.borrow().shield_trackers;
        if !shield_trackers {
            return;
        }
        let (owned_url, doc_host, resource_type) = {
            let request = load.request();
            let owned_url: Url = request.url.clone().into_url();
            let doc_host: Option<String> = request
                .referrer_url
                .as_ref()
                .and_then(|url| url.host_str())
                .map(|host| host.to_string());
            let websocket_handshake = request
                .headers
                .get("upgrade")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.eq_ignore_ascii_case("websocket"));
            let resource_type = resource_type_for(request.destination, websocket_handshake);
            (owned_url, doc_host, resource_type)
        };
        let rule = self
            .filters
            .evaluate(&filters::RequestInfo {
                url: &owned_url,
                document_host: doc_host.as_deref(),
                resource_type,
            })
            .map(str::to_string);
        if let Some(rule) = rule {
            self.record_filter_block(source, &owned_url, resource_type, &rule);
            let response = WebResourceResponse::new(owned_url);
            load.intercept(response).cancel();
        }
    }

    fn record_filter_block(
        &self,
        source: &str,
        url: &Url,
        resource_type: filters::ResourceType,
        rule: &str,
    ) {
        self.blocked.set(self.blocked.get() + 1);
        if shield_log_enabled() {
            eprintln!(
                "[fenovia] shield block source={} host={} type={:?} rule={}",
                source,
                url.host_str().unwrap_or(""),
                resource_type,
                rule
            );
        }
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.save_session();
        let tabs = std::mem::take(&mut *self.tabs.borrow_mut());
        drop(tabs);
        self.pressed_web.set(None);
        self.pointer_in_page.set(false);
        let _ = self.cookie_script.borrow_mut().take();
    }
}

/// WebView delegate. Holds a raw pointer back to AppState, which lives
/// for the whole event loop; Servo callbacks fire only while it runs.
struct Delegate(*const AppState);

impl servo::WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, webview: WebView) {
        let state = unsafe { &*self.0 };
        let id = webview.id();
        let active_index = state.active_tab_index();
        let suspended = state.occluded.get() || state.window.is_minimized() == Some(true);
        let accepted = {
            let mut tabs = state.tabs.borrow_mut();
            let mut accepted = false;
            for (i, tab) in tabs.iter_mut().enumerate() {
                if tab.id == id {
                    if i == active_index
                        && tab.page == Page::Web
                        && tab.error.is_none()
                        && tab.shown
                        && !suspended
                    {
                        tab.needs_paint = true;
                        accepted = true;
                    }
                    break;
                }
            }
            accepted
        };
        if accepted {
            state
                .frames_ready_active
                .set(state.frames_ready_active.get() + 1);
            state.window.request_redraw();
        } else {
            state
                .frames_ready_ignored
                .set(state.frames_ready_ignored.get() + 1);
        }
    }

    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        let state = unsafe { &*self.0 };
        state.window.request_redraw();
        let Some(title) = title.filter(|t| !t.is_empty()) else {
            return;
        };
        if PageError::from_servo_error_title(&title, "", "").is_some() {
            return;
        }
        let id = webview.id();
        let tab_url = {
            let mut tabs = state.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == id) {
                if tab.page == Page::Web && tab.error.is_none() {
                    tab.title = Arc::from(title.as_str());
                    Some(tab.url.clone())
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(tab_url) = tab_url {
            state.update_history_title(&tab_url, &title);
        }
        state.update_window_title();
    }

    fn load_web_resource(&self, _webview: WebView, load: WebResourceLoad) {
        unsafe { &*self.0 }.handle_web_resource("webview", load);
    }

    fn request_navigation(&self, webview: WebView, request: servo::NavigationRequest) {
        let state = unsafe { &*self.0 };
        let shield_trackers = state.persisted.borrow().shield_trackers;
        if !shield_trackers {
            return;
        }
        let current_host = webview
            .url()
            .and_then(|url| url.host_str().map(|host| host.to_string()));
        let rule = state
            .filters
            .evaluate(&filters::RequestInfo {
                url: &request.url,
                document_host: current_host.as_deref(),
                resource_type: filters::ResourceType::Document,
            })
            .map(str::to_string);
        if let Some(rule) = rule {
            state.record_filter_block(
                "navigation",
                &request.url,
                filters::ResourceType::Document,
                &rule,
            );
            request.deny();
        }
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        let state = unsafe { &*self.0 };
        match &status {
            LoadStatus::Started => {
                state.kick_sweep();
            }
            LoadStatus::Complete => {
                let id = webview.id();
                let tab_state = {
                    let tabs = state.tabs.borrow();
                    tabs.iter()
                        .find(|tab| tab.id == id && tab.page == Page::Web)
                        .map(|tab| (tab.error.is_some(), tab.url.clone()))
                };
                if let Some((has_error, tab_url)) = tab_state {
                    if has_error {
                        state.sync_webview_focus();
                        state.window.request_redraw();
                        return;
                    }
                    let webview_url = webview.url().map(|url| {
                        normalized_url(url.as_str())
                            .map(|parsed| parsed.to_string())
                            .unwrap_or_else(|| url.to_string())
                    });
                    let url_matches = match &webview_url {
                        Some(webview_url) => same_url(webview_url, &tab_url),
                        None => true,
                    };
                    if let Some(mode) = test_error_mode() {
                        if !state.test_error_injected.replace(true) {
                            let error = match mode {
                                ErrorKind::Crash => PageError::crash(
                                    tab_url.clone(),
                                    tab_url,
                                    "simulated renderer crash",
                                ),
                                _ => PageError::load(tab_url.clone(), tab_url),
                            };
                            {
                                let mut tabs = state.tabs.borrow_mut();
                                if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                                    tab.error = Some(error.clone());
                                    tab.title = Arc::from(error.heading());
                                    tab.needs_paint = false;
                                    tab.https_fallback = None;
                                    tab.fallback_in_progress = false;
                                }
                            }
                            state.pointer_in_page.set(false);
                            state.pressed_web.set(None);
                            state.save_session();
                            state.update_window_title();
                            state.sync_webview_focus();
                            state.window.request_redraw();
                            return;
                        }
                    }
                    if let Some(title) = webview.page_title() {
                        if !title.is_empty()
                            && PageError::from_servo_error_title(&title, "", "").is_some()
                        {
                            state.handle_servo_load_error(&webview, &title);
                            state.sync_webview_focus();
                            state.window.request_redraw();
                            return;
                        }
                    }
                    if url_matches {
                        let mut tabs = state.tabs.borrow_mut();
                        if let Some(tab) = tabs.iter_mut().find(|tab| tab.id == id) {
                            if tab.page == Page::Web {
                                tab.https_fallback = None;
                                tab.fallback_in_progress = false;
                            }
                        }
                    }
                    if let Some(title) = webview.page_title() {
                        if !title.is_empty() {
                            let tab_url = {
                                let mut tabs = state.tabs.borrow_mut();
                                if let Some(tab) = tabs.iter_mut().find(|t| t.id == id) {
                                    if tab.page == Page::Web && tab.title.as_ref() != title.as_str()
                                    {
                                        tab.title = Arc::from(title.as_str());
                                        Some(tab.url.clone())
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                }
                            };
                            if let Some(tab_url) = tab_url {
                                state.update_window_title();
                                state.update_history_title(&tab_url, &title);
                                state.save_session();
                            }
                        }
                    }
                }
            }
            LoadStatus::Stopped | LoadStatus::HeadParsed => {}
        }
        state.sync_webview_focus();
        state.window.request_redraw();
    }

    fn notify_url_changed(&self, webview: WebView, url: Url) {
        let state = unsafe { &*self.0 };
        let url_string = normalized_url(url.as_str())
            .map(|parsed| parsed.to_string())
            .unwrap_or_else(|| url.to_string());
        let id = webview.id();
        let mut changed = false;
        let mut known_web_tab = false;
        let mut ignored_error = false;
        let mut ignored_stale = false;
        let mut tab_title = None;
        {
            let mut tabs = state.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == id) {
                if tab.page == Page::Web {
                    let stale_blank = url_string == "about:blank"
                        && tab.url != url_string
                        && is_http_url(&tab.url);
                    if stale_blank {
                        ignored_stale = true;
                    } else if tab.error.is_some() {
                        ignored_error = true;
                    } else {
                        if let Some(fallback) = &tab.https_fallback {
                            if !same_url(&url_string, fallback.upgraded.as_str()) {
                                tab.https_fallback = None;
                                tab.fallback_in_progress = false;
                            }
                        }
                        known_web_tab = true;
                        if tab.url != url_string {
                            let host_changed =
                                url_util::host_of(&tab.url) != url_util::host_of(&url_string);
                            let title_empty = tab.title.is_empty();
                            tab.url = url_string.clone();
                            if host_changed || title_empty {
                                tab.title = Arc::from(url_util::host_of(&url_string));
                            }
                            changed = true;
                        }
                        tab_title = Some(tab.title.to_string());
                    }
                }
            }
        }
        if ignored_stale {
            return;
        }
        if ignored_error {
            state.window.request_redraw();
            return;
        }
        if !known_web_tab {
            return;
        }
        let mut history_inserted = false;
        let is_http = normalized_url(&url_string)
            .map(|parsed| matches!(parsed.scheme(), "http" | "https"))
            .unwrap_or(false);
        if is_http {
            let should_insert = {
                let persisted = state.persisted.borrow();
                match persisted.history.first() {
                    Some((_, newest, _)) => !same_url(newest, &url_string),
                    None => true,
                }
            };
            if should_insert {
                let title = tab_title
                    .as_deref()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| url_util::host_of(&url_string));
                let mut persisted = state.persisted.borrow_mut();
                persisted
                    .history
                    .insert(0, (title, url_string.clone(), clock_now()));
                persisted.history.truncate(200);
                history_inserted = true;
            }
        }
        state.kick_sweep();
        if changed {
            state.update_window_title();
        }
        let provenance_added = state.record_provenance(&url_string, "");
        if changed || history_inserted || provenance_added {
            state.save_session();
        }
        state.sync_chrome_location();
        state.window.request_redraw();
    }

    fn notify_crashed(&self, webview: WebView, reason: String, _backtrace: Option<String>) {
        eprintln!("[fenovia] renderer crashed: {reason}");
        let state = unsafe { &*self.0 };
        let id = webview.id();
        let changed = {
            let mut tabs = state.tabs.borrow_mut();
            if let Some(tab) = tabs.iter_mut().find(|t| t.id == id) {
                let error = PageError::crash(tab.url.clone(), tab.url.clone(), &reason);
                tab.error = Some(error.clone());
                tab.title = Arc::from(error.heading());
                tab.needs_paint = false;
                tab.https_fallback = None;
                tab.fallback_in_progress = false;
                true
            } else {
                false
            }
        };
        if changed {
            state.pointer_in_page.set(false);
            state.pressed_web.set(None);
            state.save_session();
            state.update_window_title();
            state.sync_webview_focus();
            state.window.request_redraw();
        }
    }
}

/// Global Servo delegate for resource loads without a target WebView. Holds a
/// raw pointer back to AppState, which lives for the whole event loop; no Rc cycle.
struct GlobalDelegate(*const AppState);

impl servo::ServoDelegate for GlobalDelegate {
    fn load_web_resource(&self, load: WebResourceLoad) {
        let state = unsafe { &*self.0 };
        state.handle_web_resource("global", load);
    }
}

fn strip_fragment(url: &str) -> &str {
    match url.find('#') {
        Some(index) => &url[..index],
        None => url,
    }
}

fn normalized_url(url: &str) -> Option<Url> {
    Url::parse(url).ok()
}

fn is_http_url(url: &str) -> bool {
    normalized_url(url)
        .map(|parsed| matches!(parsed.scheme(), "http" | "https"))
        .unwrap_or(false)
}

fn same_url(a: &str, b: &str) -> bool {
    match (normalized_url(a), normalized_url(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

fn same_url_ignoring_fragment(a: &str, b: &str) -> bool {
    match (normalized_url(a), normalized_url(b)) {
        (Some(mut a), Some(mut b)) => {
            a.set_fragment(None);
            b.set_fragment(None);
            a == b
        }
        _ => strip_fragment(a) == strip_fragment(b),
    }
}

fn servo_mouse_button(button: MouseButton) -> ServoMouseButton {
    match button {
        MouseButton::Left => ServoMouseButton::Primary,
        MouseButton::Right => ServoMouseButton::Secondary,
        MouseButton::Middle => ServoMouseButton::Auxiliary,
        MouseButton::Back => ServoMouseButton::Back,
        MouseButton::Forward => ServoMouseButton::Forward,
        MouseButton::Other(value) => ServoMouseButton::Other(value),
    }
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

fn about_text() -> String {
    format!(
        "Fenovia Browser {}. Pages are rendered by the Servo engine in-process and shown here; the interface itself is one surface shared by you and the Resident.",
        env!("CARGO_PKG_VERSION")
    )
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
        if !liquid::still() && self.window.is_minimized() != Some(true) && !self.occluded.get() {
            let predicted = std::time::Duration::try_from_secs_f32(ctx.input(|i| i.predicted_dt))
                .unwrap_or_default();
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(1.0 / 60.0) + predicted);
        }
        if stats_enabled() {
            let now = std::time::Instant::now();
            let due = match self.stats_next.get() {
                Some(next) => now >= next,
                None => true,
            };
            if due {
                self.stats_next
                    .set(Some(now + std::time::Duration::from_secs(5)));
                eprintln!(
                    "[fenovia] stats frames_drawn={} frames_painted={} frames_ready_active={} frames_ready_ignored={}",
                    self.frames_drawn.get(),
                    self.frames_painted.get(),
                    self.frames_ready_active.get(),
                    self.frames_ready_ignored.get()
                );
            }
        }
        let show_marks_cfg = self.persisted.borrow().show_bookmarks_bar;
        let active_index = self.active_tab_index();
        let tab_infos: Vec<(Arc<str>, Page)> = self
            .tabs
            .borrow()
            .iter()
            .map(|t| (t.title.clone(), t.page))
            .collect();
        let active_page = tab_infos
            .get(active_index)
            .map(|(_, p)| *p)
            .unwrap_or(Page::NewTab);
        let active_error = self
            .tabs
            .borrow()
            .get(active_index)
            .and_then(|tab| tab.error.clone());
        let (can_back, can_forward) = if active_page == Page::Web {
            self.tabs
                .borrow()
                .get(active_index)
                .map(|tab| {
                    if tab.error.is_some() {
                        (tab.webview.can_go_back(), false)
                    } else {
                        (tab.webview.can_go_back(), tab.webview.can_go_forward())
                    }
                })
                .unwrap_or((false, false))
        } else {
            (false, false)
        };
        let bookmarks = self.persisted.borrow().bookmarks.clone();
        let history = if active_page == Page::History {
            self.persisted.borrow().history.clone()
        } else {
            Vec::new()
        };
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
        let liquid_visible = if active_page == Page::Web && active_error.is_none() {
            Rect::from_min_max(full.min, Pos2::new(full.max.x, full.min.y + top_h))
        } else {
            full
        };
        liquid::paint(
            &ctx.layer_painter(LayerId::background()),
            full,
            liquid_visible,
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
        for (index, (title, _)) in tab_infos.iter().enumerate() {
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
        if chrome.focus_location_requested {
            let id = Id::new("location");
            ctx.memory_mut(|mem| mem.request_focus(id));
            let len = chrome.location.chars().count();
            let mut state = TextEdit::load_state(&ctx, id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(len))));
            TextEdit::store_state(&ctx, id, state);
            chrome.focus_location_requested = false;
        }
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
        let clicking_suggestions = ctx.input(|i| {
            (i.pointer.primary_down() || i.pointer.primary_clicked())
                && i.pointer.latest_pos().is_some_and(|pos| {
                    chrome
                        .suggestion_rect
                        .is_some_and(|rect| rect.contains(pos))
                })
        });
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        let lost = field.lost_focus();
        if enter {
            commands.push(Command::Navigate(chrome.location.clone()));
            chrome.suggestions.clear();
            chrome.suggestion_rect = None;
        } else if lost && !clicking_suggestions {
            chrome.location_dirty = false;
            chrome.suggestions.clear();
            chrome.suggestion_rect = None;
            chrome.location = if active_page == Page::Web {
                current_url.clone()
            } else if active_page == Page::NewTab {
                String::new()
            } else {
                active_page.address().to_string()
            };
        }
        if chrome.location_dirty && (field.has_focus() || clicking_suggestions) {
            let persisted = self.persisted.borrow();
            chrome.suggestions.refresh(
                &chrome.location,
                &persisted.bookmarks,
                &persisted.history,
                8,
            );
        } else {
            chrome.suggestions.clear();
            chrome.suggestion_rect = None;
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
            let elapsed = start.elapsed().as_secs_f32();
            let p = elapsed / 0.8;
            if p >= 1.0 {
                chrome.sweep_start = None;
            } else {
                if liquid::still() {
                    // Let the one-shot loading sweep settle even when the
                    // continuous animation loop is frozen for captures.
                    ctx.request_repaint_after(std::time::Duration::from_secs_f32(
                        (0.8 - elapsed).max(0.001),
                    ));
                }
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
        let shield_btn_rect = btn(rx);
        if ib_button(ui, shield_btn_rect, &pal, Icon::Shield, true, 18.0).clicked() {
            chrome.shield_open = !chrome.shield_open;
            chrome.menu_open = false;
        }
        rx += 38.0;
        let menu_btn_rect = btn(rx);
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
            if let Some(error) = &active_error {
                self.draw_error_page(ui, content_rect, &pal, error, can_back, &mut commands);
            } else {
                self.paint_webview(&ctx, content_rect);
            }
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
        if !chrome.suggestions.items().is_empty()
            && !chrome.menu_open
            && !chrome.shield_open
            && !chrome.find_open
        {
            chrome.suggestion_rect =
                self.draw_suggestion_pop(&ctx, &pal, &mut chrome, &mut commands, omni_rect);
        } else {
            chrome.suggestion_rect = None;
        }
        if chrome.menu_open {
            let menu_rect_opt = self.draw_menu_pop(&ctx, &pal, &mut chrome, &mut commands, top_h);
            chrome.menu_rect = if chrome.menu_open {
                menu_rect_opt
            } else {
                None
            };
        } else {
            chrome.menu_rect = None;
        }
        if chrome.shield_open {
            let shield_rect_opt =
                self.draw_shield_pop(&ctx, &pal, &mut chrome, &mut commands, top_h);
            chrome.shield_rect = if chrome.shield_open {
                shield_rect_opt
            } else {
                None
            };
        } else {
            chrome.shield_rect = None;
        }
        if chrome.find_open {
            let find_rect_opt = self.draw_find_pop(
                &ctx,
                &pal,
                &mut chrome,
                &mut commands,
                top_h,
                active_page,
                &bookmarks,
                &history,
            );
            chrome.find_rect = if chrome.find_open {
                find_rect_opt
            } else {
                None
            };
        } else {
            chrome.find_rect = None;
            chrome.focus_find_requested = false;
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
                && !chrome.menu_rect.map(|r| r.contains(pos)).unwrap_or(false)
            {
                chrome.menu_open = false;
                chrome.menu_rect = None;
            }
            if chrome.shield_open
                && !shield_btn_rect.contains(pos)
                && !chrome.shield_rect.map(|r| r.contains(pos)).unwrap_or(false)
            {
                chrome.shield_open = false;
                chrome.shield_rect = None;
            }
        }

        *self.chrome.borrow_mut() = chrome;
        commands
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_error_page(
        &self,
        ui: &mut egui::Ui,
        rect: Rect,
        pal: &Palette,
        error: &PageError,
        can_back: bool,
        commands: &mut Vec<Command>,
    ) {
        let painter = ui.painter().with_clip_rect(rect);
        let card_w = (rect.width() - 24.0).min(620.0).max(10.0);
        let inner_w = (card_w - 52.0).max(10.0);
        let lh = |size: f32| size * 1.45;
        let heading = error.heading();
        let url_text = fit_text(&painter, &error.url, outfit(13.0, 400), inner_w);
        let message = error.message();
        let message_galley = painter.layout(message, outfit(14.0, 400), pal.dim, inner_w);
        let message_h = message_galley.size().y;
        let button_h = 34.0f32;
        let extra_button_h = if error.http_fallback().is_some() {
            button_h + 10.0
        } else {
            0.0
        };
        let card_h = 28.0
            + lh(27.0)
            + 10.0
            + lh(13.0)
            + 14.0
            + message_h
            + 22.0
            + button_h
            + extra_button_h
            + 28.0;
        let top = (rect.min.y + (rect.height() - card_h) / 2.0).max(rect.min.y + 28.0);
        let card_rect = Rect::from_min_size(
            Pos2::new(rect.min.x + (rect.width() - card_w) / 2.0, top),
            Vec2::new(card_w, card_h),
        );
        glass_surface(&painter, card_rect, 26.0, pal.glass, pal);
        let ix = card_rect.left() + 26.0;
        let mut y = card_rect.top() + 28.0;
        left_text(
            &painter,
            Pos2::new(ix, y + lh(27.0) / 2.0),
            heading,
            outfit(27.0, 500),
            pal.text,
        );
        y += lh(27.0) + 10.0;
        left_text(
            &painter,
            Pos2::new(ix, y + lh(13.0) / 2.0),
            &url_text,
            outfit(13.0, 400),
            pal.dim,
        );
        y += lh(13.0) + 14.0;
        painter.galley(Pos2::new(ix, y), message_galley, pal.dim);
        y += message_h + 22.0;

        let btn_font = outfit(14.0, 500);
        let primary_label = error.action_label();
        let primary_w = measure(&painter, primary_label, btn_font.clone()) + 36.0;
        let primary_rect = Rect::from_min_size(Pos2::new(ix, y), Vec2::new(primary_w, button_h));
        let primary_resp = ui.allocate_rect(primary_rect, Sense::click());
        let primary_fill = if primary_resp.hovered() {
            lerp_color(pal.vio, Color32::from_rgb(255, 255, 255), 0.12)
        } else {
            pal.vio
        };
        rounded_fill(&painter, primary_rect, 10.0, primary_fill);
        centred_text(
            &painter,
            primary_rect.center(),
            primary_label,
            btn_font.clone(),
            pal.ink,
        );
        if primary_resp.clicked() {
            commands.push(Command::ErrorRetry);
        }

        let back_label = "Back";
        let back_w = measure(&painter, back_label, btn_font.clone()) + 36.0;
        let back_rect = Rect::from_min_size(
            Pos2::new(primary_rect.right() + 10.0, y),
            Vec2::new(back_w, button_h),
        );
        let back_resp = ui.allocate_rect(back_rect, Sense::click());
        let back_fill = if can_back && back_resp.hovered() {
            lerp_color(pal.select_bg, pal.text, 0.08)
        } else {
            pal.select_bg
        };
        rounded_fill(&painter, back_rect, 10.0, back_fill);
        rounded_stroke(
            &painter,
            back_rect,
            10.0,
            Stroke::new(
                1.0_f32,
                if can_back {
                    pal.line
                } else {
                    with_alpha(pal.line, 96)
                },
            ),
        );
        centred_text(
            &painter,
            back_rect.center(),
            back_label,
            btn_font,
            if can_back {
                pal.text
            } else {
                with_alpha(pal.text, 82)
            },
        );
        if can_back && back_resp.clicked() {
            commands.push(Command::ErrorBack);
        }

        if error.http_fallback().is_some() {
            let label = "Open insecure HTTP once";
            let font = outfit(14.0, 500);
            let width = (measure(&painter, label, font.clone()) + 36.0).min(inner_w);
            let insecure_rect = Rect::from_min_size(
                Pos2::new(ix, y + button_h + 10.0),
                Vec2::new(width, button_h),
            );
            let response = ui.allocate_rect(insecure_rect, Sense::click());
            let fill = if response.hovered() {
                pal.raise
            } else {
                pal.select_bg
            };
            rounded_fill(&painter, insecure_rect, 10.0, fill);
            rounded_stroke(
                &painter,
                insecure_rect,
                10.0,
                Stroke::new(1.0_f32, pal.dawn),
            );
            centred_text(&painter, insecure_rect.center(), label, font, pal.dawn);
            if response.clicked() {
                commands.push(Command::ErrorContinueHttp);
            }
        }
    }

    fn paint_webview(&self, ctx: &egui::Context, rect: Rect) {
        let scale = ctx.pixels_per_point();
        let size = Size2D::<f32, DeviceIndependentPixel>::new(rect.width(), rect.height())
            * Scale::<f32, DeviceIndependentPixel, DevicePixel>::new(scale);
        let target = PhysicalSize::new(size.width.max(1.0) as u32, size.height.max(1.0) as u32);
        let index = self.active_tab_index();
        let paint_job = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.get_mut(index).map(|tab| {
                let size_changed = tab.size != (target.width, target.height);
                let needs_paint = tab.needs_paint || size_changed;
                if needs_paint {
                    tab.needs_paint = false;
                    if size_changed {
                        tab.size = (target.width, target.height);
                    }
                }
                let resize_to = if size_changed { Some(target) } else { None };
                (tab.webview.clone(), tab.zoom, resize_to, needs_paint)
            })
        };
        if let Some((webview, zoom, resize_to, needs_paint)) = paint_job {
            if let Some(new_size) = resize_to {
                webview.resize(new_size);
            }
            if (zoom - 1.0).abs() > 0.001 && (webview.page_zoom() - zoom).abs() > 0.001 {
                webview.set_page_zoom(zoom);
            }
            if needs_paint {
                self.offscreen
                    .make_current()
                    .expect("offscreen context current");
                webview.paint();
                self.frames_painted.set(self.frames_painted.get() + 1);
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
        if chrome.focus_search_requested {
            ui.ctx()
                .memory_mut(|mem| mem.request_focus(Id::new("bigsearch")));
            chrome.focus_search_requested = false;
        }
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
            self.downloads.records()
        } else {
            Vec::new()
        };
        let rows_h = match page {
            Page::Settings => 53.0 + 53.0 + 62.0 + 62.0,
            Page::About => {
                let text = about_text();
                painter
                    .layout(text, outfit(14.0, 400), pal.dim, inner_w)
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
                let (light_now, marks_now, restore_now, search_engine) = {
                    let p = self.persisted.borrow();
                    (
                        p.light_theme,
                        p.show_bookmarks_bar,
                        p.restore_tabs,
                        p.search_engine.clone(),
                    )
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
                // Search engine
                let row2 = Rect::from_min_size(Pos2::new(ix, y), Vec2::new(inner_w, row_h));
                left_text(
                    &painter,
                    Pos2::new(ix + 4.0, row2.center().y),
                    "Search engine",
                    outfit(14.0, 400),
                    pal.text,
                );
                let engine_label = url_util::search_engine_label(&search_engine);
                let sel_w = measure(&painter, engine_label, outfit(14.0, 400)) + 42.0;
                let sel = Rect::from_min_size(
                    Pos2::new(row2.right() - 4.0 - sel_w, row2.center().y - 14.0),
                    Vec2::new(sel_w, 28.0),
                );
                paint_select(&painter, sel, engine_label, pal);
                if let Some(v) = vis_rect(sel, rect) {
                    if ui.allocate_rect(v, Sense::click()).clicked() {
                        commands.push(Command::CycleSearchEngine);
                    }
                }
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
                        restore_now,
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
                                commands.push(Command::ToggleRestoreTabs);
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
                let text = about_text();
                let galley = painter.layout(text, outfit(14.0, 400), pal.dim, inner_w);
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
                if !history.is_empty() {
                    let title_y = card_rect.top() + 28.0 + lh(27.0) / 2.0;
                    let title_w = measure(&painter, page.title(), outfit(27.0, 500));
                    let clear_w = measure(&painter, "Clear history", outfit(14.0, 400)) + 42.0;
                    if inner_w >= title_w + clear_w + 16.0 {
                        let clear_rect = Rect::from_min_size(
                            Pos2::new(ix + inner_w - 4.0 - clear_w, title_y - 14.0),
                            Vec2::new(clear_w, 28.0),
                        );
                        paint_select(&painter, clear_rect, "Clear history", pal);
                        if let Some(v) = vis_rect(clear_rect, rect) {
                            if ui.allocate_rect(v, Sense::click()).clicked() {
                                commands.push(Command::ClearHistory);
                            }
                        }
                    }
                }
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
                        let avail = (row.right() - 4.0 - 66.0 - tx).max(0.0);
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
                        let (action_label, action_colour, action_command) =
                            match record.status.as_str() {
                                "downloading" => (
                                    "Cancel",
                                    pal.vio,
                                    Some(Command::CancelDownload(record.path.clone())),
                                ),
                                "cancelling..." => (
                                    "Remove",
                                    pal.dim,
                                    Some(Command::RemoveDownload(record.path.clone())),
                                ),
                                _ => (
                                    "Remove",
                                    pal.dim,
                                    Some(Command::RemoveDownload(record.path.clone())),
                                ),
                            };
                        let action_font = outfit(13.0, 400);
                        let action_w = measure(&painter, action_label, action_font.clone());
                        painter.text(
                            Pos2::new(row.right() - 4.0, row.center().y),
                            Align2::RIGHT_CENTER,
                            action_label,
                            action_font,
                            action_colour,
                        );
                        if let Some(cmd) = action_command {
                            let action_rect = Rect::from_min_size(
                                Pos2::new(
                                    row.right() - 4.0 - action_w - 6.0,
                                    row.center().y - 13.0,
                                ),
                                Vec2::new(action_w + 12.0, 26.0),
                            );
                            if let Some(v) = vis_rect(action_rect, rect) {
                                if ui.allocate_rect(v, Sense::click()).clicked() {
                                    commands.push(cmd);
                                }
                            }
                        }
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

    fn draw_suggestion_pop(
        &self,
        ctx: &egui::Context,
        pal: &Palette,
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
        anchor: Rect,
    ) -> Option<Rect> {
        let items = chrome.suggestions.items().to_vec();
        let selected = chrome.suggestions.selected();
        let width = anchor.width().max(220.0).min(ctx.content_rect().width());
        let left = anchor.left().min(ctx.content_rect().right() - width);
        let row_h = 44.0_f32;
        let height = items.len() as f32 * row_h + 12.0;
        let mut result = None;
        let mut chosen = None;
        egui::Area::new(Id::new("fenovia-suggestions"))
            .order(Order::Foreground)
            .fixed_pos(Pos2::new(left, anchor.bottom() + 4.0))
            .constrain(false)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
                glass_surface(ui.painter(), rect, 15.0, pal.pop, pal);
                for (i, item) in items.iter().enumerate() {
                    let row = Rect::from_min_size(
                        Pos2::new(rect.left() + 6.0, rect.top() + 6.0 + i as f32 * row_h),
                        Vec2::new(width - 12.0, row_h),
                    );
                    let response = ui.allocate_rect(row, Sense::click());
                    let painter = ui.painter();
                    if response.hovered() || selected == Some(i) {
                        rounded_fill(painter, row, 10.0, pal.raise);
                    }
                    let text_width = (row.width() - 24.0).max(1.0);
                    let title = fit_text(painter, &item.title, outfit(14.0, 500), text_width);
                    let url = fit_text(painter, &item.url, outfit(12.0, 400), text_width);
                    left_text(
                        painter,
                        Pos2::new(row.left() + 12.0, row.top() + 12.0),
                        &title,
                        outfit(14.0, 500),
                        pal.text,
                    );
                    left_text(
                        painter,
                        Pos2::new(row.left() + 12.0, row.top() + 31.0),
                        &url,
                        outfit(12.0, 400),
                        pal.dim,
                    );
                    if response.clicked() {
                        chosen = Some(item.url.clone());
                    }
                }
                result = Some(rect);
            });
        if let Some(url) = chosen {
            chrome.suggestions.clear();
            commands.push(Command::Navigate(url));
            return None;
        }
        result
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
                            chrome.focus_find_requested = true;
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
        let labels = ["Block trackers", "Block page cookies", "Upgrade to HTTPS"];
        let blocked = self.blocked.get();
        let pop_w = 270.0f32;
        let pop_h = 8.0 + 34.0 + 3.0 * 45.0 + 8.0 + if blocked > 0 { 24.0 } else { 0.0 };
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
                if blocked > 0 {
                    ui.painter().line_segment(
                        [Pos2::new(ix, y + 0.5), Pos2::new(ix + iw, y + 0.5)],
                        Stroke::new(1.0_f32, pal.line),
                    );
                    left_text(
                        ui.painter(),
                        Pos2::new(ix + 10.0, y + 12.0),
                        &format!("{blocked} tracker requests blocked"),
                        outfit(12.0, 400),
                        pal.dim,
                    );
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
    ) -> Option<Rect> {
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
                    let engine =
                        url_util::search_engine_label(&self.persisted.borrow().search_engine);
                    hay.push_str(&format!(
                        "Settings Appearance Dark Light Search engine {engine} Show bookmarks bar Below the address bar Restore tabs on start Reopen your last session"
                    ));
                }
                Page::About => {
                    hay.push_str(
                        "About Fenovia Fenovia Browser Pages are rendered by the Servo engine",
                    );
                }
                Page::Downloads => {
                    hay.push_str("Downloads");
                    for d in self.downloads.records() {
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
        if chrome.focus_find_requested {
            ctx.memory_mut(|mem| mem.request_focus(Id::new("findinput")));
            chrome.focus_find_requested = false;
        }
        let mut result = None;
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
                    chrome.focus_find_requested = true;
                    ctx.request_repaint();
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
                    chrome.focus_find_requested = false;
                    chrome.find_rect = None;
                }
                result = Some(pop_rect);
            });
        result
    }
}

enum App {
    Initial { waker: Waker, starts: Vec<String> },
    Running(Rc<AppState>),
}

impl ApplicationHandler<WakerEvent> for App {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let App::Initial { waker, starts } = self else {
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

        let repaint_waker = std::sync::Arc::new(std::sync::Mutex::new((*waker).clone()));
        let repaint_state = std::sync::Arc::new((
            std::sync::Mutex::new(None::<std::time::Instant>),
            std::sync::Condvar::new(),
        ));
        {
            let thread_state = std::sync::Arc::clone(&repaint_state);
            let thread_waker = std::sync::Arc::clone(&repaint_waker);
            let _ = std::thread::Builder::new()
                .name("fenovia-repaint".to_string())
                .spawn(move || loop {
                    {
                        let (lock, cv) = &*thread_state;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            match *guard {
                                Some(due) => {
                                    let now = std::time::Instant::now();
                                    if due <= now {
                                        *guard = None;
                                        break;
                                    }
                                    let wait = due.duration_since(now);
                                    let (next, _) = cv
                                        .wait_timeout(guard, wait)
                                        .unwrap_or_else(|e| e.into_inner());
                                    guard = next;
                                }
                                None => {
                                    guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                                }
                            }
                        }
                    }
                    let waker = thread_waker.lock().unwrap_or_else(|e| e.into_inner());
                    waker.wake();
                });
        }
        {
            let callback_state = std::sync::Arc::clone(&repaint_state);
            egui.egui_ctx.set_request_repaint_callback(move |info| {
                let due = std::time::Instant::now() + info.delay;
                let (lock, cv) = &*callback_state;
                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                let should_set = match *guard {
                    Some(current) => due < current,
                    None => true,
                };
                if should_set {
                    *guard = Some(due);
                    cv.notify_one();
                }
            });
        }

        let dl_waker = std::sync::Arc::new(std::sync::Mutex::new((*waker).clone()));
        let (cookie_sender, cookie_requests) = std::sync::mpsc::channel();
        let cookie_waker = std::sync::Mutex::new((*waker).clone());
        let servo = ServoBuilder::default()
            .event_loop_waker(Box::new(waker.clone()))
            .build();
        servo.setup_logging();

        let mut persisted = load_persisted();
        let downloads = downloads::DownloadManager::new(
            storage::downloads_dir(),
            persisted.downloads.clone(),
            move || {
                if let Ok(waker) = dl_waker.lock() {
                    waker.wake();
                }
            },
        )
        .with_cookies(move |url| {
            let wake = || {
                if let Ok(waker) = cookie_waker.lock() {
                    waker.wake();
                }
            };
            downloads::ask_for_cookies(&cookie_sender, wake, url)
        });
        let recovered = downloads.records();
        if persisted.downloads != recovered {
            persisted.downloads = recovered;
            save_persisted(&persisted);
        }

        let user_content = Rc::new(UserContentManager::new(&servo));
        let filters = filters::FilterList::load_user_file(
            &storage::state_path().with_file_name("filters.txt"),
        );
        let state = Rc::new(AppState {
            window,
            servo,
            offscreen,
            downloads,
            cookie_requests,
            filters,
            egui: RefCell::new(egui),
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            chrome: RefCell::new(Chrome {
                toolbar_height: 128.0,
                ..Default::default()
            }),
            persisted: RefCell::new(persisted),
            modifiers: Cell::new(ModifiersState::empty()),
            cursor: Cell::new(PhysicalPosition::new(0.0, 0.0)),
            user_content,
            cookie_script: RefCell::new(None),
            blocked: Cell::new(0),
            closed: Cell::new(false),
            window_focused: Cell::new(true),
            occluded: Cell::new(false),
            pressed_web: Cell::new(None),
            pointer_in_page: Cell::new(false),
            ime_composing: Cell::new(false),
            frames_drawn: Cell::new(0),
            frames_painted: Cell::new(0),
            frames_ready_active: Cell::new(0),
            frames_ready_ignored: Cell::new(0),
            stats_next: Cell::new(None),
            test_error_injected: Cell::new(false),
        });
        state
            .servo
            .set_delegate(Rc::new(GlobalDelegate(Rc::as_ptr(&state))));
        state.apply_shield();

        let (restore_tabs, search_engine) = {
            let persisted = state.persisted.borrow();
            (persisted.restore_tabs, persisted.search_engine.clone())
        };

        if starts.is_empty() {
            // Restore the previous session when launched bare.
            let (session, session_active) = {
                let persisted = state.persisted.borrow();
                (persisted.session.clone(), persisted.session_active)
            };
            if !restore_tabs || session.is_empty() {
                state.new_tab(Page::NewTab, None);
            } else {
                for entry in &session {
                    match Page::from_address(entry) {
                        Some(page) => state.new_tab(page, None),
                        None => state.new_tab(Page::Web, Url::parse(entry).ok()),
                    }
                }
                state.active.set(session_active.min(session.len() - 1));
                let restored_page = state.active_page();
                {
                    let mut chrome = state.chrome.borrow_mut();
                    chrome.location_dirty = false;
                    chrome.suggestions.clear();
                    chrome.suggestion_rect = None;
                    chrome.location_focused = false;
                    chrome.menu_open = false;
                    chrome.shield_open = false;
                    chrome.find_open = false;
                    chrome.focus_find_requested = false;
                    chrome.focus_location_requested = false;
                    chrome.focus_search_requested = restored_page == Page::NewTab;
                    chrome.menu_rect = None;
                    chrome.shield_rect = None;
                    chrome.find_rect = None;
                }
                state.sync_chrome_location();
            }
        } else {
            for entry in starts.iter() {
                let address = url_util::normalize_address(entry.as_str(), &search_engine);
                if url_util::is_download_url(&address) {
                    state.new_tab(Page::Downloads, None);
                    state.start_download(&address);
                } else {
                    match Page::from_address(&address) {
                        Some(page) => state.new_tab(page, None),
                        None => state.new_tab(Page::Web, Url::parse(&address).ok()),
                    }
                }
            }
        }
        state.sync_webview_focus();
        state.update_window_title();
        state.save_session();
        *self = App::Running(state);
    }

    fn user_event(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop, _event: WakerEvent) {
        if let App::Running(state) = self {
            state.answer_cookie_requests();
            state.servo.spin_event_loop();
            state.sync_downloads();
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

        if let WindowEvent::Resized(new_size) = &event {
            let new_size = *new_size;
            if new_size.width > 0 && new_size.height > 0 {
                state.offscreen.parent_context().resize(new_size);
                state.offscreen.resize(new_size);
            }
            {
                let mut tabs = state.tabs.borrow_mut();
                for tab in tabs.iter_mut() {
                    tab.needs_paint = true;
                }
            }
            state.sync_webview_focus();
            state.window.request_redraw();
        }
        if let WindowEvent::ScaleFactorChanged { scale_factor, .. } = &event {
            let new_scale =
                Scale::<f32, DeviceIndependentPixel, DevicePixel>::new(*scale_factor as f32);
            let webviews: Vec<WebView> = {
                let mut tabs = state.tabs.borrow_mut();
                tabs.iter_mut()
                    .map(|tab| {
                        tab.needs_paint = true;
                        tab.webview.clone()
                    })
                    .collect()
            };
            for webview in webviews {
                webview.set_hidpi_scale_factor(new_scale);
            }
            state.window.request_redraw();
        }
        if event == WindowEvent::RedrawRequested {
            state.paint_frame();
            if state.closed.get() {
                state.save_session();
                event_loop.exit();
            }
            return;
        }
        if event == WindowEvent::CloseRequested {
            state.save_session();
            event_loop.exit();
            return;
        }

        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                state.cursor.set(*position);
                // egui always sees moves (hover states); page sees them below chrome.
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
                let active_web = state.active_web_content();
                let scale = state.window.scale_factor() as f32;
                let over_chrome = state.cursor_over_chrome_or_popup(*position, scale);
                if active_web && !over_chrome {
                    state.pointer_in_page.set(true);
                    let toolbar_height = state.chrome.borrow().toolbar_height;
                    state.send_mouse_move(*position, toolbar_height, scale);
                } else if state.pointer_in_page.replace(false) && active_web {
                    state.with_active_webview(|webview| {
                        webview.notify_input_event(InputEvent::MouseLeftViewport(
                            MouseLeftViewportEvent::default(),
                        ))
                    });
                }
                state.window.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => {
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
                state.pointer_in_page.set(false);
                if state.active_web_content() {
                    state.with_active_webview(|webview| {
                        webview.notify_input_event(InputEvent::MouseLeftViewport(
                            MouseLeftViewportEvent::default(),
                        ))
                    });
                }
            }
            WindowEvent::MouseInput {
                state: element_state,
                button,
                ..
            } => {
                let response = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
                if response.repaint {
                    state.window.request_redraw();
                }
                let cursor = state.cursor.get();
                let scale = state.window.scale_factor() as f32;
                let over_chrome = state.cursor_over_chrome_or_popup(cursor, scale);
                match element_state {
                    ElementState::Pressed => {
                        if state.active_web_content() && !over_chrome {
                            {
                                let mut chrome = state.chrome.borrow_mut();
                                chrome.location_focused = false;
                                chrome.location_dirty = false;
                                chrome.suggestions.clear();
                                chrome.suggestion_rect = None;
                                chrome.focus_find_requested = false;
                                chrome.focus_location_requested = false;
                                chrome.focus_search_requested = false;
                            }
                            state.surrender_focus(&["location", "bigsearch", "findinput"]);
                            state.sync_chrome_location();
                            let mouse_button = servo_mouse_button(*button);
                            let toolbar_height = state.chrome.borrow().toolbar_height;
                            let point: DevicePoint = Point2D::new(
                                cursor.x as f32,
                                cursor.y as f32 - toolbar_height * scale,
                            );
                            if let Some(webview) = state.active_webview() {
                                webview.notify_input_event(InputEvent::MouseButton(
                                    MouseButtonEvent::new(
                                        MouseButtonAction::Down,
                                        mouse_button,
                                        point.into(),
                                    ),
                                ));
                                state.pressed_web.set(Some((webview.id(), mouse_button)));
                            } else {
                                state.pressed_web.set(None);
                            }
                        } else {
                            state.pressed_web.set(None);
                        }
                    }
                    ElementState::Released => {
                        if let Some((id, mouse_button)) = state.pressed_web.take() {
                            let webview = {
                                let tabs = state.tabs.borrow();
                                tabs.iter()
                                    .find(|tab| tab.id == id)
                                    .map(|tab| tab.webview.clone())
                            };
                            if let Some(webview) = webview {
                                let toolbar_height = state.chrome.borrow().toolbar_height;
                                let point: DevicePoint = Point2D::new(
                                    cursor.x as f32,
                                    cursor.y as f32 - toolbar_height * scale,
                                );
                                webview.notify_input_event(InputEvent::MouseButton(
                                    MouseButtonEvent::new(
                                        MouseButtonAction::Up,
                                        mouse_button,
                                        point.into(),
                                    ),
                                ));
                            }
                        }
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let active_page = state.active_page();
                let active_web = state.active_web_content();
                let cursor = state.cursor.get();
                let scale = state.window.scale_factor() as f32;
                let over_chrome = state.cursor_over_chrome_or_popup(cursor, scale);
                if over_chrome || !active_web {
                    let _ = state
                        .egui
                        .borrow_mut()
                        .on_window_event(&state.window, &event);
                }
                if active_page != Page::Web {
                    if !over_chrome {
                        let dy = match delta {
                            MouseScrollDelta::LineDelta(_, dy) => *dy * 76.0,
                            MouseScrollDelta::PixelDelta(d) => d.y as f32,
                        };
                        let mut c = state.chrome.borrow_mut();
                        c.page_scroll = (c.page_scroll - dy).max(0.0);
                    }
                } else if active_web && !over_chrome {
                    let (delta_x, delta_y, mode) = match delta {
                        MouseScrollDelta::LineDelta(dx, dy) => {
                            ((dx * 76.0) as f64, (dy * 76.0) as f64, WheelMode::DeltaLine)
                        }
                        MouseScrollDelta::PixelDelta(delta) => {
                            (delta.x, delta.y, WheelMode::DeltaPixel)
                        }
                    };
                    let toolbar_height = state.chrome.borrow().toolbar_height;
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
            WindowEvent::Focused(focused) => {
                state.window_focused.set(*focused);
                if !*focused {
                    state.pressed_web.set(None);
                    state.ime_composing.set(false);
                }
                state.sync_webview_focus();
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
                state.window.request_redraw();
            }
            WindowEvent::Occluded(occluded) => {
                state.occluded.set(*occluded);
                state.sync_webview_focus();
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
                if !*occluded {
                    state.window.request_redraw();
                }
                return;
            }
            WindowEvent::KeyboardInput {
                event: key_event, ..
            } => {
                let active_web = state.active_web_content();
                let (location_focused, menu_open, shield_open, find_open) = {
                    let chrome = state.chrome.borrow();
                    (
                        chrome.location_focused,
                        chrome.menu_open,
                        chrome.shield_open,
                        chrome.find_open,
                    )
                };
                let egui_wants_keyboard = state.egui_wants_keyboard();
                let escape_pressed = key_event.state == ElementState::Pressed
                    && matches!(
                        key_event.logical_key,
                        winit::keyboard::Key::Named(winit::keyboard::NamedKey::Escape)
                    );
                let browser_overlay = menu_open || shield_open || find_open || location_focused;
                let mods = state.modifiers.get();
                if location_focused
                    && !menu_open
                    && !shield_open
                    && !find_open
                    && key_event.state == ElementState::Pressed
                    && !mods.shift_key()
                    && !mods.control_key()
                    && !mods.alt_key()
                    && !mods.super_key()
                    && !state.ime_composing.get()
                {
                    use winit::keyboard::{Key as WinitKey, NamedKey};
                    let mut selected_url = None;
                    let handled = {
                        let mut chrome = state.chrome.borrow_mut();
                        if chrome.suggestions.items().is_empty() {
                            false
                        } else {
                            match key_event.logical_key {
                                WinitKey::Named(NamedKey::ArrowDown) => {
                                    chrome.suggestions.cycle(1);
                                    true
                                }
                                WinitKey::Named(NamedKey::ArrowUp) => {
                                    chrome.suggestions.cycle(-1);
                                    true
                                }
                                WinitKey::Named(NamedKey::Escape) => {
                                    chrome.suggestions.dismiss();
                                    chrome.suggestion_rect = None;
                                    true
                                }
                                WinitKey::Named(NamedKey::Enter) => {
                                    selected_url =
                                        chrome.suggestions.selected_url().map(str::to_owned);
                                    selected_url.is_some()
                                }
                                _ => false,
                            }
                        }
                    };
                    if handled {
                        if let Some(url) = selected_url {
                            state.apply(Command::Navigate(url));
                        }
                        state.window.request_redraw();
                        return;
                    }
                }
                let bare_escape = escape_pressed
                    && !mods.shift_key()
                    && !mods.control_key()
                    && !mods.alt_key()
                    && !mods.super_key();
                let forward_escape =
                    escape_pressed && !browser_overlay && !egui_wants_keyboard && active_web;
                let escape_to_egui =
                    bare_escape && active_web && egui_wants_keyboard && !browser_overlay;
                if !forward_escape && !escape_to_egui {
                    if let Some(shortcut) = shortcuts::from_winit(key_event, state.modifiers.get())
                    {
                        if key_event.repeat && !shortcuts::is_repeatable(shortcut) {
                            return;
                        }
                        state.handle_shortcut(shortcut);
                        state.window.request_redraw();
                        return;
                    }
                }
                let egui_owns = !active_web || egui_wants_keyboard || browser_overlay;
                if egui_owns {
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
            WindowEvent::Ime(ime) => {
                let _ = state
                    .egui
                    .borrow_mut()
                    .on_window_event(&state.window, &event);
                let active_web = state.active_web_content();
                let egui_wants_keyboard = state.egui_wants_keyboard();
                let (location_focused, menu_open, shield_open, find_open) = {
                    let chrome = state.chrome.borrow();
                    (
                        chrome.location_focused,
                        chrome.menu_open,
                        chrome.shield_open,
                        chrome.find_open,
                    )
                };
                if active_web
                    && !egui_wants_keyboard
                    && !location_focused
                    && !menu_open
                    && !shield_open
                    && !find_open
                {
                    let servo_event = match ime {
                        winit::event::Ime::Preedit(text, _) => {
                            if text.is_empty() {
                                if state.ime_composing.replace(false) {
                                    Some(ImeEvent::Composition(CompositionEvent {
                                        state: CompositionState::End,
                                        data: String::new(),
                                    }))
                                } else {
                                    None
                                }
                            } else {
                                let composition_state = if state.ime_composing.get() {
                                    CompositionState::Update
                                } else {
                                    state.ime_composing.set(true);
                                    CompositionState::Start
                                };
                                Some(ImeEvent::Composition(CompositionEvent {
                                    state: composition_state,
                                    data: text.clone(),
                                }))
                            }
                        }
                        winit::event::Ime::Commit(text) => {
                            state.ime_composing.set(false);
                            Some(ImeEvent::Commit(text.clone()))
                        }
                        winit::event::Ime::Disabled => {
                            state.ime_composing.set(false);
                            Some(ImeEvent::Dismissed)
                        }
                        winit::event::Ime::Enabled => None,
                    };
                    if let Some(servo_event) = servo_event {
                        state.with_active_webview(|webview| {
                            webview.notify_input_event(InputEvent::Ime(servo_event))
                        });
                    }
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
        self.frames_drawn.set(self.frames_drawn.get() + 1);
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!(
            "Usage: fenovia [OPTIONS] [URL ...]\n\nOptions:\n  -h, --help       Show this help\n  -V, --version    Print the version\n      --new-tab    Start with a new tab when no URL is given\n\nURLs open in tabs; with no URL the previous session is restored."
        );
        return Ok(());
    }
    if args.iter().any(|arg| arg == "-V" || arg == "--version") {
        println!("fenovia {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut open_new_tab = false;
    let mut starts = Vec::new();
    for arg in args {
        if arg == "--new-tab" {
            open_new_tab = true;
        } else if arg.starts_with('-') {
            continue;
        } else {
            starts.push(arg);
        }
    }
    if open_new_tab && starts.is_empty() {
        starts.push("fenovia://newtab".to_string());
    }
    // Own the profile before any state is read or written by the event loop.
    let _profile_lock = profile_lock::ProfileLock::acquire(&storage::state_path())?;
    let event_loop = EventLoop::with_user_event()
        .build()
        .expect("Failed to create EventLoop");
    let mut app = App::Initial {
        waker: Waker::new(&event_loop),
        starts,
    };
    Ok(event_loop.run_app(&mut app)?)
}
