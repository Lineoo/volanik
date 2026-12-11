#![windows_subsystem = "windows"]

use crate::{
    atmos::AtmosUniform,
    building::{Building, BuildingSettings},
    cloud::{Cloud, CloudsUniform},
    control::{Camera, Character, Cycle},
    overlay::Overlay,
    remote::Remote,
    render::Render,
    skybox::Skybox,
    sound::SoundSettings,
    terrain::TerrainSettings,
    time::Time,
    wind::WindSettings,
    window::Input,
    world::{World, WorldGroup, WorldUniform},
};

mod atmos;
mod building;
mod cloud;
mod control;
mod material;
mod math;
mod mesh;
mod overlay;
mod remote;
mod render;
mod shaders;
mod skybox;
#[allow(unused)]
mod sound;
#[allow(unused)]
mod synth;
#[allow(unused)]
mod terrain;
mod time;
#[allow(unused)]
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
    time: Time,
    world: World,
    skybox: Skybox,
    cloud: Cloud,
    building: Building,
    state: VolanikState,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct VolanikState {
    camera: Camera,
    character: Character,
    cycle: Cycle,
    clouds_uniform: CloudsUniform,
    terrain_settings: TerrainSettings,
    sound_settings: SoundSettings,
    wind_settings: WindSettings,
    atmos_uniform: AtmosUniform,
    building_settings: BuildingSettings,
}

impl Volanik {
    fn create(render: Render, remote: Remote, state: VolanikState) -> Self {
        let input = Input::default();

        let render_kit = render.kit();
        let world_layout = World::layout(render_kit.device);
        let skybox = Skybox::new(render_kit, &world_layout);
        let cloud = Cloud::new(render_kit, &world_layout);
        let building = Building::new(render_kit, &world_layout);
        let world = World::new(render_kit.device, &world_layout);
        let time = Time::now();
        let kit = render.kit();
        let overlay = Overlay::new(kit.device, kit.format, kit.scale as f32);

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
            state,
        }
    }

    fn prepare(&mut self) {
        let dt = self.time.tick();

        let input = match self.overlay.wants_keyboard() {
            true => &Input::default(),
            false => &self.input,
        };

        let vel = (self.state.camera).update(&mut self.state.character, input, dt);
        self.state.cycle.update(input, dt);
        self.state.clouds_uniform.update(dt);
        self.state.wind_settings.update(
            &self.state.cycle,
            &self.state.camera,
            &self.state.clouds_uniform,
            vel,
            dt,
        );

        let mut reload_requested = false;
        self.overlay.frame(&self.render, |frame| {
            frame.header(&self.time, &self.remote, &self.render);
            frame.camera(&mut self.state.camera);
            frame.character(&mut self.state.character);
            frame.cycle(&mut self.state.cycle);
            frame.atmos(&mut self.state.atmos_uniform);
            frame.clouds(&mut self.state.clouds_uniform);
            frame.wind(&mut self.state.wind_settings);
            frame.building(&mut self.state.building_settings);
            frame.bar(
                || self.state = VolanikState::default(),
                || reload_requested = true,
            );
        });

        if reload_requested {
            self.reload();
        }

        for msg in self.remote.take() {
            msg.consume(self);
        }

        let kit = self.render.kit();
        self.building.prepare(kit, &self.state.building_settings);
        self.world.write(
            kit.device,
            kit.queue,
            &WorldGroup {
                world: WorldUniform::new(&self.state.camera, &self.state.cycle, kit.aspect_ratio()),
                clouds: self.state.clouds_uniform,
                atmos: self.state.atmos_uniform,
            },
        );
    }

    fn reload(&mut self) {
        let kit = self.render.kit();
        self.skybox.reload(kit);
        self.cloud.reload(kit);
        self.building.reload(kit);
    }

    fn play(&self) {}

    fn draw(&mut self) {
        self.render
            .render(&self.remote, &mut self.overlay, |rpass| {
                self.skybox.draw(rpass, &self.world);
                self.building.draw(rpass, &self.world);
                self.cloud.draw(rpass, &self.world);
            });
    }
}
