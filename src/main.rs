#![windows_subsystem = "windows"]

use crate::{
    control::Control, overlay::Overlay, remote::Remote, render::Render, scene::Scene,
    skybox::Skybox, terrain::Terrain, time::Time, window::Input,
};

mod control;
mod overlay;
mod remote;
mod render;
mod scene;
mod shaders;
mod skybox;
mod terrain;
mod time;
mod window;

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
    terrain: Terrain,
    scene: Scene,
    control: Control,
    input: Input,
    overlay: Overlay,
    time: Time,
}

impl Volanik {
    fn create(render: Render, overlay: Overlay, remote: Remote) -> Self {
        let control = Control::default();
        let input = Input::default();

        let kit = render.kit();
        let scene_layout = Scene::layout(kit.device);
        let skybox = Skybox::new(kit, &scene_layout);
        let terrain = Terrain::new(kit);
        let scene = Scene::new(kit.device, &scene_layout);
        let time = Time::now();

        Self {
            remote,
            render,
            skybox,
            terrain,
            scene,
            control,
            input,
            overlay,
            time,
        }
    }

    fn prepare(&mut self) {
        let dt = self.time.tick();

        match self.overlay.wants_keyboard() {
            true => self.control.input(&Input::default(), dt),
            false => self.control.input(&self.input, dt),
        }

        self.overlay.frame(&self.render, |frame| {
            frame.header(&self.time, &self.remote, &self.render);
            frame.camera(&mut self.control.camera);
            frame.character(&mut self.control.character);
            frame.clouds(&mut self.control.clouds);
            frame.cycle(&mut self.control.cycle);
            frame.terrain(&mut self.control.terrain, &mut self.terrain);
            frame.bar(
                &mut self.control,
                &self.render,
                &mut self.skybox,
                &mut self.terrain,
            );
        });

        for msg in self.remote.take() {
            msg.consume(self);
        }

        let kit = self.render.kit();
        self.scene.write(
            kit.device,
            kit.queue,
            &self.control.scene(kit.aspect_ratio()),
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

    fn draw(&mut self) {
        self.render
            .render(&self.remote, &mut self.overlay, |rpass| {
                self.skybox.draw(rpass, &self.scene);
                self.terrain.draw(rpass);
            });
    }
}
