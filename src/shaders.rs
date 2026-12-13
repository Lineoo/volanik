use std::borrow::Cow;

pub enum Shaders {
    Skybox,
    Cloud,
    CloudTaa,
    Terrain,
    Building,
    Hud,
    Fallback,
}

impl Shaders {
    pub fn source(self) -> Cow<'static, str> {
        match self {
            Shaders::Skybox => format!(
                "{}\n{}",
                include_str!("shaders/common.wgsl"),
                include_str!("shaders/skybox.wgsl")
            )
            .into(),
            Shaders::Cloud => format!(
                "{}\n{}",
                include_str!("shaders/common.wgsl"),
                include_str!("shaders/cloud.wgsl")
            )
            .into(),
            Shaders::CloudTaa => format!(
                "{}\n{}",
                include_str!("shaders/common.wgsl"),
                include_str!("shaders/cloud_taa.wgsl")
            )
            .into(),
            Shaders::Terrain => format!(
                "{}\n{}",
                include_str!("shaders/common.wgsl"),
                include_str!("shaders/terrain.wgsl")
            )
            .into(),
            Shaders::Building => format!(
                "{}\n{}",
                include_str!("shaders/common.wgsl"),
                include_str!("shaders/building.wgsl")
            )
            .into(),
            Shaders::Hud => format!(
                "{}\n{}",
                include_str!("shaders/common.wgsl"),
                include_str!("shaders/hud.wgsl")
            )
            .into(),
            Self::Fallback => include_str!("shaders/fallback.wgsl").into(),
        }
    }

    pub fn source_fs(self) -> Cow<'static, str> {
        let read = |file: &str| std::fs::read_to_string(file).unwrap_or_default();
        match self {
            Shaders::Skybox => format!(
                "{}\n{}",
                read("src/shaders/common.wgsl"),
                read("src/shaders/skybox.wgsl")
            )
            .into(),
            Shaders::Cloud => format!(
                "{}\n{}",
                read("src/shaders/common.wgsl"),
                read("src/shaders/cloud.wgsl")
            )
            .into(),
            Shaders::CloudTaa => format!(
                "{}\n{}",
                read("src/shaders/common.wgsl"),
                read("src/shaders/cloud_taa.wgsl")
            )
            .into(),
            Shaders::Terrain => format!(
                "{}\n{}",
                read("src/shaders/common.wgsl"),
                read("src/shaders/terrain.wgsl")
            )
            .into(),
            Shaders::Building => format!(
                "{}\n{}",
                read("src/shaders/common.wgsl"),
                read("src/shaders/building.wgsl")
            )
            .into(),
            Shaders::Hud => format!(
                "{}\n{}",
                read("src/shaders/common.wgsl"),
                read("src/shaders/hud.wgsl")
            )
            .into(),
            Self::Fallback => include_str!("shaders/fallback.wgsl").into(),
        }
    }
}
