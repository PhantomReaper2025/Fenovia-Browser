//! Fenovia Browser — native Rust shell embedding the Servo engine.
//!
//! Milestone 1 of the native build: a real browser window. Servo renders
//! and runs the page in-process; mouse, wheel, and keyboard go straight
//! to the engine, so links click, forms type, and pages scroll. The
//! liquid-glass chrome (tabs, address bar, bookmarks) lands on top of
//! this in the next milestone.
//!
//! Window/event-loop structure adapted from Servo's `winit_minimal`
//! example (components/servo/examples, MPL-2.0). See NOTICE.md.

mod keyutils;

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::Rc;

use euclid::{Point2D, Scale};
use servo::{
    DevicePoint, EventLoopWaker, InputEvent, Modifiers, MouseButton as ServoMouseButton,
    MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent,
    RenderingContext, Servo, ServoBuilder, WebView, WebViewBuilder, WheelDelta, WheelEvent,
    WheelMode, WindowRenderingContext,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::EventLoop;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::Window;

fn main() -> Result<(), Box<dyn Error>> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("Failed to install crypto provider");

    let start_url = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "https://servo.org".to_string());
    let start_url = if start_url.contains("://") {
        start_url
    } else {
        format!("https://{start_url}")
    };

    let event_loop = EventLoop::with_user_event()
        .build()
        .expect("Failed to create EventLoop");
    let mut app = App::new(&event_loop, start_url);
    Ok(event_loop.run_app(&mut app)?)
}

struct AppState {
    window: Window,
    servo: Servo,
    rendering_context: Rc<WindowRenderingContext>,
    webview: RefCell<Option<WebView>>,
    modifiers: Cell<ModifiersState>,
    cursor: Cell<PhysicalPosition<f64>>,
}

impl servo::WebViewDelegate for AppState {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.window.request_redraw();
    }

    fn notify_page_title_changed(&self, _webview: WebView, title: Option<String>) {
        let title = title.unwrap_or_else(|| "Fenovia".to_string());
        self.window.set_title(&format!("{title} — Fenovia"));
    }

    fn notify_url_changed(&self, _webview: WebView, url: Url) {
        eprintln!("[fenovia] {url}");
    }
}

enum App {
    Initial { waker: Waker, start_url: String },
    Running(Rc<AppState>),
}

impl App {
    fn new(event_loop: &EventLoop<WakerEvent>, start_url: String) -> Self {
        Self::Initial {
            waker: Waker::new(event_loop),
            start_url,
        }
    }
}

impl ApplicationHandler<WakerEvent> for App {
    fn resumed(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let App::Initial { waker, start_url } = self else {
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

        let rendering_context = Rc::new(
            WindowRenderingContext::new(display_handle, window_handle, window.inner_size())
                .expect("Could not create RenderingContext for window."),
        );
        let _ = rendering_context.make_current();

        let servo = ServoBuilder::default()
            .event_loop_waker(Box::new(waker.clone()))
            .build();
        servo.setup_logging();

        let app_state = Rc::new(AppState {
            window,
            servo,
            rendering_context,
            webview: RefCell::new(None),
            modifiers: Cell::new(ModifiersState::empty()),
            cursor: Cell::new(PhysicalPosition::new(0.0, 0.0)),
        });

        let url = Url::parse(start_url).expect("start URL must parse");
        let webview = WebViewBuilder::new(&app_state.servo, app_state.rendering_context.clone())
            .url(url)
            .hidpi_scale_factor(Scale::new(app_state.window.scale_factor() as f32))
            .delegate(app_state.clone())
            .build();
        webview.set_focused(true);
        *app_state.webview.borrow_mut() = Some(webview);
        *self = App::Running(app_state);
    }

    fn user_event(&mut self, _event_loop: &winit::event_loop::ActiveEventLoop, _event: WakerEvent) {
        if let App::Running(state) = self {
            state.servo.spin_event_loop();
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
        let webview = state.webview.borrow();
        let Some(webview) = webview.as_ref() else {
            return;
        };

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                webview.paint();
                state.rendering_context.present();
            },
            WindowEvent::Resized(new_size) => {
                webview.resize(new_size);
                state.window.request_redraw();
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                state.modifiers.set(modifiers.state());
            },
            WindowEvent::CursorMoved { position, .. } => {
                state.cursor.set(position);
                let point: DevicePoint = Point2D::new(position.x as f32, position.y as f32);
                webview.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(
                    point.into(),
                )));
            },
            WindowEvent::CursorLeft { .. } => {
                webview.notify_input_event(InputEvent::MouseLeftViewport(
                    MouseLeftViewportEvent::default(),
                ));
            },
            WindowEvent::MouseInput { state: element_state, button, .. } => {
                let mouse_button = match button {
                    MouseButton::Left => ServoMouseButton::Primary,
                    MouseButton::Right => ServoMouseButton::Secondary,
                    MouseButton::Middle => ServoMouseButton::Auxiliary,
                    MouseButton::Back => ServoMouseButton::Back,
                    MouseButton::Forward => ServoMouseButton::Forward,
                    MouseButton::Other(value) => ServoMouseButton::Other(value),
                };
                let action = match element_state {
                    ElementState::Pressed => MouseButtonAction::Down,
                    ElementState::Released => MouseButtonAction::Up,
                };
                let cursor = state.cursor.get();
                let point: DevicePoint = Point2D::new(cursor.x as f32, cursor.y as f32);
                webview.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(
                    action,
                    mouse_button,
                    point.into(),
                )));
            },
            WindowEvent::MouseWheel { delta, .. } => {
                let (delta_x, delta_y, mode) = match delta {
                    MouseScrollDelta::LineDelta(dx, dy) => {
                        ((dx * 76.0) as f64, (dy * 76.0) as f64, WheelMode::DeltaLine)
                    },
                    MouseScrollDelta::PixelDelta(delta) => {
                        (delta.x, delta.y, WheelMode::DeltaPixel)
                    },
                };
                let cursor = state.cursor.get();
                let point: DevicePoint = Point2D::new(cursor.x as f32, cursor.y as f32);
                webview.notify_input_event(InputEvent::Wheel(WheelEvent::new(
                    WheelDelta {
                        x: delta_x,
                        y: delta_y,
                        z: 0.0,
                        mode,
                    },
                    point.into(),
                    Modifiers::default(),
                )));
            },
            WindowEvent::KeyboardInput { event, .. } => {
                let keyboard_event =
                    keyutils::keyboard_event_from_winit(&event, state.modifiers.get());
                // Browser shortcuts before the page sees the key.
                let mods = state.modifiers.get();
                if event.state == ElementState::Pressed {
                    use winit::keyboard::{Key, NamedKey};
                    match &event.logical_key {
                        Key::Named(NamedKey::ArrowLeft) if mods.alt_key() => {
                            webview.go_back(1);
                            return;
                        },
                        Key::Named(NamedKey::ArrowRight) if mods.alt_key() => {
                            webview.go_forward(1);
                            return;
                        },
                        Key::Character(c) if mods.control_key() && c.as_str() == "r" => {
                            webview.reload();
                            return;
                        },
                        _ => {},
                    }
                }
                webview.notify_input_event(InputEvent::Keyboard(keyboard_event));
            },
            _ => (),
        }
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
        if let Err(error) = self.0.send_event(WakerEvent) {
            tracing::warn!(?error, "Failed to wake event loop");
        }
    }
}
