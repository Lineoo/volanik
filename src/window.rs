use std::sync::Arc;

use gilrs::PowerInfo;
use glam::{DVec2, Vec2};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{
        ButtonSource, DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta,
        PointerSource, StartCause, WindowEvent,
    },
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowAttributes, WindowId},
};

use crate::{
    Volanik, VolanikState, gamepad::Gamepad, overlay::Overlay, remote::Remote, render::Render,
};

#[derive(Default)]
pub struct MainEventLoop {
    window: Option<MainWindow>,
}

struct MainWindow {
    inner: Arc<dyn Window>,
    mouse: Mouse,
    gamepad: Gamepad,
    main: Volanik,
}

#[derive(Default)]
struct Mouse {
    drag: Option<PhysicalPosition<f64>>,
    lock: bool,
}

#[derive(Default)]
pub struct Input {
    pub w: bool,
    pub a: bool,
    pub s: bool,
    pub d: bool,
    pub q: bool,
    pub e: bool,
    pub r: bool,
    pub f: bool,
    pub z: bool,
    pub x: bool,
    pub space: bool,
    pub stick: Vec2,
    pub look: Vec2,
    pub lift: f32,
    pub roll: f32,
    pub day: f32,
    pub pad_jump: bool,
    pub pad_focus: bool,
    pub pad: Option<(String, PowerInfo)>,
}

impl MainEventLoop {
    pub fn run(self) {
        let event_loop = EventLoop::new().unwrap();
        event_loop.run_app(self).unwrap();
    }
}

impl ApplicationHandler for MainEventLoop {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        let attr = WindowAttributes::default()
            .with_transparent(true)
            .with_surface_size(PhysicalSize::new(1600, 900))
            .with_title("Volanik");

        let window = Arc::<dyn Window>::from(event_loop.create_window(attr).unwrap());
        let render = pollster::block_on(Render::new(
            window.clone(),
            window.surface_size(),
            window.scale_factor(),
        ));
        let proxy = event_loop.create_proxy();
        let remote = Remote::start(proxy).unwrap_or_else(|error| {
            log::error!("remote control is unavailable: {error}");
            Remote::disabled()
        });
        let overlay = Overlay::new(render.kit());
        let state = VolanikState::default();
        let input = Input::default();
        self.window = Some(MainWindow {
            inner: window,
            mouse: Mouse::default(),
            gamepad: Gamepad::new(),
            main: Volanik::create(render, overlay, remote, input, state),
        });
    }

    fn proxy_wake_up(&mut self, _event_loop: &dyn ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.inner.request_redraw();
        }
    }

    fn new_events(&mut self, _event_loop: &dyn ActiveEventLoop, _cause: StartCause) {
        let Some(window) = &mut self.window else {
            return;
        };

        let deadzone = window.main.state.control.stick_deadzone;
        let focused = window.inner.has_focus();
        let actions = window
            .gamepad
            .poll(&mut window.main.input, deadzone, focused);
        if actions.switch_mode {
            window.main.state.control.switch_control();
        }
        if actions.toggle_overlay {
            window.main.overlay.toggle_visible();
        }
        if actions.toggle_mute {
            window.main.state.sound_settings.muted.toggle();
        }
        if actions.speed != 0 {
            window
                .main
                .state
                .control
                .mouse_scroll(actions.speed as f32 * 20.0);
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &dyn ActiveEventLoop,
        _device_id: Option<DeviceId>,
        event: DeviceEvent,
    ) {
        let Some(window) = &mut self.window else {
            return;
        };

        match event {
            DeviceEvent::PointerMotion { delta } => {
                if window.mouse.lock {
                    (window.main.state.control)
                        .mouse_delta(&mut window.main.state.camera, -DVec2::from(delta));
                }
            }
            _ => {}
        }
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = &mut self.window else {
            return;
        };

        window.main.overlay.on_window_event(&event);

        match event {
            WindowEvent::CloseRequested => {
                self.window = None;
                event_loop.exit();
            }
            WindowEvent::RedrawRequested => {
                window.main.prepare();
                window.main.draw();
                window.main.play();
                if !window.main.remote.is_active() || window.main.render.has_requests() {
                    window.inner.request_redraw();
                }
            }
            WindowEvent::SurfaceResized(size) => {
                window.main.render.resize(size);
                window.inner.request_redraw();
            }
            WindowEvent::PointerButton {
                state,
                position,
                button: ButtonSource::Mouse(button),
                ..
            } => {
                if button == MouseButton::Left {
                    if state == ElementState::Pressed {
                        if !window.main.overlay.wants_pointer() {
                            window.mouse.drag = Some(position);
                        }
                    } else if state == ElementState::Released {
                        window.mouse.drag = None;
                    }
                } else if button == MouseButton::Right {
                    if state == ElementState::Pressed {
                        if !window.main.overlay.wants_pointer() {
                            window.main.state.control.focus = true;
                        }
                    } else if state == ElementState::Released {
                        window.main.state.control.focus = false;
                    }
                }
            }
            WindowEvent::PointerMoved {
                position,
                source: PointerSource::Mouse,
                ..
            } => {
                if let Some(start) = &mut window.mouse.drag {
                    let delta = DVec2::new(position.x - start.x, position.y - start.y);
                    (window.main.state.control).mouse_delta(&mut window.main.state.camera, delta);
                    *start = position;
                }
            }
            WindowEvent::PointerLeft { .. } => {
                window.mouse.drag = None;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if !window.main.overlay.wants_pointer() {
                    match delta {
                        MouseScrollDelta::LineDelta(_, v) => {
                            window.main.state.control.mouse_scroll(v * 20.0);
                        }
                        MouseScrollDelta::PixelDelta(p) => {
                            window.main.state.control.mouse_scroll(p.y as f32);
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::KeyboardInput {
                event: event @ KeyEvent { repeat: false, .. },
                is_synthetic: false,
                ..
            } => {
                let pressed = event.state == ElementState::Pressed;
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::KeyW) => window.main.input.w = pressed,
                    PhysicalKey::Code(KeyCode::KeyA) => window.main.input.a = pressed,
                    PhysicalKey::Code(KeyCode::KeyS) => window.main.input.s = pressed,
                    PhysicalKey::Code(KeyCode::KeyD) => window.main.input.d = pressed,
                    PhysicalKey::Code(KeyCode::KeyQ) => window.main.input.q = pressed,
                    PhysicalKey::Code(KeyCode::KeyE) => window.main.input.e = pressed,
                    PhysicalKey::Code(KeyCode::KeyR) => window.main.input.r = pressed,
                    PhysicalKey::Code(KeyCode::KeyF) => window.main.input.f = pressed,
                    PhysicalKey::Code(KeyCode::KeyZ) => window.main.input.z = pressed,
                    PhysicalKey::Code(KeyCode::KeyX) => window.main.input.x = pressed,
                    PhysicalKey::Code(KeyCode::Space) => window.main.input.space = pressed,
                    PhysicalKey::Code(KeyCode::KeyM) if pressed => {
                        window.main.state.sound_settings.muted.toggle();
                    }
                    PhysicalKey::Code(KeyCode::KeyG) if pressed => {
                        window.main.state.control.switch_control();
                    }
                    PhysicalKey::Code(KeyCode::F1) if pressed => {
                        window.main.overlay.toggle_visible();
                    }
                    PhysicalKey::Code(KeyCode::F2) if pressed => {
                        window.mouse.lock.toggle();
                        if window.mouse.lock {
                            let _ = window.inner.set_cursor_grab(CursorGrabMode::Locked);
                        } else {
                            let _ = window.inner.set_cursor_grab(CursorGrabMode::None);
                        }
                        window.inner.set_cursor_visible(!window.mouse.lock);
                    }
                    PhysicalKey::Code(KeyCode::F4) if pressed => {
                        window.main.state = VolanikState::default();
                    }
                    PhysicalKey::Code(KeyCode::F5) if pressed => {
                        window.main.reload();
                    }
                    PhysicalKey::Code(KeyCode::F7) if pressed => {
                        window.main.remote.deactivate();
                        window.inner.request_redraw();
                    }
                    _ => (),
                }
            }
            _ => {}
        }
    }

    fn destroy_surfaces(&mut self, _event_loop: &dyn ActiveEventLoop) {
        self.window = None;
    }
}
