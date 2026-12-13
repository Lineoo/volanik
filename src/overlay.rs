//! egui debug overlay: input bridge and GPU pass for the winit 0.31 app.

use std::{collections::HashSet, path::Path, sync::Arc, time::Instant};

use egui::*;
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use gilrs::PowerInfo;
use wgpu::{CommandEncoder, Device, Queue, RenderPass};
use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, KeyEvent, MouseScrollDelta, ScrollSource, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

use crate::{
    building::BuildingSettings,
    camera::Camera,
    cloud::CloudsUniform,
    control::{Control, ControlMode, Gliding, Walking},
    cycle::Cycle,
    hud::{HudMarker, HudSettings},
    remote::Remote,
    render::{Render, RenderKit},
    skybox::SkyboxUniform,
    sound::{Sound, SoundSettings},
    terrain::{Terrain, TerrainSettings},
    time::Time,
    wind::WindSettings,
    window::Input,
};

const TARGET_FRAME_SECONDS: f32 = 1.0 / 60.0;

const CJK_FONT_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/adobe-source-han-sans/SourceHanSansCN-Regular.otf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "C:\\Windows\\Fonts\\msyh.ttc",
    "/System/Library/Fonts/PingFang.ttc",
];

pub struct Overlay {
    context: Context,
    renderer: Renderer,
    raw_input: RawInput,
    paint_jobs: Vec<ClippedPrimitive>,
    textures_delta: TexturesDelta,
    free_textures: Vec<TextureId>,

    screen: ScreenDescriptor,
    native_pixels_per_point: f32,
    pixels_per_point: f32,
    focused: bool,
    modifiers: Modifiers,
    pressed_keys: HashSet<KeyCode>,

    visible: bool,
    started: Instant,
}

impl Overlay {
    pub fn new(kit: RenderKit) -> Self {
        let context = Context::default();
        install_fonts(&context);
        context.set_visuals(Visuals::dark());

        let renderer = Renderer::new(kit.device, kit.format, RendererOptions::default());
        let raw_input = fresh_raw_input(kit.scale as f32);

        Self {
            context,
            renderer,
            raw_input,
            paint_jobs: Vec::new(),
            textures_delta: TexturesDelta::default(),
            free_textures: Vec::new(),
            screen: ScreenDescriptor {
                size_in_pixels: [1, 1],
                pixels_per_point: kit.scale as f32,
            },
            native_pixels_per_point: kit.scale as f32,
            pixels_per_point: kit.scale as f32,
            focused: true,
            modifiers: Modifiers::NONE,
            pressed_keys: HashSet::new(),
            visible: true,
            started: Instant::now(),
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.raw_input.events.clear();
        self.pressed_keys.clear();
        if !visible {
            self.paint_jobs.clear();
        }
    }

    pub fn toggle_visible(&mut self) {
        self.set_visible(!self.visible);
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn wants_pointer(&self) -> bool {
        self.visible && self.context.egui_wants_pointer_input()
    }

    pub fn wants_keyboard(&self) -> bool {
        self.visible && self.context.egui_wants_keyboard_input()
    }

    pub fn set_pixels_per_point(&mut self, pixels_per_point: f32) {
        if pixels_per_point.is_finite() && pixels_per_point > 0.0 {
            self.native_pixels_per_point = pixels_per_point;
            self.pixels_per_point = pixels_per_point * self.context.zoom_factor();
        }
    }

    pub fn on_window_event(&mut self, event: &WindowEvent) {
        if let WindowEvent::ScaleFactorChanged { scale_factor, .. } = event {
            self.set_pixels_per_point(*scale_factor as f32);
        }
        if !self.visible {
            return;
        }

        match event {
            WindowEvent::Focused(focused) => {
                self.focused = *focused;
                if !focused {
                    self.pressed_keys.clear();
                }
                self.raw_input.focused = *focused;
                self.raw_input.events.push(Event::WindowFocused(*focused));
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = egui_modifiers(modifiers);
                self.raw_input
                    .events
                    .push(Event::ModifiersChanged(self.modifiers));
            }
            WindowEvent::PointerEntered { position, .. }
            | WindowEvent::PointerMoved { position, .. } => {
                self.raw_input
                    .events
                    .push(Event::PointerMoved(self.to_points(*position)));
            }
            WindowEvent::PointerLeft { .. } => {
                self.raw_input.events.push(Event::PointerGone);
            }
            WindowEvent::PointerButton {
                state,
                position,
                button,
                ..
            } => {
                if let Some(button) = button.clone().mouse_button().and_then(egui_pointer_button) {
                    self.raw_input.events.push(Event::PointerButton {
                        pos: self.to_points(*position),
                        button,
                        pressed: *state == ElementState::Pressed,
                        modifiers: self.modifiers,
                    });
                }
            }
            WindowEvent::MouseWheel {
                delta,
                phase,
                source,
                ..
            } => {
                let source = match source {
                    ScrollSource::Wheel => MouseWheelSource::Wheel,
                    ScrollSource::Finger => MouseWheelSource::Trackpad,
                    ScrollSource::Momentum => MouseWheelSource::Momentum,
                    _ => MouseWheelSource::Unknown,
                };
                let phase = egui_touch_phase(*phase);
                match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        self.raw_input.events.push(Event::MouseWheel {
                            unit: MouseWheelUnit::Line,
                            delta: Vec2::new(*x, *y),
                            phase,
                            source,
                            modifiers: self.modifiers,
                        });
                    }
                    MouseScrollDelta::PixelDelta(position) => {
                        self.raw_input.events.push(Event::MouseWheel {
                            unit: MouseWheelUnit::Point,
                            delta: Vec2::new(
                                position.x as f32 / self.pixels_per_point,
                                position.y as f32 / self.pixels_per_point,
                            ),
                            phase,
                            source,
                            modifiers: self.modifiers,
                        });
                    }
                    _ => {}
                }
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => self.on_key_event(event),
            _ => {}
        }
    }

    fn on_key_event(&mut self, event: &KeyEvent) {
        let pressed = event.state == ElementState::Pressed;
        let mut repeat = false;
        let physical_key = match event.physical_key {
            PhysicalKey::Code(code) => {
                if pressed {
                    repeat = !self.pressed_keys.insert(code);
                } else {
                    self.pressed_keys.remove(&code);
                }
                Some(code)
            }
            _ => None,
        };

        if let Some(key) = physical_key.and_then(egui_key) {
            self.raw_input.events.push(Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat,
                modifiers: self.modifiers,
            });
        }

        if pressed
            && !self.modifiers.ctrl
            && !self.modifiers.mac_cmd
            && let Some(text) = &event.text
            && !text.is_empty()
            && !text.chars().any(|c| c.is_control())
        {
            self.raw_input.events.push(Event::Text(text.to_string()));
        }
    }

    pub fn has_content(&self) -> bool {
        self.visible
            && (!self.paint_jobs.is_empty()
                || !self.textures_delta.set.is_empty()
                || !self.free_textures.is_empty())
    }

    pub fn prepare(&mut self, device: &Device, queue: &Queue, encoder: &mut CommandEncoder) {
        for (id, deltas) in std::mem::take(&mut self.textures_delta.set) {
            for delta in deltas {
                self.renderer.update_texture(device, queue, id, &delta);
            }
        }
        self.free_textures
            .extend(std::mem::take(&mut self.textures_delta.free));

        let _ =
            self.renderer
                .update_buffers(device, queue, encoder, &self.paint_jobs, &self.screen);
    }

    pub fn draw(&self, rpass: &mut RenderPass<'static>) {
        self.renderer.render(rpass, &self.paint_jobs, &self.screen);
    }

    pub fn finish(&mut self) {
        for texture in self.free_textures.drain(..) {
            self.renderer.free_texture(&texture);
        }
    }

    pub fn frame(
        &mut self,
        render: &Render,
        time: &Time,
        remote: &Remote,
        mut f: impl FnMut(&mut OverlayFrame),
    ) {
        let kit = render.kit();
        let size = [kit.size.width.max(1), kit.size.height.max(1)];
        let native_ppp = self.native_pixels_per_point;
        let ppp = self.pixels_per_point;

        if !self.visible {
            return;
        }

        self.screen = ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: ppp,
        };

        self.raw_input.focused = self.focused;
        self.raw_input.screen_rect = Some(Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(size[0] as f32 / ppp, size[1] as f32 / ppp),
        ));
        self.raw_input.time = Some(self.started.elapsed().as_secs_f64());
        self.raw_input.predicted_dt = TARGET_FRAME_SECONDS;
        if let Some(viewport) = self.raw_input.viewports.get_mut(&ViewportId::ROOT) {
            viewport.native_pixels_per_point = Some(native_ppp);
            viewport.focused = Some(self.focused);
        }

        let input = std::mem::take(&mut self.raw_input);

        let output = self.context.run_ui(input, move |ui| {
            Window::new("Volanik")
                .default_height(500.0)
                .collapsible(false)
                .show(ui.ctx(), |ui| {
                    ui.horizontal(|ui| {
                        let fps_color = if time.fps_avg() >= 55.0 {
                            Color32::from_rgb(120, 220, 150)
                        } else if time.fps_avg() >= 30.0 {
                            Color32::from_rgb(235, 200, 110)
                        } else {
                            Color32::from_rgb(235, 120, 120)
                        };
                        ui.label(
                            RichText::new(format!("{:>4.0} FPS", time.fps_avg()))
                                .monospace()
                                .color(fps_color),
                        );
                        ui.separator();
                        ui.label(RichText::new(format!("{:.2} ms", time.ms_avg())).monospace());
                        if remote.is_active() {
                            ui.label(RichText::new("远程控制参与").small().weak());
                        }
                    });
                    let kit = render.kit();
                    ui.label(
                        RichText::new(format!(
                            "{} × {} - {:.2} px/pt",
                            kit.size.width, kit.size.height, kit.scale
                        ))
                        .small()
                        .weak(),
                    );
                    ScrollArea::vertical()
                        .auto_shrink(Vec2b::FALSE)
                        .show(ui, |ui| f(&mut OverlayFrame { ui }));
                });
        });

        let FullOutput {
            textures_delta,
            shapes,
            pixels_per_point,
            ..
        } = output;

        self.pixels_per_point = pixels_per_point.max(0.1);
        self.screen.pixels_per_point = self.pixels_per_point;
        self.paint_jobs = self.context.tessellate(shapes, pixels_per_point);
        self.textures_delta = textures_delta;
        self.raw_input = fresh_raw_input(native_ppp);
    }

    fn to_points(&self, position: PhysicalPosition<f64>) -> Pos2 {
        Pos2::new(
            position.x as f32 / self.pixels_per_point,
            position.y as f32 / self.pixels_per_point,
        )
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // egui's texture deltas must be applied, or explicitly dropped.
        self.textures_delta.clear();
    }
}

pub struct OverlayFrame<'frame> {
    ui: &'frame mut Ui,
}

impl OverlayFrame<'_> {
    pub fn camera(&mut self, camera: &mut Camera) {
        self.ui.separator();
        CollapsingHeader::new("相机").show(self.ui, |ui| {
            Grid::new("camera_position")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("位置");
                    ui.horizontal(|ui| {
                        ui.add(
                            DragValue::new(&mut camera.translation.x)
                                .speed(1.0)
                                .prefix("X ")
                                .suffix(" m"),
                        )
                        .on_hover_text("世界 X 坐标");
                        ui.add(
                            DragValue::new(&mut camera.translation.y)
                                .speed(1.0)
                                .prefix("Y ")
                                .suffix(" m"),
                        )
                        .on_hover_text("世界 Y 坐标");
                        ui.add(
                            DragValue::new(&mut camera.translation.z)
                                .speed(1.0)
                                .prefix("Z ")
                                .suffix(" m"),
                        )
                        .on_hover_text("世界 Z 坐标");
                    });
                    ui.end_row();

                    ui.label("朝向");
                    ui.horizontal(|ui| {
                        ui.add(DragValue::new(&mut camera.rot.x).prefix("X ").speed(0.02));
                        ui.add(DragValue::new(&mut camera.rot.y).prefix("Y ").speed(0.02));
                        ui.add(DragValue::new(&mut camera.rot.z).prefix("Z ").speed(0.02));
                        ui.add(DragValue::new(&mut camera.rot.w).prefix("W ").speed(0.02));
                    });
                    ui.end_row();

                    ui.label("透视");
                    ui.horizontal(|ui| {
                        ui.add(DragValue::new(&mut camera.near).speed(0.1));
                        ui.add(DragValue::new(&mut camera.far).speed(0.1));
                    });
                    ui.end_row();
                });

            let mut fov = camera.fov.to_degrees();
            ui.horizontal(|ui| {
                ui.label("视野");
                ui.spacing_mut().slider_width = 190.0;
                if ui
                    .add(Slider::new(&mut fov, 20.0..=140.0).suffix("°"))
                    .changed()
                {
                    camera.fov = fov.to_radians();
                }
            });
        });
    }

    pub fn control(&mut self, control: &mut Control, input: &Input) {
        self.ui.separator();
        CollapsingHeader::new("操控").show(self.ui, |ui| {
            Grid::new("control")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    match control.control {
                        ControlMode::Floating => {
                            let speed = &mut control.floating.speed;
                            ui.small("控制模式：悬浮");
                            ui.end_row();
                            ui.label("速度");
                            ui.add(
                                DragValue::new(speed)
                                    .speed(10.0)
                                    .range(1.0..=100_000.0)
                                    .suffix(" m/s"),
                            );
                            ui.end_row();
                        }
                        ControlMode::Gliding => {
                            let Gliding {
                                thrust,
                                gravity,
                                lift,
                                drag,
                                momentum,
                            } = &mut control.gliding;
                            ui.small("控制模式：滑翔");
                            ui.end_row();
                            ui.label("推力");
                            ui.add(
                                DragValue::new(thrust)
                                    .speed(1.0)
                                    .range(0.0..=200.0)
                                    .suffix(" m/s²"),
                            );
                            ui.end_row();
                            ui.label("重力");
                            ui.add(
                                DragValue::new(gravity)
                                    .speed(0.1)
                                    .range(0.0..=50.0)
                                    .suffix(" m/s²"),
                            );
                            ui.end_row();
                            ui.label("升力");
                            ui.add(
                                DragValue::new(lift)
                                    .speed(1e-3)
                                    .range(0.0..=0.5)
                                    .suffix(" m²/kg"),
                            );
                            ui.end_row();
                            ui.label("阻力");
                            ui.add(DragValue::new(drag).speed(1e-3).range(0.0..=1.0));
                            ui.end_row();
                            ui.label("速度");
                            ui.monospace(format!("{:.0} m/s", momentum.length()));
                            ui.end_row();
                        }
                        ControlMode::Walking => {
                            let Walking {
                                speed,
                                gravity,
                                jump,
                                wall_jump,
                                climb,
                                velocity,
                                grounded,
                                wall_time,
                                wall,
                                ..
                            } = &mut control.walking;
                            ui.small("控制模式：行走");
                            ui.end_row();
                            ui.label("速度");
                            ui.add(
                                DragValue::new(speed)
                                    .speed(0.1)
                                    .range(0.1..=100.0)
                                    .suffix(" m/s"),
                            );
                            ui.end_row();
                            ui.label("重力");
                            ui.add(
                                DragValue::new(gravity)
                                    .speed(0.1)
                                    .range(0.0..=100.0)
                                    .suffix(" m/s²"),
                            );
                            ui.end_row();
                            ui.label("跳跃");
                            ui.add(
                                DragValue::new(jump)
                                    .speed(0.1)
                                    .range(0.0..=100.0)
                                    .suffix(" m/s"),
                            );
                            ui.end_row();
                            ui.label("墙跳");
                            ui.add(
                                DragValue::new(wall_jump)
                                    .speed(0.1)
                                    .range(0.0..=100.0)
                                    .suffix(" m/s"),
                            );
                            ui.end_row();
                            ui.label("爬墙");
                            ui.add(
                                DragValue::new(climb)
                                    .speed(0.1)
                                    .range(0.0..=100.0)
                                    .suffix(" m/s"),
                            );
                            ui.end_row();
                            ui.label("当前速度");
                            ui.monospace(format!("{:.0} m/s", velocity.length()));
                            ui.end_row();
                            ui.label("落地");
                            ui.monospace(if *grounded { "是" } else { "否" });
                            ui.end_row();
                            ui.label("墙面");
                            let wall_text = match wall {
                                Some(_) => format!("是 {:.1}s", *wall_time),
                                None => "否".to_owned(),
                            };
                            ui.monospace(wall_text);
                            ui.end_row();
                        }
                    }
                    ui.label("鼠标灵敏度");
                    ui.add(Slider::new(&mut control.mouse_sensitivity, 0.1e-3..=2.0e-3));
                    ui.end_row();
                    ui.label("水平回正力度");
                    ui.add(Slider::new(&mut control.camera_level_speed, 0.0..=1.0));
                    ui.end_row();
                    ui.label("摇杆灵敏度");
                    ui.add(Slider::new(&mut control.stick_sensitivity, 0.5..=6.0).suffix(" rad/s"));
                    ui.end_row();
                    ui.label("摇杆死区");
                    ui.add(Slider::new(&mut control.stick_deadzone, 0.0..=0.4));
                    ui.end_row();
                    let status = match &input.pad {
                        Some((name, power)) => format!("手柄 {name} - {}", power_text(*power)),
                        None => "手柄未连接".to_owned(),
                    };
                    ui.label(RichText::new(status).small().weak());
                });
        });
    }

    pub fn cycle(&mut self, cycle: &mut Cycle) {
        self.ui.separator();
        CollapsingHeader::new("时间").show(self.ui, |ui| {
            cycle_ui(ui, cycle);
        });
    }

    pub fn skybox(&mut self, skybox: &mut SkyboxUniform) {
        self.ui.separator();
        CollapsingHeader::new("大气").show(self.ui, |ui| {
            Grid::new("skybox")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("半径");
                    ui.add(
                        DragValue::new(&mut skybox.radius)
                            .speed(1e3)
                            .range(10e3..=500e3)
                            .suffix(" m"),
                    );
                    ui.end_row();

                    ui.label("标高");
                    ui.add(
                        DragValue::new(&mut skybox.scale_height)
                            .speed(100)
                            .range(500..=20_000)
                            .suffix(" m"),
                    );
                    ui.end_row();

                    ui.label("雾");
                    ui.add(Slider::new(&mut skybox.fog, 0.0..=2.0));
                    ui.end_row();

                    ui.label("散射");
                    ui.horizontal(|ui| {
                        ui.add(
                            DragValue::new(&mut skybox.beta_ray.x)
                                .speed(1e-6)
                                .range(0e-6..=100e-6)
                                .prefix("R "),
                        );
                        ui.add(
                            DragValue::new(&mut skybox.beta_ray.y)
                                .speed(1e-6)
                                .range(0e-6..=100e-6)
                                .prefix("G "),
                        );
                        ui.add(
                            DragValue::new(&mut skybox.beta_ray.z)
                                .speed(1e-6)
                                .range(0e-6..=100e-6)
                                .prefix("B "),
                        );
                    });
                    ui.end_row();

                    ui.label("辐照");
                    ui.horizontal(|ui| {
                        ui.add(
                            DragValue::new(&mut skybox.irradiation.x)
                                .speed(0.1)
                                .range(0.0..=100.0)
                                .prefix("R "),
                        );
                        ui.add(
                            DragValue::new(&mut skybox.irradiation.y)
                                .speed(0.1)
                                .range(0.0..=100.0)
                                .prefix("G "),
                        );
                        ui.add(
                            DragValue::new(&mut skybox.irradiation.z)
                                .speed(0.1)
                                .range(0.0..=100.0)
                                .prefix("B "),
                        );
                    });
                    ui.end_row();
                });
        });
    }

    pub fn clouds(&mut self, clouds: &mut CloudsUniform) {
        self.ui.separator();
        CollapsingHeader::new("体积云").show(self.ui, |ui| {
            clouds_ui(ui, clouds);
        });
    }

    pub fn building(&mut self, settings: &mut BuildingSettings) {
        self.ui.separator();
        CollapsingHeader::new("建筑").show(self.ui, |ui| {
            building_ui(ui, settings);
        });
    }

    pub fn hud(&mut self, settings: &mut HudSettings) {
        self.ui.separator();
        CollapsingHeader::new("HUD").show(self.ui, |ui| {
            ui.checkbox(&mut settings.enabled, "启用");
            Grid::new("hud")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("不透明度");
                    ui.add(Slider::new(&mut settings.opacity, 0.0..=1.0).show_value(false));
                    ui.end_row();

                    ui.label("距离");
                    ui.add(
                        DragValue::new(&mut settings.distance)
                            .speed(1.0)
                            .range(1.0..=1000.0)
                            .suffix(" m"),
                    );
                    ui.end_row();

                    ui.label("轴距");
                    ui.add(
                        DragValue::new(&mut settings.spacing)
                            .speed(0.5)
                            .range(0.0..=1000.0)
                            .suffix(" m"),
                    );
                    ui.end_row();

                    ui.label("跟随延迟");
                    ui.add(
                        DragValue::new(&mut settings.follow_tau)
                            .speed(1e-3)
                            .range(0.0..=1.0)
                            .suffix(" s"),
                    );
                    ui.end_row();

                    ui.label("贴墙增益");
                    ui.add(
                        DragValue::new(&mut settings.wall_gain)
                            .speed(0.01)
                            .range(0.0..=1.0),
                    );
                    ui.end_row();

                    ui.label("墙跳增益");
                    ui.add(
                        DragValue::new(&mut settings.kick_gain)
                            .speed(0.01)
                            .range(0.0..=2.0),
                    );
                    ui.end_row();

                    ui.label("墙跳衰减");
                    ui.add(
                        DragValue::new(&mut settings.kick_tau)
                            .speed(1e-3)
                            .range(0.01..=2.0)
                            .suffix(" s"),
                    );
                    ui.end_row();
                });

            Grid::new("hud_markers")
                .num_columns(3)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("");
                    ui.label("位置偏移");
                    ui.label("尺寸");
                    ui.end_row();
                    for (name, marker) in [("左", &mut settings.left), ("右", &mut settings.right)]
                    {
                        ui.label(name);
                        marker_ui(ui, marker);
                        ui.end_row();
                    }
                });
            ui.small("行走模式下贴墙时对应侧膨胀，墙跳触发一次脉冲");
        });
    }

    pub fn sound(&mut self, settings: &mut SoundSettings, sound: &Sound) {
        self.ui.separator();
        CollapsingHeader::new("声音输出").show(self.ui, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut settings.muted, "静音 (M)");
                ui.separator();
                ui.add(Slider::new(&mut settings.master, 0.0..=1.0).text("总音量"));
            });
            ui.add(Slider::new(&mut settings.music, 0.0..=1.0).text("音乐"));
            let kit = sound.kit();
            ui.label(
                RichText::new(format!(
                    "{}, {} Hz, {} ch",
                    kit.device, kit.config.sample_rate as f32, kit.config.channels
                ))
                .small()
                .weak(),
            );
        });
    }

    pub fn wind(&mut self, wind: &mut WindSettings) {
        self.ui.separator();
        CollapsingHeader::new("风").show(self.ui, |ui| {
            ui.add(Slider::new(&mut wind.gain, 0.0..=2.0).text("强度"));
            ui.add(Slider::new(&mut wind.gust, 0.0..=2.0).text("阵风"));
            ui.add(Slider::new(&mut wind.tone, 0.5..=2.0).text("明亮度"));
            ui.add_space(4.0);
            Grid::new("wind_state")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("海拔");
                    ui.monospace(format!("{:.0} m", wind.altitude));
                    ui.end_row();

                    ui.label("日照");
                    ui.monospace(format!("{:+.2}", wind.daylight));
                    ui.end_row();

                    ui.label("速度");
                    ui.monospace(format!("{:.0} m/s", wind.speed));
                    ui.end_row();

                    ui.label("云量");
                    ui.monospace(format!("{:.2}", wind.cloud));
                    ui.end_row();
                });
        });
    }

    pub fn terrain(&mut self, terrain: &mut TerrainSettings, state: &Terrain) {
        self.ui.separator();
        CollapsingHeader::new("地形").show(self.ui, |ui| {
            ui.checkbox(&mut terrain.enabled, "启用");
            Grid::new("terrain_settings")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("半径");
                    ui.add(
                        DragValue::new(&mut terrain.radius)
                            .speed(100.0)
                            .range(500.0..=1e7),
                    );
                    ui.end_row();

                    ui.label("基础高度");
                    ui.add(DragValue::new(&mut terrain.base).speed(10.0));
                    ui.end_row();

                    ui.label("起伏");
                    ui.add(
                        DragValue::new(&mut terrain.amplitude)
                            .speed(10.0)
                            .range(0.0..=1e5),
                    );
                    ui.end_row();

                    ui.label("噪声频率");
                    ui.add(
                        DragValue::new(&mut terrain.frequency)
                            .speed(0.05)
                            .range(0.1..=1000.0),
                    );
                    ui.end_row();

                    ui.label("噪声种子");
                    ui.add(DragValue::new(&mut terrain.seed).speed(0.1));
                    ui.end_row();

                    ui.label("LOD 阈值");
                    ui.add(
                        DragValue::new(&mut terrain.lod)
                            .speed(0.01)
                            .range(0.05..=4.0),
                    );
                    ui.end_row();

                    ui.label("最大层级");
                    ui.add(DragValue::new(&mut terrain.max_depth).range(0..=14));
                    ui.end_row();
                });
            let stats = state.stats();
            ui.label(
                RichText::new(format!(
                    "{} 块 · {} 顶点 · {} 三角",
                    stats.chunks, stats.vertices, stats.triangles
                ))
                .small()
                .weak(),
            );
        });
    }

    pub fn bar(&mut self, hide: impl FnOnce(), reset: impl FnOnce(), reload: impl FnOnce()) {
        self.ui.separator();
        self.ui.horizontal(|ui| {
            if ui.button("隐藏 (F1)").clicked() {
                hide();
            }
            if ui.button("重置 (F4)").clicked() {
                reset();
            }
            if ui.button("重载 (F5)").clicked() {
                reload();
            }
        });
    }
}

fn marker_ui(ui: &mut Ui, marker: &mut HudMarker) {
    ui.horizontal(|ui| {
        ui.add(
            DragValue::new(&mut marker.offset.x)
                .speed(0.1)
                .prefix("X ")
                .suffix(" m"),
        );
        ui.add(
            DragValue::new(&mut marker.offset.y)
                .speed(0.1)
                .prefix("Y ")
                .suffix(" m"),
        );
    });
    ui.horizontal(|ui| {
        ui.add(
            DragValue::new(&mut marker.size.x)
                .speed(0.1)
                .range(0.01..=100.0)
                .prefix("X ")
                .suffix(" m"),
        );
        ui.add(
            DragValue::new(&mut marker.size.y)
                .speed(0.1)
                .range(0.01..=100.0)
                .prefix("Y ")
                .suffix(" m"),
        );
    });
}

fn cycle_ui(ui: &mut Ui, cycle: &mut Cycle) {
    ui.horizontal(|ui| {
        ui.label("时刻");
        ui.monospace(format_time(cycle.clock()));
    });
    ui.spacing_mut().slider_width = 280.0;
    ui.add(Slider::new(&mut cycle.phase, 0.0..=1.0).show_value(false));

    ui.horizontal(|ui| {
        ui.checkbox(&mut cycle.paused, "冻结时间");
        ui.separator();
        ui.label("倍率");
        ui.add(
            DragValue::new(&mut cycle.speed)
                .speed(0.1)
                .range(0.1..=10.0)
                .suffix("×"),
        );
        ui.separator();
        ui.label("周期");
        let mut hours = cycle.period / 3600.0;
        if ui
            .add(
                DragValue::new(&mut hours)
                    .speed(0.5)
                    .range(0.1..=1_000.0)
                    .suffix(" h"),
            )
            .changed()
        {
            cycle.period = hours * 3600.0;
        }
    });
    ui.small("Z / X 手动拨动时间");
}

fn clouds_ui(ui: &mut Ui, clouds: &mut CloudsUniform) {
    let mut enabled = clouds.enabled > 0.5;
    ui.checkbox(&mut enabled, "启用");
    clouds.enabled = if enabled { 1.0 } else { 0.0 };
    Grid::new("terrain_settings")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("半分辨率");
            let mut half = clouds.resolution < 0.75;
            if ui.checkbox(&mut half, "").changed() {
                clouds.resolution = if half { 0.5 } else { 1.0 };
            }
            ui.end_row();

            ui.label("TAA");
            ui.add(DragValue::new(&mut clouds.taa).speed(0.01).range(0.0..=1.0));
            ui.end_row();

            ui.label("密度");
            ui.add(
                DragValue::new(&mut clouds.density)
                    .speed(0.01)
                    .range(0.0..=1.0),
            );
            ui.end_row();

            ui.label("边缘");
            ui.add(
                DragValue::new(&mut clouds.edge)
                    .speed(0.001)
                    .range(0.0..=0.1),
            );
            ui.end_row();

            ui.label("步数");
            ui.add(DragValue::new(&mut clouds.step).speed(0.1).range(4..=64));
            ui.end_row();

            ui.label("距离");
            ui.add(
                DragValue::new(&mut clouds.dist)
                    .speed(0.1e3)
                    .range(0.1e3..=100e3),
            );
            ui.end_row();

            ui.label("随机化");
            ui.add(
                DragValue::new(&mut clouds.random)
                    .speed(0.01)
                    .range(0.0..=1.0),
            );
            ui.end_row();

            ui.label("散射");
            ui.add(
                DragValue::new(&mut clouds.scatter)
                    .speed(1e-3)
                    .range(0e-3..=100e-3),
            );
            ui.end_row();

            ui.label("吸收");
            ui.add(
                DragValue::new(&mut clouds.absorb)
                    .speed(1e-3)
                    .range(0e-3..=100e-3),
            );
            ui.end_row();

            ui.label("IOR 前瓣");
            ui.add(
                DragValue::new(&mut clouds.ior)
                    .speed(0.05)
                    .range(-1.0..=1.0),
            );
            ui.end_row();

            ui.label("IOR 后瓣");
            ui.add(
                DragValue::new(&mut clouds.dual)
                    .speed(0.05)
                    .range(-1.0..=1.0),
            );
            ui.end_row();

            ui.label("瓣混合");
            ui.add(
                DragValue::new(&mut clouds.lobe)
                    .speed(0.01)
                    .range(0.0..=1.0),
            );
            ui.end_row();

            ui.label("散射阶数");
            ui.add(DragValue::new(&mut clouds.octave).speed(0.1).range(1..=4));
            ui.end_row();

            ui.label("阶衰减");
            ui.add(
                DragValue::new(&mut clouds.atten)
                    .speed(0.01)
                    .range(0.0..=1.0),
            );
            ui.end_row();

            ui.label("光照步数");
            ui.add(
                DragValue::new(&mut clouds.light_step)
                    .speed(0.1)
                    .range(4..=64),
            );
            ui.end_row();

            ui.label("光照距离");
            ui.add(
                DragValue::new(&mut clouds.light_dist)
                    .speed(0.1e3)
                    .range(0.1e3..=100e3),
            );
            ui.end_row();

            ui.label("大气步数");
            ui.add(
                DragValue::new(&mut clouds.atmos_step)
                    .speed(0.1)
                    .range(1..=4),
            );
            ui.end_row();

            ui.label("偏移");
            ui.horizontal(|ui| {
                ui.add(
                    DragValue::new(&mut clouds.noise_offset.x)
                        .speed(100)
                        .prefix("X "),
                );
                ui.add(
                    DragValue::new(&mut clouds.noise_offset.y)
                        .speed(100)
                        .prefix("Y "),
                );
                ui.add(
                    DragValue::new(&mut clouds.noise_offset.z)
                        .speed(100)
                        .prefix("Z "),
                );
            });
            ui.end_row();

            ui.label("缩放");
            ui.horizontal(|ui| {
                ui.add(
                    DragValue::new(&mut clouds.noise_scale.x)
                        .speed(1e-5)
                        .prefix("X "),
                );
                ui.add(
                    DragValue::new(&mut clouds.noise_scale.y)
                        .speed(1e-5)
                        .prefix("Y "),
                );
                ui.add(
                    DragValue::new(&mut clouds.noise_scale.z)
                        .speed(1e-5)
                        .prefix("Z "),
                );
            });
            ui.end_row();
        });
}

fn building_ui(ui: &mut Ui, settings: &mut BuildingSettings) {
    ui.checkbox(&mut settings.enabled, "启用");
    Grid::new("building_settings")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("数量");
            ui.add(
                DragValue::new(&mut settings.count)
                    .speed(0.2)
                    .range(0..=2048),
            );
            ui.end_row();

            ui.label("方位");
            let mut azimuth = settings.azimuth.to_degrees();
            if ui
                .add(
                    DragValue::new(&mut azimuth)
                        .speed(1.0)
                        .range(-180.0..=180.0)
                        .suffix("°"),
                )
                .changed()
            {
                settings.azimuth = azimuth.to_radians();
            }
            ui.end_row();

            ui.label("跨度");
            let mut spread = settings.spread.to_degrees();
            if ui
                .add(
                    DragValue::new(&mut spread)
                        .speed(1.0)
                        .range(0.0..=360.0)
                        .suffix("°"),
                )
                .changed()
            {
                settings.spread = spread.to_radians();
            }
            ui.end_row();

            ui.label("内半径");
            ui.add(
                DragValue::new(&mut settings.inner)
                    .speed(10.0)
                    .range(0.0..=1e5),
            );
            ui.end_row();

            ui.label("外半径");
            ui.add(
                DragValue::new(&mut settings.outer)
                    .speed(10.0)
                    .range(0.0..=1e5),
            );
            ui.end_row();

            ui.label("柱宽");
            ui.add(
                DragValue::new(&mut settings.width)
                    .speed(1.0)
                    .range(1.0..=1e4),
            );
            ui.end_row();

            ui.label("柱高");
            ui.add(
                DragValue::new(&mut settings.height)
                    .speed(10.0)
                    .range(1.0..=1e5),
            );
            ui.end_row();

            ui.label("随机性");
            ui.add(Slider::new(&mut settings.randomness, 0.0..=1.0));
            ui.end_row();

            ui.label("种子");
            ui.add(DragValue::new(&mut settings.seed).speed(0.1));
            ui.end_row();
        });
}

// utils //

fn format_time(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    format!(
        "{:02}:{:02}:{:02}",
        (total / 3600) % 24,
        (total / 60) % 60,
        total % 60
    )
}

fn power_text(power: PowerInfo) -> String {
    match power {
        PowerInfo::Wired => "有线".to_owned(),
        PowerInfo::Discharging(level) => format!("电池 {level}%"),
        PowerInfo::Charging(level) => format!("充电 {level}%"),
        PowerInfo::Charged => "已充满".to_owned(),
        PowerInfo::Unknown => "电量未知".to_owned(),
    }
}

fn fresh_raw_input(pixels_per_point: f32) -> RawInput {
    let mut raw_input = RawInput::default();
    if let Some(viewport) = raw_input.viewports.get_mut(&ViewportId::ROOT) {
        viewport.native_pixels_per_point = Some(pixels_per_point);
    }
    raw_input
}

fn install_fonts(context: &Context) {
    for path in CJK_FONT_CANDIDATES {
        if !Path::new(path).is_file() {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };

        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("cjk".to_owned(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(fonts) = fonts.families.get_mut(&family) {
                fonts.push("cjk".to_owned());
            }
        }
        context.set_fonts(fonts);
        log::debug!("debug ui: loaded CJK font from {path}");
        return;
    }

    log::warn!("debug ui: no CJK font found, Chinese labels may not render");
}

// winit -> egui // glues

fn egui_modifiers(modifiers: &winit::event::Modifiers) -> Modifiers {
    let state = modifiers.state();
    let ctrl = state.control_key();
    let mac_cmd = cfg!(target_os = "macos") && state.meta_key();
    let command = if cfg!(target_os = "macos") {
        mac_cmd
    } else {
        ctrl
    };
    Modifiers {
        alt: state.alt_key(),
        ctrl,
        shift: state.shift_key(),
        mac_cmd,
        command,
    }
}

fn egui_pointer_button(button: winit::event::MouseButton) -> Option<PointerButton> {
    use winit::event::MouseButton::*;
    Some(match button {
        Left => PointerButton::Primary,
        Right => PointerButton::Secondary,
        Middle => PointerButton::Middle,
        Back => PointerButton::Extra1,
        Forward => PointerButton::Extra2,
        _ => return None,
    })
}

fn egui_touch_phase(phase: winit::event::TouchPhase) -> TouchPhase {
    use winit::event::TouchPhase::*;
    match phase {
        Started => TouchPhase::Start,
        Moved => TouchPhase::Move,
        Ended => TouchPhase::End,
        Cancelled => TouchPhase::Cancel,
    }
}

fn egui_key(code: winit::keyboard::KeyCode) -> Option<Key> {
    use winit::keyboard::KeyCode::*;
    Some(match code {
        Backquote => Key::Backtick,
        Backslash => Key::Backslash,
        BracketLeft => Key::OpenBracket,
        BracketRight => Key::CloseBracket,
        Comma => Key::Comma,
        Digit0 => Key::Num0,
        Digit1 => Key::Num1,
        Digit2 => Key::Num2,
        Digit3 => Key::Num3,
        Digit4 => Key::Num4,
        Digit5 => Key::Num5,
        Digit6 => Key::Num6,
        Digit7 => Key::Num7,
        Digit8 => Key::Num8,
        Digit9 => Key::Num9,
        Equal => Key::Equals,
        KeyA => Key::A,
        KeyB => Key::B,
        KeyC => Key::C,
        KeyD => Key::D,
        KeyE => Key::E,
        KeyF => Key::F,
        KeyG => Key::G,
        KeyH => Key::H,
        KeyI => Key::I,
        KeyJ => Key::J,
        KeyK => Key::K,
        KeyL => Key::L,
        KeyM => Key::M,
        KeyN => Key::N,
        KeyO => Key::O,
        KeyP => Key::P,
        KeyQ => Key::Q,
        KeyR => Key::R,
        KeyS => Key::S,
        KeyT => Key::T,
        KeyU => Key::U,
        KeyV => Key::V,
        KeyW => Key::W,
        KeyX => Key::X,
        KeyY => Key::Y,
        KeyZ => Key::Z,
        Minus => Key::Minus,
        Period => Key::Period,
        Quote => Key::Quote,
        Semicolon => Key::Semicolon,
        Slash => Key::Slash,
        Space => Key::Space,
        Tab => Key::Tab,
        Enter => Key::Enter,
        Backspace => Key::Backspace,
        Delete => Key::Delete,
        Insert => Key::Insert,
        Home => Key::Home,
        End => Key::End,
        PageUp => Key::PageUp,
        PageDown => Key::PageDown,
        ArrowUp => Key::ArrowUp,
        ArrowDown => Key::ArrowDown,
        ArrowLeft => Key::ArrowLeft,
        ArrowRight => Key::ArrowRight,
        Escape => Key::Escape,
        F1 => Key::F1,
        F2 => Key::F2,
        F3 => Key::F3,
        F4 => Key::F4,
        F5 => Key::F5,
        F6 => Key::F6,
        F7 => Key::F7,
        F8 => Key::F8,
        F9 => Key::F9,
        F10 => Key::F10,
        F11 => Key::F11,
        F12 => Key::F12,
        _ => return None,
    })
}
