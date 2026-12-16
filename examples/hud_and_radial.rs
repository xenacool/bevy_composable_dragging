//! Minimal `HudPlugin` + `RadialMenuPlugin` demo driving a 3D `bevy_gradmesh` sculpture.
//!
//! Press the hub button in the corner to bloom the radial menu (`Ring`, `Petal`, `RadialHost`),
//! then switch between **Shapes** (Sphere, Torus, Cuboid, Capsule) and **Palettes** (Sunset,
//! Ocean, Emerald, Neon). Every petal blooms out of the hub with HUD theme overshoot, and the
//! status panel updates declaratively from state.
//!
//! Run with `cargo run --example hud_and_radial --features shapes-3d`.

use bevy::prelude::*;
use bevy_composable_dragging::hud::{HudHost, HudPlugin, HudProjectionCamera, Layout, Screen, Theme};
use bevy_composable_dragging::radial::{
    Petal, RadialHost, RadialMenuPlugin, Ring, glyph, push_menu,
};
use bevy_composable_dragging::{DraggablePlugin, View, ViewNode};
use bevy_gradmesh::{Shape, ShapeDetail, Style};

mod common;
use common::HudCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::spawn_hud_camera;
use common::tour::{Tour, TourPlugin, node};

const HUD_HEIGHT: f32 = 720.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SculptureKind {
    Sphere,
    Torus,
    Cuboid,
    Capsule,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Palette {
    Sunset,
    Ocean,
    Emerald,
    Neon,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuRing {
    Root,
    Shapes,
    Palettes,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuItem {
    Open(MenuRing),
    Kind(SculptureKind),
    Color(Palette),
}

#[derive(Clone)]
struct Studio {
    screen: Screen,
    menu: Option<MenuRing>,
    kind: SculptureKind,
    palette: Palette,
}

impl Studio {
    fn initial() -> Self {
        Self {
            screen: Screen::default(),
            menu: Some(MenuRing::Root),
            kind: SculptureKind::Torus,
            palette: Palette::Sunset,
        }
    }
}

impl HudHost for Studio {
    fn screen(&self) -> &Screen {
        &self.screen
    }

    fn with_screen(&self, screen: Screen) -> Self {
        Self {
            screen,
            ..self.clone()
        }
    }
}

impl Petal<Studio> for MenuItem {
    fn name(&self) -> String {
        match self {
            Self::Open(ring) => format!("open-{ring:?}").to_lowercase(),
            Self::Kind(kind) => format!("kind-{kind:?}").to_lowercase(),
            Self::Color(pal) => format!("pal-{pal:?}").to_lowercase(),
        }
    }

    fn label(&self, _state: &Studio) -> String {
        match self {
            Self::Open(MenuRing::Shapes) => "Shape".into(),
            Self::Open(MenuRing::Palettes) => "Palette".into(),
            Self::Open(MenuRing::Root) => "Back".into(),
            Self::Kind(kind) => format!("{kind:?}"),
            Self::Color(pal) => format!("{pal:?}"),
        }
    }

    fn accent(&self) -> Color {
        match self {
            Self::Open(MenuRing::Shapes) => Color::srgb(0.24, 0.5, 0.86),
            Self::Open(MenuRing::Palettes) => Color::srgb(0.76, 0.34, 0.58),
            Self::Open(MenuRing::Root) => Color::srgb(0.36, 0.4, 0.5),
            Self::Kind(_) => Color::srgb(0.22, 0.54, 0.72),
            Self::Color(Palette::Sunset) => Color::srgb(0.88, 0.42, 0.24),
            Self::Color(Palette::Ocean) => Color::srgb(0.18, 0.52, 0.86),
            Self::Color(Palette::Emerald) => Color::srgb(0.18, 0.66, 0.44),
            Self::Color(Palette::Neon) => Color::srgb(0.68, 0.24, 0.86),
        }
    }

    fn glyph(&self) -> Shape {
        match self {
            Self::Open(MenuRing::Shapes) => glyph::outline(&[
                (0.0, 9.0),
                (9.0, -7.0),
                (-9.0, -7.0),
            ]),
            Self::Open(MenuRing::Palettes) => {
                glyph::dots(4.2, &[(-5.5, 4.0), (5.5, 4.0), (0.0, -5.5)])
            }
            Self::Open(MenuRing::Root) => glyph::dots(4.5, &[(0.0, 0.0)]),
            Self::Kind(SculptureKind::Sphere) => glyph::dots(7.5, &[(0.0, 0.0)]),
            Self::Kind(SculptureKind::Torus) => {
                Shape::ring(8.5, 4.2, ShapeDetail::Low)
            }
            Self::Kind(SculptureKind::Cuboid) => {
                glyph::outline(&[(-7.0, -7.0), (7.0, -7.0), (7.0, 7.0), (-7.0, 7.0)])
            }
            Self::Kind(SculptureKind::Capsule) => {
                glyph::dots(4.8, &[(0.0, 4.5), (0.0, -4.5)])
            }
            Self::Color(_) => glyph::dots(6.5, &[(0.0, 0.0)]),
        }
    }

    fn is_active(&self, state: &Studio) -> bool {
        match self {
            Self::Kind(kind) => state.kind == *kind,
            Self::Color(pal) => state.palette == *pal,
            Self::Open(_) => false,
        }
    }

    fn press(&self, state: &Studio) -> Studio {
        match *self {
            Self::Open(ring) => Studio {
                menu: Some(ring),
                ..state.clone()
            },
            Self::Kind(kind) => Studio {
                kind,
                menu: None,
                ..state.clone()
            },
            Self::Color(palette) => Studio {
                palette,
                menu: None,
                ..state.clone()
            },
        }
    }
}

impl Ring<Studio> for MenuRing {
    type Item = MenuItem;

    fn name(&self) -> String {
        format!("{self:?}").to_lowercase()
    }

    fn items(&self, _state: &Studio) -> Vec<MenuItem> {
        match self {
            Self::Root => vec![
                MenuItem::Open(Self::Shapes),
                MenuItem::Open(Self::Palettes),
            ],
            Self::Shapes => vec![
                MenuItem::Kind(SculptureKind::Sphere),
                MenuItem::Kind(SculptureKind::Torus),
                MenuItem::Kind(SculptureKind::Cuboid),
                MenuItem::Kind(SculptureKind::Capsule),
            ],
            Self::Palettes => vec![
                MenuItem::Color(Palette::Sunset),
                MenuItem::Color(Palette::Ocean),
                MenuItem::Color(Palette::Emerald),
                MenuItem::Color(Palette::Neon),
            ],
        }
    }

    fn all(_state: &Studio) -> Vec<Self> {
        vec![Self::Root, Self::Shapes, Self::Palettes]
    }
}

impl RadialHost for Studio {
    type Ring = MenuRing;

    fn root(&self) -> MenuRing {
        MenuRing::Root
    }

    fn menu(&self) -> Option<MenuRing> {
        self.menu
    }

    fn with_menu(&self, menu: Option<MenuRing>) -> Self {
        Self {
            menu,
            ..self.clone()
        }
    }

    fn pop_center(&self, layout: &Layout) -> Vec2 {
        layout.home()
    }

    fn status(&self) -> String {
        format!("Sculpture\n{:?} | {:?}", self.kind, self.palette)
    }
}

fn sculpture_shape(kind: SculptureKind) -> Shape {
    let d = ShapeDetail::High;
    match kind {
        SculptureKind::Sphere => Shape::sphere(1.25, d),
        SculptureKind::Torus => Shape::torus(1.1, 0.38, 0.0, std::f32::consts::TAU, d),
        SculptureKind::Cuboid => Shape::cuboid(Vec3::splat(1.85), 0.35, d),
        SculptureKind::Capsule => Shape::capsule(0.65, 1.35, d),
    }
}

fn sculpture_style(palette: Palette) -> Style {
    match palette {
        Palette::Sunset => Style::dual_directional_up(
            Color::srgb(0.88, 0.24, 0.32),
            Color::srgb(1.0, 0.82, 0.26),
        ),
        Palette::Ocean => Style::dual_directional_up(
            Color::srgb(0.1, 0.28, 0.72),
            Color::srgb(0.28, 0.88, 0.92),
        ),
        Palette::Emerald => Style::dual_directional_up(
            Color::srgb(0.1, 0.44, 0.32),
            Color::srgb(0.54, 0.96, 0.6),
        ),
        Palette::Neon => Style::dual_directional_up(
            Color::srgb(0.45, 0.14, 0.85),
            Color::srgb(0.98, 0.38, 0.88),
        )
        .with_rim(Color::srgb(0.35, 0.95, 1.0), 1.8),
    }
}

fn view(studio: &Studio) -> View<Studio> {
    let mut view = View::new();
    let theme = Theme::default();
    let layout = Layout::new(studio.screen(), theme);

    // Pedestal and centerpiece sculpture.
    view.push(
        ViewNode::cylinder("pedestal", 1.5, 0.22)
            .at(Vec3::new(0.0, -1.45, 0.0))
            .with_style(Style::shaded(Color::srgb(0.16, 0.19, 0.26), 0.5))
            .pickable(false),
    );
    view.push(
        ViewNode::grad("sculpture", sculpture_shape(studio.kind))
            .at(Vec3::new(0.0, 0.15, 0.0))
            .with_rotation(Quat::from_euler(EulerRot::YXZ, 0.45, 0.3, 0.0))
            .with_style(sculpture_style(studio.palette))
            .with_overshoot(0.18)
            .pickable(false),
    );

    // HUD + Radial menu overlay.
    push_menu(&mut view, studio, &layout, &theme);
    view
}

fn setup(mut commands: Commands) {
    spawn_hud_camera(&mut commands, HUD_HEIGHT);
    commands.spawn((
        HudProjectionCamera,
        Camera3d::default(),
        Transform::from_xyz(0.0, 1.8, 6.4).looking_at(Vec3::new(0.0, 0.0, 0.0), Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 12_000.0,
            ..default()
        },
        Transform::from_xyz(3.5, 6.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.3)
        // Open Shapes ring and switch from Torus to Cuboid.
        .click(node::<Studio, HudCamera>("menu/root/open-shapes"))
        .wait(0.35)
        .click(node::<Studio, HudCamera>("menu/shapes/kind-cuboid"))
        .wait(0.4)
        // Reopen radial menu from hub, switch to Palettes ring, and pick Neon.
        .click(node::<Studio, HudCamera>("menu/hub"))
        .wait(0.35)
        .click(node::<Studio, HudCamera>("menu/root/open-palettes"))
        .wait(0.35)
        .click(node::<Studio, HudCamera>("menu/palettes/pal-neon"))
        .wait(0.45)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    let theme = Theme::default();
    app.add_plugins(common::default_plugins("hud_and_radial"))
        .insert_resource(ClearColor(Color::srgb(0.08, 0.1, 0.16)))
        .add_plugins(
            DraggablePlugin::new(Studio::initial(), view)
                .with_transition_duration(theme.tween_seconds),
        )
        .add_plugins(HudPlugin::<Studio>::new(HUD_HEIGHT))
        .add_plugins(RadialMenuPlugin::<Studio>::new(theme))
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(AutoScreenshotPlugin::new("screenshot_hud_and_radial.gif").animation(600))
        .add_systems(Startup, setup);
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}
