//! Interactive Gradmesh Material & Shape Studio.
//!
//! Combines `bevy_gradmesh` and `bevy_composable_dragging` into a live 3D shader & geometry
//! workbench:
//!
//! - **Radial Menu (`HudPlugin` + `RadialMenuPlugin`)**: Switch procedural shapes (Sphere, Torus,
//!   Rounded Cuboid, Tapered Cylinder, Lathe Goblet, Compound Lantern), color palettes, `MixSpace`
//!   (OKLAB, OKLCH, Linear RGB, sRGB), and gradient modes (Dual-Directional World/Local,
//!   Dual-Radial).
//! - **Turntable (`around_axis`)**: Drag the glowing turntable ring beneath the sculpture to spin
//!   it 360° around Y.
//! - **Gradient Direction Handle (`around_axis`)**: Drag the orbiting golden beacon around the
//!   hero shape to steer the gradient direction live.
//! - **5 Material Sliders (`along_axis` + `Snap::step`)**: Tune Roughness, Metallic, Noise,
//!   Stripes, and Rim Glow in real time, with `LabelPlugin` live readouts and a one-click Reset
//!   `button`.
//!
//! Run with `cargo run --example gradmesh_studio --features shapes-3d`.

use std::f32::consts::TAU;

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy_composable_dragging::hud::{HudHost, HudPlugin, HudProjectionCamera, Layout, Screen, Theme};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{Snap, along_axis, around_axis, button};
use bevy_composable_dragging::radial::{
    Petal, RadialHost, RadialMenuPlugin, Ring, glyph, petal_id, push_menu,
};
use bevy_composable_dragging::{DragModel, DragSpace, DraggablePlugin, GIZMO_LAYER, View, ViewNode};
use bevy_gradmesh::{DirectionSpace, MixSpace, Shape, ShapeDetail, ShapePart, Style};

#[path = "../common/mod.rs"]
mod common;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};
use common::{HudCamera, SceneCamera, spawn_hud_camera};

const HUD_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;
const HERO_CENTER: Vec3 = Vec3::new(-1.25, 0.35, 0.0);
const LIGHT_ORBIT_RADIUS: f32 = 2.15;
const SLIDER_X: f32 = 2.55;
const SLIDER_HALF_WIDTH: f32 = 1.25;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HeroShape {
    Sphere,
    Torus,
    Cuboid,
    Tapered,
    Lathe,
    Lantern,
}

impl HeroShape {
    fn build(self) -> Shape {
        let d = ShapeDetail::High;
        match self {
            Self::Sphere => Shape::sphere(1.22, d),
            Self::Torus => Shape::torus(1.02, 0.38, 0.0, TAU, d),
            Self::Cuboid => Shape::cuboid(Vec3::new(1.75, 1.75, 1.75), 0.28, d),
            Self::Tapered => Shape::tapered_cylinder(0.62, 1.18, 2.15, d),
            Self::Lathe => Shape::lathe(
                vec![
                    Vec2::new(0.0, -1.1),
                    Vec2::new(0.72, -1.1),
                    Vec2::new(0.65, -0.92),
                    Vec2::new(0.24, -0.78),
                    Vec2::new(0.22, -0.18),
                    Vec2::new(0.95, 0.25),
                    Vec2::new(1.08, 0.72),
                    Vec2::new(0.86, 1.1),
                    Vec2::new(0.72, 1.1),
                    Vec2::new(0.88, 0.72),
                    Vec2::new(0.74, 0.28),
                    Vec2::new(0.0, 0.12),
                ],
                32,
                d,
            ),
            Self::Lantern => Shape::compound(vec![
                ShapePart::new(Shape::tapered_cylinder(0.72, 0.92, 0.38, d))
                    .with_transform(Transform::from_xyz(0.0, -0.92, 0.0))
                    .with_tint(Color::srgb(0.78, 0.8, 0.86)),
                ShapePart::new(Shape::regular_prism(6, 0.68, 1.28, 0.12, d))
                    .with_transform(Transform::from_xyz(0.0, -0.08, 0.0)),
                ShapePart::new(Shape::rounded_cone(1.04, 0.72, 0.2, d))
                    .with_transform(Transform::from_xyz(0.0, 0.92, 0.0))
                    .with_tint(Color::srgb(0.95, 0.88, 0.78)),
                ShapePart::new(Shape::torus(0.26, 0.06, 0.0, TAU, ShapeDetail::Medium))
                    .with_transform(Transform::from_xyz(0.0, 1.38, 0.0))
                    .with_tint(Color::srgb(1.0, 0.9, 0.55)),
            ]),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Sphere => "Sphere",
            Self::Torus => "Torus",
            Self::Cuboid => "Cuboid",
            Self::Tapered => "Tapered",
            Self::Lathe => "Lathe",
            Self::Lantern => "Lantern",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Palette {
    Sunset,
    Ocean,
    Forest,
    Neon,
    Ink,
}

impl Palette {
    fn colors(self) -> (Color, Color, Color) {
        match self {
            Self::Sunset => (
                Color::srgb(0.76, 0.16, 0.28),
                Color::srgb(1.0, 0.84, 0.3),
                Color::srgb(1.0, 0.62, 0.38),
            ),
            Self::Ocean => (
                Color::srgb(0.08, 0.22, 0.62),
                Color::srgb(0.28, 0.94, 0.95),
                Color::srgb(0.55, 0.96, 1.0),
            ),
            Self::Forest => (
                Color::srgb(0.1, 0.32, 0.22),
                Color::srgb(0.68, 0.95, 0.42),
                Color::srgb(0.84, 1.0, 0.58),
            ),
            Self::Neon => (
                Color::srgb(0.45, 0.12, 0.78),
                Color::srgb(1.0, 0.36, 0.76),
                Color::srgb(0.42, 0.92, 1.0),
            ),
            Self::Ink => (
                Color::srgb(0.12, 0.14, 0.2),
                Color::srgb(0.92, 0.94, 0.98),
                Color::srgb(0.65, 0.78, 1.0),
            ),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Sunset => "Sunset",
            Self::Ocean => "Ocean",
            Self::Forest => "Forest",
            Self::Neon => "Neon",
            Self::Ink => "Ink",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ShadingMode {
    DirectionalWorld,
    DirectionalLocal,
    DualRadial,
}

impl ShadingMode {
    fn label(self) -> &'static str {
        match self {
            Self::DirectionalWorld => "Dir (World)",
            Self::DirectionalLocal => "Dir (Local)",
            Self::DualRadial => "Radial",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuRing {
    Root,
    Shapes,
    Palettes,
    MixSpaces,
    Shading,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MenuItem {
    Open(MenuRing),
    Shape(HeroShape),
    Palette(Palette),
    Space(MixSpace),
    Mode(ShadingMode),
}

#[derive(Clone)]
struct Studio {
    screen: Screen,
    menu: Option<MenuRing>,
    shape: HeroShape,
    palette: Palette,
    mix_space: MixSpace,
    shading: ShadingMode,
    turntable_yaw: f32,
    light_angle: f32,
    roughness: f32,
    metallic: f32,
    noise: f32,
    stripes: f32,
    rim: f32,
}

impl Studio {
    fn initial() -> Self {
        Self {
            screen: Screen::default(),
            menu: Some(MenuRing::Root),
            shape: HeroShape::Lathe,
            palette: Palette::Sunset,
            mix_space: MixSpace::Oklab,
            shading: ShadingMode::DirectionalWorld,
            turntable_yaw: 0.35,
            light_angle: 0.65,
            roughness: 0.4,
            metallic: 0.2,
            noise: 0.0,
            stripes: 0.0,
            rim: 0.8,
        }
    }

    fn reset_material(&self) -> Self {
        Self {
            roughness: 0.4,
            metallic: 0.2,
            noise: 0.0,
            stripes: 0.0,
            rim: 0.8,
            light_angle: 0.65,
            turntable_yaw: 0.35,
            ..self.clone()
        }
    }

    fn light_dir(&self) -> Vec3 {
        Vec3::new(
            self.light_angle.cos() * 0.85,
            0.55 + 0.35 * (self.light_angle * 2.0).sin(),
            self.light_angle.sin() * 0.85,
        )
        .normalize_or(Vec3::Y)
    }

    fn hero_style(&self) -> Style {
        let (neg, pos, rim_col) = self.palette.colors();
        let mut style = match self.shading {
            ShadingMode::DirectionalWorld => Style::dual_directional(neg, pos, self.light_dir())
                .with_direction_space(DirectionSpace::World),
            ShadingMode::DirectionalLocal => Style::dual_directional(neg, pos, self.light_dir())
                .with_direction_space(DirectionSpace::Local),
            ShadingMode::DualRadial => Style::dual_radial(neg, pos),
        };
        style = style
            .with_mix_space(self.mix_space)
            .with_perceptual_roughness(self.roughness)
            .with_metallic(self.metallic);
        if self.noise > 0.01 {
            style = style.with_noise(4.5, self.noise);
        }
        if self.stripes > 0.01 {
            style = style.with_stripes(Vec3::Y, 5.0, self.stripes);
        }
        if self.rim > 0.05 {
            style = style.with_rim(rim_col, self.rim);
        }
        style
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

fn mix_space_label(space: MixSpace) -> &'static str {
    match space {
        MixSpace::Oklab => "OKLAB",
        MixSpace::Oklch => "OKLCH",
        MixSpace::LinearRgb => "Linear",
        MixSpace::Srgb => "sRGB",
        _ => "Custom",
    }
}

impl Petal<Studio> for MenuItem {
    fn name(&self) -> String {
        match self {
            Self::Open(ring) => format!("open-{ring:?}").to_lowercase(),
            Self::Shape(shape) => format!("shape-{shape:?}").to_lowercase(),
            Self::Palette(pal) => format!("pal-{pal:?}").to_lowercase(),
            Self::Space(space) => format!("space-{space:?}").to_lowercase(),
            Self::Mode(mode) => format!("mode-{mode:?}").to_lowercase(),
        }
    }

    fn label(&self, _state: &Studio) -> String {
        match self {
            Self::Open(MenuRing::Shapes) => "Shape".into(),
            Self::Open(MenuRing::Palettes) => "Palette".into(),
            Self::Open(MenuRing::MixSpaces) => "MixSpace".into(),
            Self::Open(MenuRing::Shading) => "Mode".into(),
            Self::Open(MenuRing::Root) => "Back".into(),
            Self::Shape(shape) => shape.label().into(),
            Self::Palette(pal) => pal.label().into(),
            Self::Space(space) => mix_space_label(*space).into(),
            Self::Mode(mode) => mode.label().into(),
        }
    }

    fn accent(&self) -> Color {
        match self {
            Self::Open(MenuRing::Shapes) | Self::Shape(_) => Color::srgb(0.24, 0.56, 0.88),
            Self::Open(MenuRing::Palettes) => Color::srgb(0.84, 0.36, 0.54),
            Self::Open(MenuRing::MixSpaces) | Self::Space(_) => Color::srgb(0.54, 0.38, 0.88),
            Self::Open(MenuRing::Shading) | Self::Mode(_) => Color::srgb(0.22, 0.68, 0.56),
            Self::Open(MenuRing::Root) => Color::srgb(0.36, 0.4, 0.5),
            Self::Palette(pal) => pal.colors().1,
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
                glyph::dots(4.0, &[(-5.5, 4.0), (5.5, 4.0), (0.0, -5.5)])
            }
            Self::Open(MenuRing::MixSpaces) => Shape::ring(8.5, 4.0, ShapeDetail::Low),
            Self::Open(MenuRing::Shading) => glyph::dots(6.5, &[(0.0, 0.0)]),
            Self::Open(MenuRing::Root) => glyph::dots(4.2, &[(0.0, 0.0)]),
            Self::Shape(HeroShape::Sphere) => glyph::dots(7.5, &[(0.0, 0.0)]),
            Self::Shape(HeroShape::Torus) => Shape::ring(8.5, 4.2, ShapeDetail::Low),
            Self::Shape(HeroShape::Cuboid) => {
                glyph::outline(&[(-7.0, -7.0), (7.0, -7.0), (7.0, 7.0), (-7.0, 7.0)])
            }
            Self::Shape(HeroShape::Tapered) => {
                glyph::outline(&[(-8.0, -7.0), (8.0, -7.0), (4.5, 7.0), (-4.5, 7.0)])
            }
            Self::Shape(HeroShape::Lathe) => glyph::outline(&[
                (-5.0, -8.0),
                (5.0, -8.0),
                (2.5, -2.0),
                (7.5, 6.0),
                (-7.5, 6.0),
                (-2.5, -2.0),
            ]),
            Self::Shape(HeroShape::Lantern) => glyph::outline(&[
                (0.0, 9.0),
                (7.0, 2.0),
                (5.0, -8.0),
                (-5.0, -8.0),
                (-7.0, 2.0),
            ]),
            Self::Palette(_) | Self::Space(_) | Self::Mode(_) => glyph::dots(6.0, &[(0.0, 0.0)]),
        }
    }

    fn is_active(&self, state: &Studio) -> bool {
        match self {
            Self::Open(_) => false,
            Self::Shape(shape) => state.shape == *shape,
            Self::Palette(pal) => state.palette == *pal,
            Self::Space(space) => state.mix_space == *space,
            Self::Mode(mode) => state.shading == *mode,
        }
    }

    fn press(&self, state: &Studio) -> Studio {
        match *self {
            Self::Open(ring) => Studio {
                menu: Some(ring),
                ..state.clone()
            },
            Self::Shape(shape) => Studio {
                shape,
                ..state.clone()
            },
            Self::Palette(palette) => Studio {
                palette,
                ..state.clone()
            },
            Self::Space(mix_space) => Studio {
                mix_space,
                ..state.clone()
            },
            Self::Mode(shading) => Studio {
                shading,
                ..state.clone()
            },
        }
    }
}

impl Ring<Studio> for MenuRing {
    type Item = MenuItem;

    fn name(&self) -> String {
        match self {
            Self::Root => "root".into(),
            Self::Shapes => "shapes".into(),
            Self::Palettes => "palettes".into(),
            Self::MixSpaces => "mixspaces".into(),
            Self::Shading => "shading".into(),
        }
    }

    fn items(&self, _state: &Studio) -> Vec<MenuItem> {
        match self {
            Self::Root => vec![
                MenuItem::Open(Self::Shapes),
                MenuItem::Open(Self::Palettes),
                MenuItem::Open(Self::MixSpaces),
                MenuItem::Open(Self::Shading),
            ],
            Self::Shapes => vec![
                MenuItem::Shape(HeroShape::Sphere),
                MenuItem::Shape(HeroShape::Torus),
                MenuItem::Shape(HeroShape::Cuboid),
                MenuItem::Shape(HeroShape::Tapered),
                MenuItem::Shape(HeroShape::Lathe),
                MenuItem::Shape(HeroShape::Lantern),
                MenuItem::Open(Self::Root),
            ],
            Self::Palettes => vec![
                MenuItem::Palette(Palette::Sunset),
                MenuItem::Palette(Palette::Ocean),
                MenuItem::Palette(Palette::Forest),
                MenuItem::Palette(Palette::Neon),
                MenuItem::Palette(Palette::Ink),
                MenuItem::Open(Self::Root),
            ],
            Self::MixSpaces => vec![
                MenuItem::Space(MixSpace::Oklab),
                MenuItem::Space(MixSpace::Oklch),
                MenuItem::Space(MixSpace::LinearRgb),
                MenuItem::Space(MixSpace::Srgb),
                MenuItem::Open(Self::Root),
            ],
            Self::Shading => vec![
                MenuItem::Mode(ShadingMode::DirectionalWorld),
                MenuItem::Mode(ShadingMode::DirectionalLocal),
                MenuItem::Mode(ShadingMode::DualRadial),
                MenuItem::Open(Self::Root),
            ],
        }
    }

    fn all(_state: &Studio) -> Vec<Self> {
        vec![
            Self::Root,
            Self::Shapes,
            Self::Palettes,
            Self::MixSpaces,
            Self::Shading,
        ]
    }
}

impl RadialHost for Studio {
    type Ring = MenuRing;

    fn menu(&self) -> Option<MenuRing> {
        self.menu
    }

    fn root(&self) -> MenuRing {
        MenuRing::Root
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
        format!(
            "{}  |  {}  |  {}  |  {}",
            self.shape.label(),
            self.palette.label(),
            mix_space_label(self.mix_space),
            self.shading.label(),
        )
    }
}

fn slider_value_to_x(value: f32, min: f32, max: f32) -> f32 {
    let t = ((value - min) / (max - min)).clamp(0.0, 1.0);
    SLIDER_X + (t * 2.0 - 1.0) * SLIDER_HALF_WIDTH
}

#[allow(clippy::too_many_arguments)]
fn push_slider(
    view: &mut View<Studio>,
    id: &str,
    y: f32,
    value: f32,
    min: f32,
    max: f32,
    color: Color,
    apply: impl Fn(&Studio, f32) -> Studio + Clone + Send + Sync + 'static,
) {
    let track_pos = Vec3::new(SLIDER_X, y, 0.0);
    let knob_x = slider_value_to_x(value, min, max);
    let knob_pos = Vec3::new(knob_x, y, 0.16);
    let span = SLIDER_HALF_WIDTH * 2.0;

    view.push(
        ViewNode::cuboid(format!("{id}-track"), Vec3::new(span + 0.16, 0.11, 0.1), 0.04)
            .at(track_pos)
            .with_style(Style::opaque(Color::srgb(0.22, 0.25, 0.33))),
    );
    view.push(
        ViewNode::sphere(format!("{id}-knob"), 0.2)
            .at(knob_pos)
            .with_overshoot(0.1)
            .with_style(Style::dual_directional_up(
                Color::srgb(0.18, 0.2, 0.28),
                color,
            ))
            .draggable_in(DragSpace::axis(knob_pos, Dir3::X), move || {
                let apply = apply.clone();
                along_axis(move |s: &Studio, dist: f32| {
                    let delta = (dist / span) * (max - min);
                    apply(s, delta)
                })
                .snap(Snap::step(0.05))
                .into()
            }),
    );
}

impl Studio {
    fn build_view(&self) -> View<Studio> {
        let state = self;
        let mut view = View::new();
        let (_, pos_col, rim_col) = state.palette.colors();

    // Subtle studio floor slab beneath the pedestal.
    view.push(
        ViewNode::cylinder("studio-floor", 2.8, 0.08)
            .at(Vec3::new(HERO_CENTER.x, -1.48, 0.0))
            .with_style(Style::dual_directional_up(
                Color::srgb(0.11, 0.13, 0.18),
                Color::srgb(0.17, 0.2, 0.27),
            )),
    );

    // Draggable turntable ring: drag around Y to rotate the hero sculpture.
    let turntable_pos = Vec3::new(HERO_CENTER.x, -1.32, 0.0);
    view.push(
        ViewNode::grad(
            "turntable-ring",
            Shape::torus(1.58, 0.09, 0.0, TAU, ShapeDetail::High),
        )
        .at(turntable_pos)
        .with_style(Style::dual_directional_up(
            Color::srgb(0.24, 0.34, 0.54),
            Color::srgb(0.55, 0.82, 1.0),
        ))
        .draggable_in(DragSpace::plane(turntable_pos, Dir3::Y), || {
            around_axis(|s: &Studio, angle: f32| Studio {
                turntable_yaw: (s.turntable_yaw + angle).rem_euclid(TAU),
                ..s.clone()
            })
            .snap(Snap::NONE)
            .into()
        }),
    );

    // Hero procedural gradmesh sculpture!
    view.push(
        ViewNode::grad("hero-sculpture", state.shape.build())
            .at(HERO_CENTER)
            .with_rotation(Quat::from_rotation_y(state.turntable_yaw))
            .with_overshoot(0.15)
            .with_style(state.hero_style()),
    );

    // Orbiting gradient-direction handle (drag around Y to steer Style::dual_directional).
    let light_dir = state.light_dir();
    let orb_pos = HERO_CENTER + light_dir * LIGHT_ORBIT_RADIUS;
    view.push(
        ViewNode::sphere("light-handle", 0.22)
            .at(orb_pos)
            .with_style(
                Style::opaque(pos_col)
                    .with_emissive(Color::srgb(1.0, 0.9, 0.55).into())
                    .with_rim(rim_col, 2.0),
            )
            .draggable_in(DragSpace::plane(HERO_CENTER, Dir3::Y), || {
                around_axis(|s: &Studio, angle: f32| Studio {
                    light_angle: (s.light_angle + angle).rem_euclid(TAU),
                    ..s.clone()
                })
                .snap(Snap::NONE)
                .into()
            }),
    );

    // Console backdrop plate on the right side for the 5 material sliders + reset button.
    view.push(
        ViewNode::cuboid("console-plate", Vec3::new(3.3, 4.4, 0.14), 0.12)
            .at(Vec3::new(SLIDER_X, 0.35, -0.14))
            .with_style(Style::dual_directional_up(
                Color::srgb(0.12, 0.14, 0.19),
                Color::srgb(0.17, 0.2, 0.27),
            )),
    );

    push_slider(
        &mut view,
        "roughness",
        1.95,
        state.roughness,
        0.05,
        1.0,
        Color::srgb(0.95, 0.62, 0.28),
        |s, d| Studio {
            roughness: (s.roughness + d).clamp(0.05, 1.0),
            ..s.clone()
        },
    );
    push_slider(
        &mut view,
        "metallic",
        1.25,
        state.metallic,
        0.0,
        1.0,
        Color::srgb(0.62, 0.78, 1.0),
        |s, d| Studio {
            metallic: (s.metallic + d).clamp(0.0, 1.0),
            ..s.clone()
        },
    );
    push_slider(
        &mut view,
        "noise",
        0.55,
        state.noise,
        0.0,
        0.5,
        Color::srgb(0.38, 0.9, 0.56),
        |s, d| Studio {
            noise: (s.noise + d).clamp(0.0, 0.5),
            ..s.clone()
        },
    );
    push_slider(
        &mut view,
        "stripes",
        -0.15,
        state.stripes,
        0.0,
        0.45,
        Color::srgb(0.86, 0.45, 0.96),
        |s, d| Studio {
            stripes: (s.stripes + d).clamp(0.0, 0.45),
            ..s.clone()
        },
    );
    push_slider(
        &mut view,
        "rim",
        -0.85,
        state.rim,
        0.0,
        3.0,
        Color::srgb(1.0, 0.48, 0.68),
        |s, d| Studio {
            rim: (s.rim + d).clamp(0.0, 3.0),
            ..s.clone()
        },
    );

    // One-click Reset button on the console.
    let reset_target = state.reset_material();
    view.push(
        ViewNode::cuboid("reset-btn", Vec3::new(1.5, 0.44, 0.14), 0.1)
            .at(Vec3::new(SLIDER_X, -1.52, 0.08))
            .with_style(Style::dual_directional_up(
                Color::srgb(0.38, 0.2, 0.24),
                Color::srgb(0.88, 0.36, 0.4),
            ))
            .draggable(move || button(reset_target.clone(), 0.25)),
    );

        // Radial menu HUD in the bottom-left corner.
        let theme = Theme::default();
        let layout = Layout::new(state.screen(), theme);
        push_menu(&mut view, state, &layout, &theme);

        view
    }
}

fn studio_labels(state: &Studio, _view: &View<Studio>) -> Vec<Label> {
    vec![
        Label::new("lbl-light", "Gradient Dir", "light-handle")
            .with_offset(Vec2::new(0.0, 36.0)),
        Label::new("lbl-turn", "Drag ring to spin", "turntable-ring")
            .with_offset(Vec2::new(0.0, -18.0)),
        Label::new(
            "lbl-rough",
            format!("Roughness: {:.2}", state.roughness),
            "roughness-track",
        )
        .with_offset(Vec2::new(0.0, 22.0)),
        Label::new(
            "lbl-metal",
            format!("Metallic: {:.2}", state.metallic),
            "metallic-track",
        )
        .with_offset(Vec2::new(0.0, 22.0)),
        Label::new(
            "lbl-noise",
            format!("Noise: {:.2}", state.noise),
            "noise-track",
        )
        .with_offset(Vec2::new(0.0, 22.0)),
        Label::new(
            "lbl-stripes",
            format!("Stripes: {:.2}", state.stripes),
            "stripes-track",
        )
        .with_offset(Vec2::new(0.0, 22.0)),
        Label::new("lbl-rim", format!("Rim Glow: {:.2}", state.rim), "rim-track")
            .with_offset(Vec2::new(0.0, 22.0)),
        Label::new("lbl-reset", "Reset", "reset-btn"),
    ]
}

fn spawn_scene(mut commands: Commands) {
    let layers = RenderLayers::from_layers(&[0, GIZMO_LAYER]);
    commands.spawn((
        SceneCamera,
        Camera3d::default(),
        layers,
        HudProjectionCamera,
        Transform::from_xyz(0.55, 2.25, 8.6).looking_at(Vec3::new(0.45, 0.2, 0.0), Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 13_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(4.5, 8.0, 6.5).looking_at(HERO_CENTER, Vec3::Y),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: 4_500.0,
            color: Color::srgb(0.7, 0.82, 1.0),
            ..default()
        },
        Transform::from_xyz(-6.0, 4.0, -4.0).looking_at(HERO_CENTER, Vec3::Y),
    ));
    commands.insert_resource(GlobalAmbientLight {
        color: Color::srgb(0.56, 0.6, 0.72),
        brightness: 420.0,
        affects_lightmapped_meshes: false,
    });
    spawn_hud_camera(&mut commands, HUD_HEIGHT);
}

fn studio_world(at: Vec3) -> Point {
    through_camera::<SceneCamera>(move |_| Some(at))
}

fn studio_offset(id: &'static str, offset: Vec3) -> Point {
    through_camera::<SceneCamera>(move |world| {
        let pos = world
            .resource::<DragModel<Studio>>()
            .view()
            .world_position(id)?;
        Some(pos + offset)
    })
}

fn studio_hud(id: String) -> Point {
    through_camera::<HudCamera>(move |world| {
        let pos = world
            .resource::<DragModel<Studio>>()
            .view()
            .world_position(&id)?;
        Some(pos.truncate().extend(0.0))
    })
}

/// Interactive tour of the studio: spin the turntable, steer the gradient beacon, tune Stripes
/// and Noise sliders, switch to the compound Lantern shape, and swap to the Ocean palette.
fn scripted_tour() -> Tour {
    let ring_y = -1.32;
    let ring_r = 1.58;
    let ring_start = Vec3::new(HERO_CENTER.x, ring_y, ring_r);
    let ring_end = Vec3::new(HERO_CENTER.x + ring_r * 0.9, ring_y, ring_r * 0.43);
    Tour::new()
        .wait(0.3)
        // 1. Spin the turntable ring around Y.
        .drag(studio_world(ring_start), [studio_world(ring_end)])
        .wait(0.3)
        // 2. Orbit the gradient direction beacon around the sculpture.
        .drag(
            node::<Studio, SceneCamera>("light-handle"),
            [studio_offset("light-handle", Vec3::new(-2.4, 0.0, 0.5))],
        )
        .wait(0.3)
        // 3. Slide Stripes and Noise knobs right to reveal procedural surface effects.
        .drag(
            node::<Studio, SceneCamera>("stripes-knob"),
            [studio_offset("stripes-knob", Vec3::new(1.4, 0.0, 0.0))],
        )
        .wait(0.25)
        .drag(
            node::<Studio, SceneCamera>("noise-knob"),
            [studio_offset("noise-knob", Vec3::new(1.2, 0.0, 0.0))],
        )
        .wait(0.3)
        // 4. Switch shape via the open radial menu (Root -> Shapes -> Lantern).
        .click(studio_hud(petal_id::<Studio>(
            &MenuRing::Root,
            &MenuItem::Open(MenuRing::Shapes),
        )))
        .wait(0.45)
        .click(studio_hud(petal_id::<Studio>(
            &MenuRing::Shapes,
            &MenuItem::Shape(HeroShape::Lantern),
        )))
        .wait(0.45)
        // 5. Reopen radial menu and switch palette (Hub -> Palettes -> Ocean).
        .click(studio_hud("menu/hub".into()))
        .wait(0.45)
        .click(studio_hud(petal_id::<Studio>(
            &MenuRing::Root,
            &MenuItem::Open(MenuRing::Palettes),
        )))
        .wait(0.45)
        .click(studio_hud(petal_id::<Studio>(
            &MenuRing::Palettes,
            &MenuItem::Palette(Palette::Ocean),
        )))
        .wait(0.55)
}

fn setup_app(app: &mut App) {
    let theme = Theme::default();
    app.insert_resource(ClearColor(Color::srgb(0.07, 0.08, 0.12)))
        .add_plugins(
            DraggablePlugin::new(Studio::initial(), Studio::build_view)
                .with_transition_duration(theme.tween_seconds),
        )
        .add_plugins(HudPlugin::<Studio>::new(HUD_HEIGHT))
        .add_plugins(RadialMenuPlugin::<Studio>::new(theme))
        .insert_resource(LabelsResource::<Studio>::new(studio_labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<Studio>::default())
        .add_systems(Startup, spawn_scene);
}

/// Run this example. Called by the WASM / showcase runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("gradmesh_studio"));
    setup_app(app);
    app.add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(AutoScreenshotPlugin::new("screenshot_gradmesh_studio.gif").animation(600));
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_shapes_and_palettes_updates_state() {
        let s0 = Studio::initial();
        let s1 = MenuItem::Shape(HeroShape::Lantern).press(&s0);
        assert_eq!(s1.shape, HeroShape::Lantern);
        let s2 = MenuItem::Palette(Palette::Ocean).press(&s1);
        assert_eq!(s2.palette, Palette::Ocean);
        let s3 = MenuItem::Space(MixSpace::Oklch).press(&s2);
        assert_eq!(s3.mix_space, MixSpace::Oklch);
    }

    #[test]
    fn hero_shapes_build_non_empty_meshes() {
        for shape in [
            HeroShape::Sphere,
            HeroShape::Torus,
            HeroShape::Cuboid,
            HeroShape::Tapered,
            HeroShape::Lathe,
            HeroShape::Lantern,
        ] {
            let mesh = shape.build().build();
            assert!(
                mesh.count_vertices() > 0,
                "{shape:?} produced empty mesh"
            );
        }
    }

    #[test]
    fn studio_view_contains_hero_sliders_and_reset() {
        let view = Studio::initial().build_view();
        for id in [
            "hero-sculpture",
            "turntable-ring",
            "light-handle",
            "roughness-knob",
            "metallic-knob",
            "noise-knob",
            "stripes-knob",
            "rim-knob",
            "reset-btn",
        ] {
            assert!(view.get(id).is_some(), "missing node {id}");
        }
    }

    #[test]
    fn tour_interactions_hit_turntable_light_sliders_and_radial_menu() {
        use crate::common::mouse::Mouse;

        let mut mouse = Mouse::<Studio, SceneCamera>::new(setup_app);
        let yaw0 = mouse.state().turntable_yaw;
        let ring_start = mouse.scene_point(Vec3::new(HERO_CENTER.x, -1.32, 1.58));
        let ring_end = mouse.scene_point(Vec3::new(HERO_CENTER.x + 1.58 * 0.9, -1.32, 1.58 * 0.43));
        mouse.drag(ring_start, &[ring_start.lerp(ring_end, 0.5), ring_end]);
        assert!(
            (mouse.state().turntable_yaw - yaw0).abs() > 0.1,
            "turntable should spin: {} -> {}",
            yaw0,
            mouse.state().turntable_yaw
        );

        let light0 = mouse.state().light_angle;
        let light_pos = mouse
            .app
            .world()
            .resource::<DragModel<Studio>>()
            .view()
            .world_position("light-handle")
            .unwrap();
        let l0 = mouse.scene_point(light_pos);
        let l1 = mouse.scene_point(light_pos + Vec3::new(-2.4, 0.0, 0.5));
        mouse.drag(l0, &[l0.lerp(l1, 0.5), l1]);
        assert!(
            (mouse.state().light_angle - light0).abs() > 0.1,
            "light handle should orbit: {} -> {}",
            light0,
            mouse.state().light_angle
        );

        let s_pos = mouse
            .app
            .world()
            .resource::<DragModel<Studio>>()
            .view()
            .world_position("stripes-knob")
            .unwrap();
        let s0 = mouse.scene_point(s_pos);
        let s1 = mouse.scene_point(s_pos + Vec3::new(1.4, 0.0, 0.0));
        mouse.drag(s0, &[s0.lerp(s1, 0.5), s1]);
        assert!(
            mouse.state().stripes > 0.1,
            "stripes slider should increase: {}",
            mouse.state().stripes
        );

        mouse.click(&petal_id::<Studio>(
            &MenuRing::Root,
            &MenuItem::Open(MenuRing::Shapes),
        ));
        mouse.click(&petal_id::<Studio>(
            &MenuRing::Shapes,
            &MenuItem::Shape(HeroShape::Lantern),
        ));
        assert_eq!(mouse.state().shape, HeroShape::Lantern);

        mouse.click("menu/hub");
        mouse.click(&petal_id::<Studio>(
            &MenuRing::Root,
            &MenuItem::Open(MenuRing::Palettes),
        ));
        mouse.click(&petal_id::<Studio>(
            &MenuRing::Palettes,
            &MenuItem::Palette(Palette::Ocean),
        ));
        assert_eq!(mouse.state().palette, Palette::Ocean);
    }
}
