#![windows_subsystem = "windows"]

use crate::{
    cloud::Cloud, control::Control, overlay::Overlay, remote::Remote, render::Render,
    skybox::Skybox, sound::Sound, synth::Synth, terrain::Terrain, time::Time, wind::Wind,
    window::Input, world::World,
};

mod atmos;
mod cloud;
mod control;
mod overlay;
mod remote;
mod render;
mod shaders;
mod skybox;
mod sound;
pub mod synth;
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
    remote: Remote,
    render: Render,
    skybox: Skybox,
    cloud: Cloud,
    terrain: Terrain,
    world: World,
    control: Control,
    input: Input,
    overlay: Overlay,
    time: Time,
    sound: Sound,
    wind: Wind,
    synth: Synth,
}

impl Volanik {
    fn create(render: Render, remote: Remote) -> Self {
        let control = Control::default();
        let input = Input::default();

        let render_kit = render.kit();
        let world_layout = World::layout(render_kit.device);
        let skybox = Skybox::new(render_kit, &world_layout);
        let cloud = Cloud::new(render_kit, &world_layout);
        let terrain = Terrain::new(render_kit);
        let world = World::new(render_kit.device, &world_layout);
        let time = Time::now();
        let sound = Sound::new();
        let sound_kit = sound.kit();
        let wind = Wind::new(sound_kit, 0x1c93_1ed5);
        let synth = Synth::new(sound_kit);
        let kit = render.kit();
        let overlay = Overlay::new(kit.device, kit.format, kit.scale as f32);

        Self {
            remote,
            render,
            skybox,
            cloud,
            terrain,
            world,
            control,
            input,
            overlay,
            time,
            sound,
            wind,
            synth,
        }
    }

    fn prepare(&mut self) {
        let dt = self.time.tick();

        let input = match self.overlay.wants_keyboard() {
            true => &Input::default(),
            false => &self.input,
        };

        self.control.update(input, dt);

        self.overlay.frame(&self.render, |frame| {
            frame.header(&self.time, &self.remote, &self.render);
            frame.camera(&mut self.control.camera);
            frame.character(&mut self.control.character);
            frame.cycle(&mut self.control.cycle);
            frame.atmos(&mut self.control.atmos);
            frame.clouds(&mut self.control.clouds);
            frame.terrain(&mut self.control.terrain, &mut self.terrain);
            frame.wind(&mut self.control.wind);
            frame.sound(&mut self.control.sound, &self.sound);
            frame.bar(
                &mut self.control,
                &self.render,
                &mut self.skybox,
                &mut self.cloud,
                &mut self.terrain,
            );
        });

        for msg in self.remote.take() {
            msg.consume(self);
        }

        self.wind.write(&self.control.wind, dt);
        self.synth.write(&self.control.sound);

        let kit = self.render.kit();
        self.world.write(
            kit.device,
            kit.queue,
            &self.control.world(kit.aspect_ratio()),
        );
        self.terrain.prepare(
            kit.device,
            kit.queue,
            &self.control.camera,
            &self.control.terrain,
            kit.aspect_ratio(),
            self.control.cycle.time.as_secs_f32(),
        );
    }

    fn play(&self) {
        self.sound.play(move |spass| {
            self.wind.emit(spass);
            self.synth.apply(spass);
        });
    }

    fn draw(&mut self) {
        self.render
            .render(&self.remote, &mut self.overlay, |rpass| {
                self.skybox.draw(rpass, &self.world);
                self.terrain.draw(rpass);
                self.cloud.draw(rpass, &self.world);
            });
    }
}
