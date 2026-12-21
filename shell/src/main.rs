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
    MouseLeftViewportEvent, MouseMoveEvent, OffscreenRenderingContext, RenderingContext,
    Servo, ServoBuilder, WebView, WebViewBuilder, WheelDelta, WheelEvent, WheelMode,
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
}

#[derive(Serialize, Deserialize, Clone)]
struct Persisted {
    bookmarks: Vec<(String, String)>,
    history: Vec<(String, String, String)>,
    light_theme: bool,
    show_bookmarks_bar: bool,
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
    shield_trackers: bool,
    shield_cookies: bool,
    shield_https: bool,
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
    ToggleBookmarksBar,
    Find(String),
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
        let address = normalize_address(address);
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
        if changed && url_string.starts_with("http") {
            let title = host_of(&url_string);
            let mut persisted = state.persisted.borrow_mut();
            if persisted.history.first().map(|(_, u, _)| u) != Some(&url_string) {
                persisted
                    .history
                    .insert(0, (title, url_string, clock_now()));
                persisted.history.truncate(200);
                save_persisted(&persisted);
            }
        }
        state.sync_chrome_location();
        state.window.request_redraw();
    }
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
fn draw_logo(painter: &egui::Painter, rect: Rect) {
    let s = rect.width() / 64.0;
    let p = |x: f32, y: f32| Pos2::new(rect.min.x + x * s, rect.min.y + y * s);
    let width = 11.0 * s;
    // Stem + top sweep, violet into ice into dawn.
    let stem = [p(19.0, 55.0), p(19.0, 25.0), p(24.0, 14.0), p(37.0, 11.0)];
    painter.add(egui::Shape::line(
        stem.to_vec(),
        Stroke::new(width, VIO),
    ));
    let sweep = [p(37.0, 11.0), p(46.0, 13.0), p(55.0, 8.0)];
    painter.add(egui::Shape::line(
        sweep.to_vec(),
        Stroke::new(width, ICE),
    ));
    painter.circle_filled(p(55.0, 8.0), width / 2.0, DAWN);
    // Middle bar.
    let bar = [p(19.0, 36.0), p(30.0, 33.0), p(43.0, 33.0)];
    painter.add(egui::Shape::line(bar.to_vec(), Stroke::new(10.0 * s, ICE)));
    painter.circle_filled(p(52.0, 29.0), 4.5 * s, DAWN);
}

/// Liquid background: layered translucent color fields over ink.
fn draw_liquid(painter: &egui::Painter, rect: Rect, light: bool) {
    let pal = palette(light);
    painter.rect_filled(rect, CornerRadius::ZERO, pal.ink);
    let blobs: [(f32, f32, f32, Color32); 5] = [
        (0.78, 0.18, 0.55, Color32::from_rgba_unmultiplied(88, 52, 220, 84)),
        (0.92, 0.55, 0.48, Color32::from_rgba_unmultiplied(30, 80, 230, 74)),
        (0.55, 0.95, 0.50, Color32::from_rgba_unmultiplied(0, 130, 160, 64)),
        (0.08, 0.75, 0.42, Color32::from_rgba_unmultiplied(130, 50, 220, 54)),
        (0.30, 0.10, 0.36, Color32::from_rgba_unmultiplied(20, 60, 170, 58)),
    ];
    for (fx, fy, fr, color) in blobs {
        let center = Pos2::new(
            rect.min.x + rect.width() * fx,
            rect.min.y + rect.height() * fy,
        );
        let radius = rect.width().max(rect.height()) * fr;
        for i in (1..=8).rev() {
            let alpha = (color.a() as u16 * (9 - i) / 8) as u8;
            painter.circle_filled(
                center,
                radius * i as f32 / 8.0,
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
            );
        }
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
}

fn draw_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let stroke = Stroke::new(1.8_f32, color);
    let p = |dx: f32, dy: f32| Pos2::new(c.x + dx, c.y + dy);
    match icon {
        Icon::Back => {
            painter.add(egui::Shape::line(
                vec![p(4.0, -7.0), p(-4.0, 0.0), p(4.0, 7.0)],
                stroke,
            ));
        },
        Icon::Forward => {
            painter.add(egui::Shape::line(
                vec![p(-4.0, -7.0), p(4.0, 0.0), p(-4.0, 7.0)],
                stroke,
            ));
        },
        Icon::Reload => {
            let points: Vec<Pos2> = (0..=20)
                .map(|i| {
                    let a = -0.6 + (i as f32 / 20.0) * std::f32::consts::TAU * 0.82;
                    p(7.0 * a.cos(), 7.0 * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            painter.add(egui::Shape::line(
                vec![p(8.0, -8.0), p(8.0, -2.0), p(2.0, -2.0)],
                stroke,
            ));
        },
        Icon::Home => {
            painter.add(egui::Shape::line(
                vec![
                    p(-8.0, 1.0),
                    p(0.0, -7.0),
                    p(8.0, 1.0),
                    p(8.0, 8.0),
                    p(3.0, 8.0),
                    p(3.0, 2.0),
                    p(-3.0, 2.0),
                    p(-3.0, 8.0),
                    p(-8.0, 8.0),
                    p(-8.0, 1.0),
                ],
                stroke,
            ));
        },
        Icon::History => {
            painter.circle_stroke(c, 8.0, stroke);
            painter.add(egui::Shape::line(
                vec![p(0.0, -4.0), p(0.0, 0.0), p(3.5, 2.0)],
                stroke,
            ));
        },
        Icon::Downloads => {
            painter.add(egui::Shape::line(
                vec![p(0.0, -8.0), p(0.0, 4.0)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![p(-5.0, -1.0), p(0.0, 4.0), p(5.0, -1.0)],
                stroke,
            ));
            painter.add(egui::Shape::line(
                vec![p(-8.0, 8.0), p(8.0, 8.0)],
                stroke,
            ));
        },
        Icon::Shield => {
            painter.add(egui::Shape::line(
                vec![
                    p(0.0, -9.0),
                    p(7.0, -6.0),
                    p(7.0, 1.0),
                    p(0.0, 9.0),
                    p(-7.0, 1.0),
                    p(-7.0, -6.0),
                    p(0.0, -9.0),
                ],
                stroke,
            ));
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

        let mut chrome = self.chrome.borrow_mut();

        // ---- Tab strip ----
        let strip = Panel::top("tabstrip")
            .frame(
                Frame::default()
                    .fill(pal.ink)
                    .inner_margin(Margin::symmetric(12, 6)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    let (logo_rect, _) =
                        ui.allocate_exact_size(Vec2::new(30.0, 30.0), Sense::hover());
                    draw_logo(ui.painter(), logo_rect);
                    ui.add_space(6.0);
                    for (index, (title, _, _, _)) in tab_infos.iter().enumerate() {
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
                                nw: 14,
                                ne: 14,
                                sw: 0,
                                se: 0,
                            })
                            .inner_margin(Margin::symmetric(12, 8));
                        frame.show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let initial = title
                                    .chars()
                                    .next()
                                    .unwrap_or('F')
                                    .to_uppercase()
                                    .to_string();
                                let (fav_rect, _) = ui
                                    .allocate_exact_size(Vec2::new(18.0, 18.0), Sense::hover());
                                ui.painter().circle_filled(fav_rect.center(), 9.0, VIO);
                                ui.painter().text(
                                    fav_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    initial,
                                    FontId::proportional(10.0),
                                    TEXT,
                                );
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
                    }
                    if icon_button(ui, "+", &pal, true).clicked() {
                        commands.push(Command::NewTab);
                    }
                });
            });

        // ---- Toolbar ----
        let toolbar = Panel::top("toolbar")
            .frame(
                Frame::default()
                    .fill(pal.glass)
                    .inner_margin(Margin::symmetric(12, 7)),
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
                    ui.add_space(4.0);
                    let star_color = if bookmarked { DAWN } else { pal.dim };
                    let address_width = (ui.available_width() - 190.0).max(160.0);
                    let field = ui.add_sized(
                        Vec2::new(address_width, 36.0),
                        TextEdit::singleline(&mut chrome.location)
                            .id(Id::new("location"))
                            .hint_text("Search or enter address")
                            .margin(Margin::symmetric(14, 8)),
                    );
                    chrome.location_focused = field.has_focus();
                    if field.changed() {
                        chrome.location_dirty = true;
                    }
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        commands.push(Command::Navigate(chrome.location.clone()));
                    }
                    if ui
                        .add(
                            Button::new(RichText::new("★").size(15.0).color(star_color))
                                .frame(false)
                                .min_size(Vec2::new(32.0, 32.0)),
                        )
                        .clicked()
                    {
                        commands.push(Command::ToggleBookmark);
                    }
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
                    if icon_button(ui, "···", &pal, true).clicked() {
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
                        .fill(pal.glass)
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

        // ---- Popups ----
        if chrome.menu_open {
            self.draw_menu(ctx, &pal, &mut commands);
        }
        if chrome.shield_open {
            self.draw_shield(ctx, &pal, &mut chrome);
        }
        if chrome.find_open {
            self.draw_find(ctx, &pal, &mut chrome, &mut commands);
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
                                .size(58.0)
                                .strong()
                                .color(pal.text),
                        );
                        ui.label(RichText::new(date_line()).size(14.0).color(pal.dim));
                        ui.add_space(22.0);
                        let search = ui.add_sized(
                            Vec2::new(560.0_f32.min(rect.width() - 40.0), 54.0),
                            TextEdit::singleline(&mut chrome.search_text)
                                .id(Id::new("bigsearch"))
                                .hint_text("Search the web")
                                .margin(Margin::symmetric(20, 14)),
                        );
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
                                        .fill(pal.glass)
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
                ui.vertical_centered(|ui| {
                    ui.add_space(28.0);
                    Frame::default()
                        .fill(pal.glass)
                        .stroke(Stroke::new(1.0_f32, LINE))
                        .corner_radius(CornerRadius::same(24))
                        .inner_margin(Margin::symmetric(26, 24))
                        .show(ui, |ui| {
                            ui.set_width(card_width);
                            ui.label(
                                RichText::new(page.title())
                                    .size(26.0)
                                    .color(pal.text),
                            );
                            ui.add_space(10.0);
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
                                    ui.label(
                                        RichText::new(
                                            "No downloads yet. Files you save appear here.",
                                        )
                                        .color(pal.dim),
                                    );
                                },
                                Page::About => {
                                    ui.label(
                                        RichText::new(
                                            "Fenovia Browser 0.4 — the window-way out of Verdvia. \
                                             Native Rust shell, Servo engine in-process, one surface \
                                             shared by you and the Resident.",
                                        )
                                        .color(pal.dim),
                                    );
                                },
                                _ => {},
                            }
                        });
                });
            });
    }

    fn draw_menu(&self, ctx: &egui::Context, pal: &Palette, commands: &mut Vec<Command>) {
        let area = egui::Area::new(Id::new("menu"))
            .order(Order::Foreground)
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-10.0, 96.0));
        area.show(ctx, |ui| {
            Frame::default()
                .fill(pal.glass)
                .stroke(Stroke::new(1.0_f32, LINE))
                .corner_radius(CornerRadius::same(18))
                .inner_margin(Margin::symmetric(8, 8))
                .show(ui, |ui| {
                    ui.set_width(240.0);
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

    fn draw_shield(&self, ctx: &egui::Context, pal: &Palette, chrome: &mut Chrome) {
        let area = egui::Area::new(Id::new("shield"))
            .order(Order::Foreground)
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-10.0, 96.0));
        area.show(ctx, |ui| {
            Frame::default()
                .fill(pal.glass)
                .stroke(Stroke::new(1.0_f32, LINE))
                .corner_radius(CornerRadius::same(18))
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width(250.0);
                    ui.label(
                        RichText::new("Privacy shield")
                            .size(15.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.add_space(6.0);
                    for (label, flag) in [
                        ("Block trackers", &mut chrome.shield_trackers),
                        ("Block third-party cookies", &mut chrome.shield_cookies),
                        ("Upgrade to HTTPS", &mut chrome.shield_https),
                    ] {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(label).color(pal.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.checkbox(flag, "");
                            });
                        });
                        ui.separator();
                    }
                });
        });
    }

    fn draw_find(
        &self,
        ctx: &egui::Context,
        pal: &Palette,
        chrome: &mut Chrome,
        commands: &mut Vec<Command>,
    ) {
        let area = egui::Area::new(Id::new("find"))
            .order(Order::Foreground)
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-14.0, 140.0));
        area.show(ctx, |ui| {
            Frame::default()
                .fill(pal.glass)
                .stroke(Stroke::new(1.0_f32, LINE))
                .corner_radius(CornerRadius::same(18))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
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

        let state = Rc::new(AppState {
            window,
            servo,
            offscreen,
            egui: RefCell::new(egui),
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            chrome: RefCell::new(Chrome {
                shield_trackers: true,
                shield_cookies: true,
                shield_https: true,
                toolbar_height: 128.0,
                ..Default::default()
            }),
            persisted: RefCell::new(load_persisted()),
            modifiers: Cell::new(ModifiersState::empty()),
            cursor: Cell::new(PhysicalPosition::new(0.0, 0.0)),
        });

        if start.is_empty() || start == "fenovia://newtab" {
            state.new_tab(Page::NewTab, None);
        } else {
            let address = normalize_address(start);
            match Page::from_address(&address) {
                Some(page) => state.new_tab(page, None),
                None => state.new_tab(Page::Web, Url::parse(&address).ok()),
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
            || state.chrome.borrow().shield_open;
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
