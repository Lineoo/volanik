#![windows_subsystem = "windows"]

use crate::{
    building::{Building, BuildingSettings},
    camera::Camera,
    cloud::{Cloud, CloudsUniform},
    control::Control,
    cycle::Cycle,
    hud::{Hud, HudSettings},
    input::Input,
    music::Music,
    overlay::Overlay,
    physics::Physics,
    remote::Remote,
    render::Render,
    skybox::{Skybox, SkyboxUniform},
    sound::{Sound, SoundSettings},
    synth::Synth,
    terrain::{Terrain, TerrainSettings},
    time::Time,
    wind::{Wind, WindSettings},
    world::{World, WorldGroup, WorldUniform},
};

mod building;
mod camera;
mod cloud;
mod control;
mod cycle;
mod gamepad;
mod hud;
mod input;
mod material;
mod math;
mod mesh;
mod music;
mod overlay;
mod physics;
mod remote;
mod render;
mod shaders;
mod skybox;
mod sound;
mod synth;
mod terrain;
mod time;
mod wind;
mod window;
mod world;

fn main() {
    env_logger::init();

    log::info!("This is Volanik. Welcome!");

    let window = window::MainEventLoop::default();
    window.run();
}

struct Volanik {
    render: Render,
    overlay: Overlay,
    remote: Remote,
    input: Input,
    state: VolanikState,
    time: Time,
    world: World,
    skybox: Skybox,
    cloud: Cloud,
    building: Building,
    terrain: Terrain,
    physics: Physics,
    hud: Hud,
    sound: Sound,
    wind: Wind,
    music: Music,
    synth: Synth,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct VolanikState {
    camera: Camera,
    control: Control,
    cycle: Cycle,
    clouds_uniform: CloudsUniform,
    terrain_settings: TerrainSettings,
    sound_settings: SoundSettings,
    wind_settings: WindSettings,
    skybox_uniform: SkyboxUniform,
    building_settings: BuildingSettings,
    hud_settings: HudSettings,
}

impl Volanik {
    fn create(
        render: Render,
        overlay: Overlay,
        remote: Remote,
        input: Input,
        state: VolanikState,
    ) -> Self {
        let render_kit = render.kit();
        let world_layout = World::layout(render_kit.device);
        let skybox = Skybox::new(render_kit, &world_layout);
        let cloud = Cloud::new(render_kit, &world_layout);
        let building = Building::new(render_kit, &world_layout);
        let physics = Physics::new([]);
        let terrain = Terrain::new(render_kit);
        let hud = Hud::new(render_kit, &world_layout);
        let world = World::new(render_kit.device, &world_layout);
        let time = Time::now();
        let sound = Sound::new();
        let wind = Wind::new(0x1c93_1ed5);
        let music = Music::new();
        let synth = Synth::new();

        Volanik {
            render,
            overlay,
            remote,
            input,
            time,
            world,
            skybox,
            cloud,
            building,
            terrain,
            physics,
            hud,
            sound,
            wind,
            music,
            synth,
            state,
        }
    }

    fn prepare(&mut self) {
        let dt = self.time.tick();

        let enabled = !self.overlay.wants_keyboard();
        self.input.update(dt.as_secs_f32(), enabled);
        let mut blocked = Input::default();
        let input = match enabled {
            true => &mut self.input,
            false => &mut blocked,
        };

        let vel = (self.state.control).update(&mut self.state.camera, input, dt, &self.physics);
        self.hud.update(
            &self.state.camera,
            &self.state.control,
            &self.state.hud_settings,
            dt,
        );

        let gdt = self.state.cycle.update(input, dt);
        self.state.clouds_uniform.update(gdt);
        self.state.wind_settings.update(
            &self.state.cycle,
            &self.state.camera,
            &self.state.clouds_uniform,
            vel,
            dt,
        );

        let mut reload_requested = false;
        let mut hide_requested = false;
        self.overlay
            .frame(&self.render, &self.time, &self.remote, |frame| {
                frame.camera(&mut self.state.camera);
                frame.control(&mut self.state.control, &self.input);
                frame.cycle(&mut self.state.cycle);
                frame.skybox(&mut self.state.skybox_uniform);
                frame.clouds(&mut self.state.clouds_uniform);
                frame.terrain(&mut self.state.terrain_settings, &self.terrain);
                frame.wind(&mut self.state.wind_settings);
                frame.building(&mut self.state.building_settings);
                frame.hud(&mut self.state.hud_settings);
                frame.sound(&mut self.state.sound_settings, &self.sound);
                frame.bar(
                    || hide_requested = true,
                    || self.state = VolanikState::default(),
                    || reload_requested = true,
                );
            });

        if hide_requested {
            self.overlay.set_visible(false);
        }

        if reload_requested {
            self.reload();
        }

        for msg in self.remote.take() {
            msg.consume(self);
        }

        self.wind.write(&self.state.wind_settings, dt);
        self.music.write(self.state.sound_settings.music);
        self.synth.write(&self.state.sound_settings);

        let kit = self.render.kit();
        self.building.prepare(kit, &self.state.building_settings);
        self.physics.shapes(self.building.shapes());
        self.hud.prepare(kit);
        self.world.write(
            kit.device,
            kit.queue,
            &WorldGroup {
                world: WorldUniform::new(
                    &self.state.camera,
                    &self.state.cycle,
                    self.time.elapsed(),
                    kit.aspect_ratio(),
                ),
                clouds: self.state.clouds_uniform,
                skybox: self.state.skybox_uniform,
            },
        );
        self.terrain.prepare(
            kit,
            &self.state.camera,
            &self.state.terrain_settings,
            &self.state.cycle,
            &self.state.skybox_uniform,
        );
        self.cloud
            .prepare(kit, &self.state.camera, &self.state.clouds_uniform);
    }

    fn reload(&mut self) {
        let kit = self.render.kit();
        self.skybox.reload(kit);
        self.terrain.reload(kit);
        self.cloud.reload(kit);
        self.building.reload(kit);
        self.hud.reload(kit);
    }

    fn play(&self) {
        self.sound.play(move |spass| {
            self.wind.emit(spass);
            self.music.emit(spass);
            self.synth.apply(spass);
        });
    }

    fn draw(&mut self) {
        self.render.render(&mut self.overlay, |frame| {
            if let Some(mut rpass) = self.cloud.cloud_pass(frame) {
                self.cloud.draw_cloud(&mut rpass, &self.world);
            }

            if let Some(mut rpass) = self.cloud.resolve_pass(frame) {
                self.cloud.draw_resolve(&mut rpass);
            }

            {
                let rpass = &mut frame.scene();
                self.skybox.draw(rpass, &self.world);
                self.building.draw(rpass, &self.world);
                self.terrain.draw(rpass);
            }

            {
                let group = self.cloud.composite_group(frame);
                let rpass = &mut frame.overlay();
                if let Some(group) = group {
                    self.cloud.composite(rpass, &group, &self.world);
                }
                self.hud.draw(rpass, &self.world, &self.state.hud_settings);
            }
        });
    }
}
