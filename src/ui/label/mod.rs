//! Text labels that follow `ViewNode`s, so a draggable shape can have a readable name.
//!
//! The engine blends views by id, but `Text2d` entities are not part of the view -- they are
//! ordinary ECS entities that a sync system keeps in step with the view. This module provides
//! [`LabelPlugin`], which runs that sync system for any view.
//!
//! The user inserts [`LabelsResource`] with a function that returns the labels for the current
//! state, then adds [`LabelPlugin`] to run the sync system. Each label has a stable key, the
//! text to show, and the parent node id it follows. The plugin spawns one `Text2d` entity per
//! label, removes it when the label is gone, and updates its text when the state changes.
//!
//! Labels are drawn in screen space. The plugin projects the parent node through the scene
//! camera and places the text at that pixel, so the text always has the size in pixels that the
//! label asks for, whatever the window size or the scaling mode of the camera.
//! Because the projection comes from the camera itself, flat, isometric and perspective scenes
//! all work. A label whose node is behind the camera or outside its depth range is hidden.
//!
//! The scene camera is the active camera with the highest order that renders layer 0, the
//! layer nodes are drawn on by default. The labels are drawn by a camera of their own on the
//! layer given to [`LabelsResource`], which no scene camera may render, or the text would be
//! drawn twice.
//!
//! The labels function runs when the [`DragModel`] changes, not every frame, and the plugin
//! touches the text entities only when the state or the scene camera changed, so a frame in
//! which nothing moved costs no more with ten thousand labels than with one. The function must
//! therefore depend on its two arguments alone. When the state changes, the plugin finds the
//! world position of every label with one pass over the nodes of the view.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
//! use bevy_composable_dragging::{DraggablePlugin, View, ViewNode};
//!
//! #[derive(Clone)]
//! struct Editor {
//!     nodes: Vec<(u32, String)>,
//! }
//!
//! fn view(state: &Editor) -> View<Editor> {
//!     let mut view = View::new();
//!     for (id, _name) in &state.nodes {
//!         view.push(
//!             ViewNode::rectangle(format!("node-{id}"), Vec2::new(80.0, 60.0))
//!                 .at_xy(Vec2::new(*id as f32 * 100.0, 0.0)),
//!         );
//!     }
//!     view
//! }
//!
//! fn labels(state: &Editor, _view: &View<Editor>) -> Vec<Label> {
//!     state
//!         .nodes
//!         .iter()
//!         .map(|(id, name)| Label::new(format!("label-{id}"), name.clone(), format!("node-{id}")))
//!         .collect()
//! }
//!
//! App::new()
//!     .add_plugins(DefaultPlugins)
//!     .add_plugins(DraggablePlugin::new(Editor { nodes: vec![(0, "Start".into())] }, view))
//!     .insert_resource(LabelsResource::<Editor>::new(labels, 3))
//!     .add_plugins(LabelPlugin::<Editor>::default())
//!     .run();
//! ```

use std::collections::HashMap;
use std::marker::PhantomData;

use bevy::camera::visibility::RenderLayers;
use bevy::ecs::entity::Entity;
use bevy::ecs::system::Commands;
use bevy::math::Vec3;
use bevy::prelude::*;
use bevy::sprite::Anchor;
use bevy::window::PrimaryWindow;

use crate::core::View;
use crate::{DragModel, DraggableActive};

mod layout;

use layout::{DEFAULT_MIN_FONT_SIZE, resolve_typography};

/// The default font size of a label, in pixels.
const DEFAULT_LABEL_SIZE: f32 = 14.0;

/// The default depth of labels in the label camera.
const DEFAULT_LABEL_DEPTH: f32 = 1.0;

/// The default order of the label camera, high so that the text is drawn over every other camera.
const DEFAULT_LABEL_CAMERA_ORDER: isize = 1000;

/// How a [`Label`]'s anchor position is mapped into the label camera's logical pixel space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LabelSpace {
    /// Project the label's world position through the active camera rendering
    /// [`LabelsResource::scene_layer`] (default: layer `0`).
    #[default]
    SceneProjected,
    /// Position the label from a 2D HUD node's transform on `layer`: projects through the active
    /// camera rendering `layer` when present (handling HUD scaling modes such as
    /// [`HudPlugin`](crate::hud::HudPlugin)), or uses the node's `(x, y)` coordinates directly in
    /// logical pixels when no camera renders `layer`.
    HudLayer(usize),
}

/// Describes one text label.
///
/// The key identifies the label across frames so the plugin keeps the same entity. The text is
/// the string shown. The parent is the `ViewNode` id the label follows; when `None`, the label
/// sits at a fixed world position.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// Names the label, so its entity is kept from one frame to the next.
    pub key: String,
    /// The text to display.
    pub text: String,
    /// The `ViewNode` id this label follows. When `None`, the label stays at a fixed position.
    pub parent: Option<String>,
    /// The world position of the label, used only when `parent` is `None`.
    pub at: Option<Vec3>,
    /// Where the text sits relative to the projected position, in pixels with y pointing up.
    /// The default centers the text on the node.
    pub offset: Vec2,
    /// The color of the text.
    pub color: Color,
    /// The font size in pixels.
    pub font_size: f32,
    /// The render layer of the label.
    pub layer: usize,
    /// Optional coordinate space override. `None` inherits [`LabelsResource::default_space`]
    /// (which defaults to [`LabelSpace::SceneProjected`]).
    pub space: Option<LabelSpace>,
    /// Optional viewport edge margin (in logical pixels) to clamp the projected label inside the
    /// scene camera viewport. `None` leaves off-screen labels unclamped.
    pub clamp_margin: Option<Vec2>,
    /// Optional world-space `(width, height)` box around the label anchor that the text scales
    /// down to fit inside after projecting into logical pixels. `None` keeps fixed `font_size`
    /// behavior.
    pub fit_world_box: Option<Vec2>,
    /// Minimum logical pixel font size allowed when [`fit_world_box`](Self::fit_world_box) is set.
    /// If neither `text` nor any entry in [`fallbacks`](Self::fallbacks) fits at or above this
    /// size, the label is hidden. Default is `8.0`.
    pub min_font_size: f32,
    /// When `true` and [`fit_world_box`](Self::fit_world_box) is set, rotates the label 90 degrees
    /// counter-clockwise whenever a tall narrow box yields a strictly larger readable font size.
    pub allow_rotate_90: bool,
    /// Ordered fallback strings (from richer descriptions down to short identifiers) tried after
    /// `text` when [`fit_world_box`](Self::fit_world_box) is set. The plugin selects the earliest
    /// string that still fits at or above [`min_font_size`](Self::min_font_size).
    pub fallbacks: Vec<String>,
}

impl Label {
    /// Creates a label centered on the node with id `parent`.
    #[must_use]
    pub fn new(key: impl Into<String>, text: impl Into<String>, parent: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            text: text.into(),
            parent: Some(parent.into()),
            at: None,
            offset: Vec2::ZERO,
            color: Color::WHITE,
            font_size: DEFAULT_LABEL_SIZE,
            layer: 0,
            space: None,
            clamp_margin: None,
            fit_world_box: None,
            min_font_size: DEFAULT_MIN_FONT_SIZE,
            allow_rotate_90: false,
            fallbacks: Vec::new(),
        }
    }

    /// Creates a label at a fixed world position.
    #[must_use]
    pub fn at(key: impl Into<String>, text: impl Into<String>, at: Vec3) -> Self {
        Self {
            key: key.into(),
            text: text.into(),
            parent: None,
            at: Some(at),
            offset: Vec2::ZERO,
            color: Color::WHITE,
            font_size: DEFAULT_LABEL_SIZE,
            layer: 0,
            space: None,
            clamp_margin: None,
            fit_world_box: None,
            min_font_size: DEFAULT_MIN_FONT_SIZE,
            allow_rotate_90: false,
            fallbacks: Vec::new(),
        }
    }

    /// Moves the text by `offset` pixels from the projected position, with y pointing up.
    #[must_use]
    pub fn with_offset(mut self, offset: Vec2) -> Self {
        self.offset = offset;
        self
    }

    /// Sets the text color.
    #[must_use]
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Sets the font size in pixels.
    #[must_use]
    pub fn with_font_size(mut self, size: f32) -> Self {
        self.font_size = size.max(1.0);
        self
    }

    /// Sets the render layer.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.layer = layer;
        self
    }

    /// Sets how this label's anchor position is mapped into pixel space.
    #[must_use]
    pub fn in_space(mut self, space: LabelSpace) -> Self {
        self.space = Some(space);
        self
    }

    /// Positions this label in the 2D HUD space of `hud_layer` instead of projecting through the
    /// 3D scene camera.
    #[must_use]
    pub fn in_hud_layer(mut self, hud_layer: usize) -> Self {
        self.space = Some(LabelSpace::HudLayer(hud_layer));
        self
    }

    /// Clamps the projected label pixel to stay at least `margin` logical pixels inside the scene
    /// camera's viewport edges.
    #[must_use]
    pub fn clamped(mut self, margin: Vec2) -> Self {
        self.clamp_margin = Some(margin.max(Vec2::ZERO));
        self
    }

    /// Fits the label inside the projected pixel footprint of a world-space `(width, height)` box,
    /// scaling down from [`font_size`](Self::font_size) as needed and hiding when no tier reaches
    /// [`min_font_size`](Self::min_font_size).
    #[must_use]
    pub fn with_fit_world_box(mut self, world_box: Vec2) -> Self {
        let w = if world_box.x.is_finite() {
            world_box.x.max(0.0)
        } else {
            0.0
        };
        let h = if world_box.y.is_finite() {
            world_box.y.max(0.0)
        } else {
            0.0
        };
        self.fit_world_box = Some(Vec2::new(w, h));
        self
    }

    /// Sets the minimum readable logical font size (clamped to `>= 1.0`) used with
    /// [`with_fit_world_box`](Self::with_fit_world_box).
    #[must_use]
    pub fn with_min_font_size(mut self, size: f32) -> Self {
        self.min_font_size = if size.is_finite() {
            size.max(1.0)
        } else {
            DEFAULT_MIN_FONT_SIZE
        };
        self
    }

    /// Enables or disables automatic 90-degree rotation when a tall narrow fitted box yields
    /// strictly larger readable typography.
    #[must_use]
    pub fn with_allow_rotate_90(mut self, allow: bool) -> Self {
        self.allow_rotate_90 = allow;
        self
    }

    /// Sets ordered fallback strings tried after [`text`](Self::text) when fitting inside
    /// [`fit_world_box`](Self::fit_world_box).
    #[must_use]
    pub fn with_fallbacks<I, T>(mut self, fallbacks: I) -> Self
    where
        I: IntoIterator<Item = T>,
        T: Into<String>,
    {
        self.fallbacks = fallbacks.into_iter().map(Into::into).collect();
        self
    }
}

/// Marks a Text2d entity managed by the label plugin.
#[derive(Component, Debug)]
pub struct LabelMarker(pub String);

/// Marks the camera spawned by [`LabelPlugin`] so it can be queried or excluded.
#[derive(Component)]
pub struct LabelCamera;

/// Associates a managed [`LabelMarker`] or [`LabelCamera`] entity with a specific state type `S`
/// so multiple [`LabelPlugin`] instances coexist cleanly and [`DraggableActive<S>`] toggles only
/// `S`'s labels.
#[derive(Component, Debug)]
pub struct LabelScope<S: 'static>(PhantomData<fn() -> S>);

impl<S: 'static> Default for LabelScope<S> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

/// The query type for existing label entities belonging to state `S`.
type LabelQuery<'w, 's, S> = Query<
    'w,
    's,
    (
        Entity,
        &'static LabelMarker,
        &'static mut Text2d,
        &'static mut Transform,
        &'static mut Visibility,
        &'static mut TextColor,
        &'static mut TextFont,
        &'static mut RenderLayers,
    ),
    With<LabelScope<S>>,
>;

/// The query type for the cameras that may draw the scene.
type SceneCameras<'w, 's> = Query<
    'w,
    's,
    (
        &'static Camera,
        &'static Projection,
        &'static GlobalTransform,
        Option<&'static RenderLayers>,
    ),
    (Without<LabelCamera>, Without<LabelMarker>),
>;

/// The labels function stored as a resource by [`LabelPlugin`].
///
/// Insert this resource with your labels function, then add [`LabelPlugin`] to run the sync
/// system. The plugin calls the function when the [`DragModel`] changes or this resource does,
/// so the function must depend on its two arguments alone.
#[derive(Resource)]
pub struct LabelsResource<S> {
    /// The function that returns the labels for the current state and view.
    #[allow(clippy::type_complexity)]
    pub labels_fn: Box<dyn Fn(&S, &View<S>) -> Vec<Label> + Send + Sync>,
    /// The render layer of the labels and of the camera that draws them. No scene camera may
    /// render it, or the text would be drawn a second time at the wrong size.
    pub layer: usize,
    /// The render layer of the scene camera used to project labels into screen space. Default is `0`.
    pub scene_layer: usize,
    /// Default positioning space for labels whose [`Label::space`] is `None`.
    pub default_space: LabelSpace,
    /// The depth of labels along the camera view direction. Positive values place labels in front
    /// of the scene; negative values behind. Default is 1.0.
    pub depth: f32,
    /// The render order of the label camera. Higher values render later (on top). Default is 1000.
    pub camera_order: isize,
    _marker: PhantomData<fn() -> S>,
}

impl<S> LabelsResource<S> {
    /// Creates a new labels resource with the given function and layer.
    #[must_use]
    pub fn new(
        labels_fn: impl Fn(&S, &View<S>) -> Vec<Label> + Send + Sync + 'static,
        layer: usize,
    ) -> Self {
        Self {
            labels_fn: Box::new(labels_fn),
            layer,
            scene_layer: 0,
            default_space: LabelSpace::SceneProjected,
            depth: DEFAULT_LABEL_DEPTH,
            camera_order: DEFAULT_LABEL_CAMERA_ORDER,
            _marker: PhantomData,
        }
    }

    /// Sets the render layer of the scene camera to project labels through (`0` by default).
    #[must_use]
    pub fn with_scene_layer(mut self, layer: usize) -> Self {
        self.scene_layer = layer;
        self
    }

    /// Sets the default [`LabelSpace`] for labels that do not override [`Label::space`].
    #[must_use]
    pub fn with_default_space(mut self, space: LabelSpace) -> Self {
        self.default_space = space;
        self
    }

    /// Convenience for [`with_default_space`](Self::with_default_space) with
    /// [`LabelSpace::HudLayer`], positioning labels on the given 2D HUD layer by default without
    /// requiring a 3D scene camera.
    #[must_use]
    pub fn with_hud_layer(mut self, hud_layer: usize) -> Self {
        self.default_space = LabelSpace::HudLayer(hud_layer);
        self
    }

    /// Sets the depth of labels along the camera view direction.
    #[must_use]
    pub fn with_depth(mut self, depth: f32) -> Self {
        self.depth = depth;
        self
    }

    /// Sets the render order of the label camera.
    #[must_use]
    pub fn with_camera_order(mut self, order: isize) -> Self {
        self.camera_order = order;
        self
    }
}

/// What it takes to turn a world position into a pixel of the scene camera.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SceneView {
    /// The transform from world space to the clip space of the camera.
    clip_from_world: Mat4,
    /// The size of the viewport in logical pixels.
    viewport: Vec2,
    /// Camera world-space right basis vector (perpendicular to camera forward).
    right: Vec3,
    /// Camera world-space up basis vector (perpendicular to camera forward).
    up: Vec3,
}

impl SceneView {
    /// The pixel of `world` relative to the center of the viewport, with y pointing up, or
    /// `None` when the point is behind the camera or outside its depth range.
    fn project(&self, world: Vec3) -> Option<Vec2> {
        let ndc = self.clip_from_world.project_point3(world);
        (ndc.is_finite() && (0.0..=1.0).contains(&ndc.z))
            .then(|| ndc.truncate() * self.viewport / 2.0)
    }

    /// Projected screen-space `(width_px, height_px)` footprint of a camera-aligned `world_box`
    /// centered at `world`.
    fn project_box(&self, world: Vec3, world_box: Vec2) -> Option<Vec2> {
        if !world_box.is_finite() {
            return None;
        }
        let half = world_box.max(Vec2::ZERO) * 0.5;
        let left = self.project(world - self.right * half.x)?;
        let right = self.project(world + self.right * half.x)?;
        let down = self.project(world - self.up * half.y)?;
        let up = self.project(world + self.up * half.y)?;
        Some(Vec2::new(right.distance(left), up.distance(down)))
    }
}

/// Finds the camera that draws the scene: the active one with the highest order that renders
/// `scene_layer`.
fn find_scene_view(
    cameras: &SceneCameras,
    windows: &Query<&Window, With<PrimaryWindow>>,
    scene_layer: usize,
) -> Option<SceneView> {
    let target_layer = RenderLayers::layer(scene_layer);
    let (camera, projection, transform, _) = cameras
        .iter()
        .filter(|(camera, _, _, layers)| {
            camera.is_active && layers.map_or(scene_layer == 0, |l| l.intersects(&target_layer))
        })
        .max_by_key(|(camera, _, _, _)| camera.order)?;
    let viewport = camera
        .logical_viewport_size()
        .or_else(|| windows.single().ok().map(Window::size))?;
    let mut projection = projection.clone();
    projection.update(viewport.x, viewport.y);
    Some(SceneView {
        clip_from_world: projection.get_clip_from_view() * Mat4::from(transform.affine().inverse()),
        viewport,
        right: transform.right().as_vec3(),
        up: transform.up().as_vec3(),
    })
}

/// Resolved placement and typography for one visible label.
struct PlacedLabel<'a> {
    pixel: Vec2,
    text: &'a str,
    font_size: f32,
    rotation: Quat,
}

/// The world position a label is attached to: its parent node when that exists in the view,
/// otherwise its fixed position.
fn label_world_position(worlds: &HashMap<&str, Transform>, label: &Label) -> Option<Vec3> {
    label
        .parent
        .as_deref()
        .and_then(|parent| worlds.get(parent))
        .map(|world| world.translation)
        .or(label.at)
}

/// Resolves the screen pixel, text tier, font size, and rotation of `label`, or `None` when it
/// is off-camera or fails to fit above [`Label::min_font_size`].
fn resolve_label_placement<'a>(
    world: Option<Vec3>,
    label: &'a Label,
    default_space: LabelSpace,
    scene_layer: usize,
    views: &[(usize, Option<SceneView>)],
    window_size: Option<Vec2>,
) -> Option<PlacedLabel<'a>> {
    let world = world?;
    let space = label.space.unwrap_or(default_space);
    let (mut pixel, viewport, projected_box) = match space {
        LabelSpace::SceneProjected => {
            let scene = lookup_view(views, scene_layer)?;
            let pixel = scene.project(world)? + label.offset;
            let box_px = label
                .fit_world_box
                .and_then(|world_box| scene.project_box(world, world_box));
            if label.fit_world_box.is_some() && box_px.is_none() {
                return None;
            }
            (pixel, Some(scene.viewport), box_px)
        }
        LabelSpace::HudLayer(hud_layer) => {
            if let Some(hud_view) = lookup_view(views, hud_layer) {
                let pixel = hud_view.project(world)? + label.offset;
                let box_px = label
                    .fit_world_box
                    .and_then(|world_box| hud_view.project_box(world, world_box));
                if label.fit_world_box.is_some() && box_px.is_none() {
                    return None;
                }
                (pixel, Some(hud_view.viewport), box_px)
            } else {
                // Direct 2D HUD fallback when no camera renders `hud_layer`.
                if !world.is_finite() {
                    return None;
                }
                let box_px = label
                    .fit_world_box
                    .map(|world_box| world_box.max(Vec2::ZERO));
                (world.truncate() + label.offset, window_size, box_px)
            }
        }
    };
    if let (Some(margin), Some(viewport)) = (label.clamp_margin, viewport) {
        let half = viewport * 0.5;
        let limit = (half - margin.max(Vec2::ZERO)).max(Vec2::ZERO);
        pixel = pixel.clamp(-limit, limit);
    }
    let typography = resolve_typography(
        &label.text,
        &label.fallbacks,
        projected_box,
        label.font_size,
        label.min_font_size,
        label.allow_rotate_90,
    )?;
    let rotation = if typography.rotated_90 {
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    } else {
        Quat::IDENTITY
    };
    Some(PlacedLabel {
        pixel,
        text: typography.text,
        font_size: typography.font_size,
        rotation,
    })
}

fn lookup_view(views: &[(usize, Option<SceneView>)], layer: usize) -> Option<&SceneView> {
    views
        .iter()
        .find(|(candidate, _)| *candidate == layer)
        .and_then(|(_, view)| view.as_ref())
}

/// Collects the distinct camera layers referenced by `wanted` and `labels_res`, sorted for
/// deterministic comparison against the cached camera snapshots.
fn collect_layer_views(
    wanted: &[Label],
    default_space: LabelSpace,
    scene_layer: usize,
    cameras: &SceneCameras,
    windows: &Query<&Window, With<PrimaryWindow>>,
) -> Vec<(usize, Option<SceneView>)> {
    let mut layers = Vec::with_capacity(2);
    let mut add = |layer: usize| {
        if !layers.contains(&layer) {
            layers.push(layer);
        }
    };
    if wanted.is_empty() {
        match default_space {
            LabelSpace::SceneProjected => add(scene_layer),
            LabelSpace::HudLayer(hud_layer) => add(hud_layer),
        }
    } else {
        for label in wanted {
            match label.space.unwrap_or(default_space) {
                LabelSpace::SceneProjected => add(scene_layer),
                LabelSpace::HudLayer(hud_layer) => add(hud_layer),
            }
        }
    }
    layers.sort_unstable();
    layers
        .into_iter()
        .map(|layer| (layer, find_scene_view(cameras, windows, layer)))
        .collect()
}

/// What the sync system remembers from one frame to the next, so that a frame in which neither
/// the state nor the camera changed costs nothing, however many labels there are.
#[derive(Default)]
struct LabelCache {
    /// The labels the user's function returned for the current state and view.
    wanted: Vec<Label>,
    /// The position in `wanted` of the label with each key. The last label wins a shared key.
    index: HashMap<String, usize>,
    /// The world position every wanted label is attached to.
    worlds: Vec<Option<Vec3>>,
    /// The camera views per referenced layer that the labels were last placed with.
    views: Vec<(usize, Option<SceneView>)>,
    /// Last primary window size (used when direct HUD fallback clamping is active).
    window_size: Option<Vec2>,
    /// True after a frame where `DraggableActive<S>` was paused, forcing a full refresh on resume.
    was_inactive: bool,
}

impl LabelCache {
    /// Takes the labels for the current view and finds the world position of each one, with one
    /// pass over the nodes of the view instead of one per label.
    fn rebuild<S>(&mut self, wanted: Vec<Label>, view: &View<S>) {
        let nodes = view.world_transforms();
        self.worlds = wanted
            .iter()
            .map(|label| label_world_position(&nodes, label))
            .collect();
        self.index = wanted
            .iter()
            .enumerate()
            .map(|(position, label)| (label.key.clone(), position))
            .collect();
        self.wanted = wanted;
    }
}

/// Writes `value` into `slot` only when it differs, so that Bevy's change detection does not see
/// a change, and does not lay the text out again, for a label that did not move.
fn assign<T: PartialEq>(mut slot: Mut<T>, value: T) {
    if *slot != value {
        *slot = value;
    }
}

fn update_existing_labels<S: 'static>(
    commands: &mut Commands,
    labels_res: &LabelsResource<S>,
    cache: &LabelCache,
    existing: &mut LabelQuery<S>,
    seen: &mut [bool],
) {
    let (layer, depth) = (labels_res.layer, labels_res.depth);
    for (entity, marker, mut text, mut transform, mut visibility, color, font, render_layers) in
        existing
    {
        let Some(&position) = cache.index.get(&marker.0) else {
            commands.entity(entity).despawn();
            continue;
        };
        if std::mem::replace(&mut seen[position], true) {
            commands.entity(entity).despawn();
            continue;
        }
        let label = &cache.wanted[position];

        if let Some(placed) = resolve_label_placement(
            cache.worlds[position],
            label,
            labels_res.default_space,
            labels_res.scene_layer,
            &cache.views,
            cache.window_size,
        ) {
            if text.0 != placed.text {
                text.0.clear();
                text.0.push_str(placed.text);
            }
            let translation = placed.pixel.extend(depth);
            if transform.translation != translation {
                transform.translation = translation;
            }
            if transform.rotation != placed.rotation {
                transform.rotation = placed.rotation;
            }
            if *visibility != Visibility::Inherited {
                *visibility = Visibility::Inherited;
            }
            assign(
                font.map_unchanged(|font| &mut font.font_size),
                FontSize::Px(placed.font_size),
            );
        } else {
            if text.0 != label.text {
                text.0.clone_from(&label.text);
            }
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
            assign(
                font.map_unchanged(|font| &mut font.font_size),
                FontSize::Px(label.font_size),
            );
        }
        assign(color.map_unchanged(|color| &mut color.0), label.color);
        assign(render_layers, RenderLayers::layer(label.layer.max(layer)));
    }
}

fn spawn_missing_labels<S: 'static>(
    commands: &mut Commands,
    labels_res: &LabelsResource<S>,
    cache: &LabelCache,
    seen: &[bool],
) {
    let (layer, depth) = (labels_res.layer, labels_res.depth);
    for (position, label) in cache.wanted.iter().enumerate() {
        if seen[position] || cache.index[&label.key] != position {
            continue;
        }
        let (text_str, font_size, transform, visibility) = match resolve_label_placement(
            cache.worlds[position],
            label,
            labels_res.default_space,
            labels_res.scene_layer,
            &cache.views,
            cache.window_size,
        ) {
            Some(placed) => (
                placed.text,
                placed.font_size,
                Transform::from_translation(placed.pixel.extend(depth))
                    .with_rotation(placed.rotation),
                Visibility::Inherited,
            ),
            None => (
                label.text.as_str(),
                label.font_size,
                Transform::IDENTITY,
                Visibility::Hidden,
            ),
        };
        commands.spawn((
            LabelMarker(label.key.clone()),
            LabelScope::<S>::default(),
            Text2d::new(text_str.to_owned()),
            TextFont {
                font_size: FontSize::Px(font_size),
                ..default()
            },
            TextColor(label.color),
            TextLayout::justify(Justify::Center),
            Anchor::CENTER,
            RenderLayers::layer(label.layer.max(layer)),
            transform,
            visibility,
            Pickable::IGNORE,
        ));
    }
}

/// Keeps one `Text2d` entity for every label returned by the user's function, following the
/// parent nodes as they move, and removes labels that are gone.
#[expect(
    clippy::too_many_arguments,
    reason = "Bevy system parameters for label sync, camera gating, and active state"
)]
fn sync_labels_system<S: Clone + Send + Sync + 'static>(
    labels_res: Option<Res<LabelsResource<S>>>,
    active: Option<Res<DraggableActive<S>>>,
    mut commands: Commands,
    model: Option<Res<DragModel<S>>>,
    mut existing: LabelQuery<S>,
    mut label_cameras: Query<&mut Camera, (With<LabelCamera>, With<LabelScope<S>>)>,
    cameras: SceneCameras,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut cache: Local<LabelCache>,
) {
    let is_active = active.as_deref().is_none_or(DraggableActive::is_active);
    if !is_active {
        for mut camera in &mut label_cameras {
            if camera.is_active {
                camera.is_active = false;
            }
        }
        for (_, _, _, _, mut visibility, _, _, _) in &mut existing {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
        }
        cache.was_inactive = true;
        return;
    }
    for mut camera in &mut label_cameras {
        if !camera.is_active {
            camera.is_active = true;
        }
    }
    let (Some(labels_res), Some(model)) = (labels_res, model) else {
        return;
    };
    let resumed = std::mem::take(&mut cache.was_inactive);
    let rebuilt = resumed || model.is_changed() || labels_res.is_changed();
    if rebuilt {
        let state = model.preview_drop_state().unwrap_or_else(|| model.state());
        cache.rebuild((labels_res.labels_fn)(state, model.view()), model.view());
    }
    let window_size = windows.single().ok().map(Window::size);
    let views = collect_layer_views(
        &cache.wanted,
        labels_res.default_space,
        labels_res.scene_layer,
        &cameras,
        &windows,
    );
    if !rebuilt
        && views == cache.views
        && window_size == cache.window_size
        && existing.iter().len() == cache.index.len()
    {
        return;
    }
    cache.views = views;
    cache.window_size = window_size;

    let mut seen = vec![false; cache.wanted.len()];
    update_existing_labels(&mut commands, &labels_res, &cache, &mut existing, &mut seen);
    spawn_missing_labels(&mut commands, &labels_res, &cache, &seen);
}

/// Draws text labels for a view of state `S` as `Text2d` entities.
///
/// The plugin spawns a `Camera2d` that renders only the labels' layer, with one world unit per
/// logical pixel and the origin at the center of the window. It projects every label's node
/// through the scene camera to a pixel whenever the state or that camera changes, and moves the
/// text there, so the text has
/// the pixel size it asks for in flat, isometric and perspective scenes alike. Labels follow
/// their parent nodes, update their text when the state changes, and are removed when no
/// longer returned by the labels function.
///
/// First, insert the [`LabelsResource`] with your labels function, then add this plugin.
pub struct LabelPlugin<S> {
    marker: PhantomData<fn() -> S>,
}

impl<S: Clone + Send + Sync + 'static> Default for LabelPlugin<S> {
    fn default() -> Self {
        Self {
            marker: PhantomData,
        }
    }
}

#[derive(Resource)]
struct LabelPluginRegistered<S: 'static>(PhantomData<fn() -> S>);

impl<S: Clone + Send + Sync + 'static> Plugin for LabelPlugin<S> {
    fn is_unique(&self) -> bool {
        false
    }

    fn build(&self, app: &mut App) {
        if app.world().contains_resource::<LabelPluginRegistered<S>>() {
            return;
        }
        app.insert_resource(LabelPluginRegistered::<S>(PhantomData))
            .add_systems(Startup, spawn_label_camera::<S>)
            .add_systems(Update, sync_labels_system::<S>);
    }
}

/// Spawns the `Camera2d` that draws the labels in pixels over the scene.
fn spawn_label_camera<S: Send + Sync + 'static>(
    labels_res: Option<Res<LabelsResource<S>>>,
    active: Option<Res<DraggableActive<S>>>,
    mut commands: Commands,
) {
    let Some(labels_res) = labels_res else {
        return;
    };
    commands.spawn((
        LabelCamera,
        LabelScope::<S>::default(),
        Camera2d,
        RenderLayers::layer(labels_res.layer),
        Camera {
            order: labels_res.camera_order,
            clear_color: ClearColorConfig::None,
            is_active: active.as_deref().is_none_or(DraggableActive::is_active),
            ..default()
        },
    ));
}

/// A convenience function that builds labels from a view's nodes, using a naming function.
///
/// This is the common pattern: every node in the view gets a label centered on it. The
/// `name_fn` receives the node id and returns the label text, or `None` to skip that node.
pub fn labels_from_view<S: Clone + Send + Sync + 'static>(
    view: &View<S>,
    name_fn: &dyn Fn(&str) -> Option<String>,
) -> Vec<Label> {
    view.nodes()
        .iter()
        .filter_map(|node| {
            name_fn(&node.id).map(|text| {
                Label::new(format!("label-{}", node.id), text, node.id.to_string())
                    .on_layer(node.layer)
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use bevy::camera::ScalingMode;
    use bevy::transform::TransformPlugin;

    use super::*;
    use crate::GIZMO_LAYER;
    use crate::core::ViewNode;

    #[derive(Clone)]
    struct Demo {
        items: Vec<(u32, String)>,
    }

    fn demo(id: u32) -> Demo {
        Demo {
            items: vec![(id, "A".into())],
        }
    }

    fn view_fn(state: &Demo) -> View<Demo> {
        let mut view = View::new();
        for (id, _name) in &state.items {
            let snapshot = state.clone();
            view.push(
                ViewNode::rectangle(format!("node-{id}"), Vec2::new(80.0, 60.0))
                    .at_xy(Vec2::new(*id as f32 * 100.0, 0.0))
                    .draggable(move || crate::ops::state(snapshot.clone())),
            );
        }
        view
    }

    fn labels_fn(state: &Demo, _view: &View<Demo>) -> Vec<Label> {
        state
            .items
            .iter()
            .map(|(id, name)| Label::new(format!("label-{id}"), name.clone(), format!("node-{id}")))
            .collect()
    }

    #[test]
    fn label_follows_parent_node_position() {
        let view = view_fn(&Demo {
            items: vec![(0, "A".into()), (1, "B".into())],
        });
        let label = Label::new("label-0", "A", "node-0");
        let pos = label_world_position(&view.world_transforms(), &label).unwrap();
        assert!(pos.distance(view.world_position("node-0").unwrap()) < 1e-3);
    }

    #[test]
    fn label_at_fixed_position_ignores_parent() {
        let at = Vec3::new(10.0, 20.0, 30.0);
        let label = Label::at("fixed", "Fixed", at);
        let view: View<Demo> = View::new();
        let pos = label_world_position(&view.world_transforms(), &label).unwrap();
        assert!(pos.distance(at) < 1e-3);
    }

    #[test]
    fn label_builder_sets_color_font_size_and_offset() {
        let label = Label::new("k", "text", "p")
            .with_color(Color::srgb(1.0, 0.0, 0.0))
            .with_font_size(20.0)
            .with_offset(Vec2::new(0.0, 30.0))
            .on_layer(5);
        assert_eq!(label.color, Color::srgb(1.0, 0.0, 0.0));
        assert_eq!(label.font_size, 20.0);
        assert_eq!(label.offset, Vec2::new(0.0, 30.0));
        assert_eq!(label.layer, 5);
    }

    #[test]
    fn labels_from_view_skips_nodes_without_names() {
        let view: View<Demo> = View::new()
            .with(ViewNode::rectangle("a", Vec2::ONE).at_xy(Vec2::new(0.0, 0.0)))
            .with(ViewNode::rectangle("b", Vec2::ONE).at_xy(Vec2::new(100.0, 0.0)));
        let labels = labels_from_view(&view, &|id| {
            if id == "a" {
                Some("Node A".into())
            } else {
                None
            }
        });
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].key, "label-a");
        assert_eq!(labels[0].text, "Node A");
        assert_eq!(labels[0].parent.as_deref(), Some("a"));
    }

    #[test]
    fn plugin_spawns_and_removes_labels() {
        let mut app = App::new();
        app.insert_resource(DragModel::new(demo(0), view_fn))
            .insert_resource(LabelsResource::<Demo>::new(labels_fn, 0))
            .add_plugins(LabelPlugin::<Demo>::default());
        app.update();
        app.update();

        let mut query = app.world_mut().query::<(&LabelMarker, &Text2d)>();
        let labels: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].0.0, "label-0");
        assert_eq!(labels[0].1.0, "A");

        app.world_mut()
            .resource_mut::<DragModel<Demo>>()
            .set_state(Demo { items: vec![] });
        app.update();
        app.update();

        let mut query = app.world_mut().query::<(&LabelMarker, &Text2d)>();
        let labels: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(labels.len(), 0, "label should be despawned");
    }

    #[test]
    fn plugin_updates_text_when_state_changes() {
        let mut app = App::new();
        app.insert_resource(DragModel::new(demo(0), view_fn))
            .insert_resource(LabelsResource::<Demo>::new(labels_fn, 0))
            .add_plugins(LabelPlugin::<Demo>::default());
        app.update();
        app.update();

        let mut query = app.world_mut().query::<(&LabelMarker, &Text2d)>();
        let labels: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(labels[0].1.0, "A");

        app.world_mut()
            .resource_mut::<DragModel<Demo>>()
            .set_state(Demo {
                items: vec![(0, "Updated".into())],
            });
        app.update();
        app.update();

        let mut query = app.world_mut().query::<(&LabelMarker, &Text2d)>();
        let labels: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(labels[0].1.0, "Updated");
    }

    #[test]
    fn label_position_falls_back_to_at_when_parent_missing() {
        let view: View<Demo> = View::new();
        let mut label = Label::at("orphan", "Orphan", Vec3::new(5.0, 10.0, 0.0));
        label.parent = Some("missing".into());
        let pos = label_world_position(&view.world_transforms(), &label).unwrap();
        assert!(pos.distance(Vec3::new(5.0, 10.0, 0.0)) < 1e-3);
    }

    #[test]
    fn label_without_a_place_has_no_world_position() {
        let view: View<Demo> = View::new();
        let mut label = Label::new("orphan", "Orphan", "missing");
        label.at = None;
        assert_eq!(label_world_position(&view.world_transforms(), &label), None);
    }

    /// A node at x = id - 4, y = 2 on the plane z = 0.
    fn view_at(state: &Demo) -> View<Demo> {
        let id = state.items[0].0;
        let mut view = View::new();
        view.push(
            ViewNode::rectangle("node-0", Vec2::new(1.0, 1.0))
                .at_xy(Vec2::new(id as f32 - 4.0, 2.0)),
        );
        view
    }

    /// A node at the origin, 20 units in front of the plane z = 0 where the cameras look from 10.
    fn view_behind_camera(_state: &Demo) -> View<Demo> {
        let mut view = View::new();
        view.push(
            ViewNode::rectangle("node-0", Vec2::new(1.0, 1.0))
                .at_xy(Vec2::ZERO)
                .with_z(20.0),
        );
        view
    }

    fn one_label(_: &Demo, _: &View<Demo>) -> Vec<Label> {
        vec![Label::new("label-0", "A", "node-0")]
    }

    fn offset_label(_: &Demo, _: &View<Demo>) -> Vec<Label> {
        vec![Label::new("label-0", "A", "node-0").with_offset(Vec2::new(0.0, 30.0))]
    }

    fn fit_8_units() -> Projection {
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::AutoMin {
                min_width: 8.0 * 16.0 / 9.0,
                min_height: 8.0,
            },
            ..OrthographicProjection::default_3d()
        })
    }

    /// The camera of `common::spawn_cameras`: a 3D camera looking down Z with an orthographic
    /// projection, drawing layer 0 and the gizmo layer.
    fn flat_camera(commands: &mut Commands) {
        commands.spawn((
            Camera3d::default(),
            RenderLayers::from_layers(&[0, GIZMO_LAYER]),
            Camera {
                clear_color: ClearColorConfig::None,
                ..default()
            },
            fit_8_units(),
            Transform::from_xyz(0.0, 0.0, 10.0),
        ));
    }

    /// The same projection seen from a corner of the cube, like an isometric view.
    fn isometric_camera(commands: &mut Commands) {
        commands.spawn((
            Camera3d::default(),
            Camera {
                clear_color: ClearColorConfig::None,
                ..default()
            },
            fit_8_units(),
            Transform::from_xyz(10.0, 10.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }

    fn perspective_camera(commands: &mut Commands) {
        commands.spawn((
            Camera3d::default(),
            Camera {
                clear_color: ClearColorConfig::None,
                ..default()
            },
            Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
    }

    /// An app with the scene camera of `spawn_scene` and the screenshot overlay camera of the
    /// examples (layer 1, lower order), a window of `window` pixels and the label plugin.
    fn scene_app(
        window: (u32, u32),
        spawn_scene: fn(&mut Commands),
        state: Demo,
        view_fn: fn(&Demo) -> View<Demo>,
        labels_fn: fn(&Demo, &View<Demo>) -> Vec<Label>,
    ) -> App {
        let mut app = App::new();
        app.add_plugins((
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: window.into(),
                    ..default()
                }),
                ..default()
            },
            TransformPlugin,
        ));
        app.add_systems(Startup, move |mut commands: Commands| {
            commands.spawn((
                Camera2d,
                RenderLayers::layer(1),
                Camera {
                    order: -1,
                    ..default()
                },
                Transform::from_xyz(0.0, 0.0, 100.0),
            ));
            spawn_scene(&mut commands);
        });
        app.insert_resource(DragModel::new(state, view_fn))
            .insert_resource(LabelsResource::<Demo>::new(labels_fn, 3))
            .add_plugins(LabelPlugin::<Demo>::default());
        app.update();
        app.update();
        app
    }

    /// The translation and visibility of the only label.
    fn the_label(app: &mut App) -> (Vec3, Visibility) {
        let mut query = app
            .world_mut()
            .query::<(&LabelMarker, &Transform, &Visibility)>();
        let labels: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(labels.len(), 1, "exactly one label should exist");
        (labels[0].1.translation, *labels[0].2)
    }

    fn assert_pixel(actual: Vec3, expected: Vec2) {
        assert!(
            actual.truncate().distance(expected) < 0.5,
            "label is at {:?} pixels but should be at {expected:?}",
            actual.truncate()
        );
    }

    fn set_item(app: &mut App, id: u32) {
        app.world_mut()
            .resource_mut::<DragModel<Demo>>()
            .set_state(demo(id));
        app.update();
        app.update();
    }

    #[test]
    fn label_sits_on_its_node_in_pixels_for_a_flat_camera() {
        // 8 world units over 720 pixels is 90 pixels a unit, so (-4, 2) is (-360, 180).
        let mut app = scene_app((1280, 720), flat_camera, demo(0), view_at, one_label);
        let (translation, visibility) = the_label(&mut app);
        assert_ne!(visibility, Visibility::Hidden);
        assert_pixel(translation, Vec2::new(-360.0, 180.0));
    }

    #[test]
    fn label_position_follows_the_window_size() {
        // A square window shows 14.22 units across 800 pixels, 56.25 pixels a unit.
        let mut app = scene_app((800, 800), flat_camera, demo(0), view_at, one_label);
        let (translation, _) = the_label(&mut app);
        assert_pixel(translation, Vec2::new(-225.0, 112.5));
    }

    #[test]
    fn label_moves_with_its_node() {
        let mut app = scene_app((1280, 720), flat_camera, demo(4), view_at, one_label);
        assert_pixel(the_label(&mut app).0, Vec2::new(0.0, 180.0));

        set_item(&mut app, 5);
        assert_pixel(the_label(&mut app).0, Vec2::new(90.0, 180.0));

        set_item(&mut app, 2);
        assert_pixel(the_label(&mut app).0, Vec2::new(-180.0, 180.0));
    }

    #[test]
    fn label_offset_is_in_pixels_and_does_not_scale_with_the_scene() {
        let mut app = scene_app((1280, 720), flat_camera, demo(0), view_at, offset_label);
        assert_pixel(the_label(&mut app).0, Vec2::new(-360.0, 210.0));
        let mut app = scene_app((800, 800), flat_camera, demo(0), view_at, offset_label);
        assert_pixel(the_label(&mut app).0, Vec2::new(-225.0, 142.5));
    }

    #[test]
    fn label_text_has_the_font_size_in_pixels() {
        let mut app = scene_app((1280, 720), flat_camera, demo(0), view_at, one_label);
        let mut query = app
            .world_mut()
            .query::<(&TextFont, &Transform, &RenderLayers)>();
        let labels: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].0.font_size, FontSize::Px(DEFAULT_LABEL_SIZE));
        assert_eq!(labels[0].1.scale, Vec3::ONE);
        assert!(labels[0].2.intersects(&RenderLayers::layer(3)));
        assert!(!labels[0].2.intersects(&RenderLayers::layer(0)));
    }

    #[test]
    fn label_camera_draws_pixels_on_the_label_layer_only() {
        let mut app = scene_app((1280, 720), flat_camera, demo(0), view_at, one_label);
        let mut query = app.world_mut().query::<(
            &LabelCamera,
            &Camera,
            &Projection,
            &Transform,
            &RenderLayers,
        )>();
        let cameras: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(cameras.len(), 1, "one label camera should exist");
        let (_, camera, projection, transform, layers) = cameras[0];
        let Projection::Orthographic(ortho) = projection else {
            panic!("the label camera should be orthographic");
        };
        assert!(matches!(ortho.scaling_mode, ScalingMode::WindowSize));
        assert_eq!(ortho.scale, 1.0);
        assert_eq!(transform.translation, Vec3::ZERO);
        assert!(camera.order > 0, "labels should draw over the scene");
        assert!(layers.intersects(&RenderLayers::layer(3)));
        assert!(!layers.intersects(&RenderLayers::layer(0)));
        assert!(!layers.intersects(&RenderLayers::layer(1)));
        assert!(
            DEFAULT_LABEL_DEPTH.abs() < 1000.0,
            "labels must be inside the camera's depth range"
        );
    }

    #[test]
    fn label_sits_on_its_node_for_an_isometric_camera() {
        // The camera at (10, 10, 10) has right axis (1, 0, -1) / sqrt(2) and up axis
        // (-1, 2, -1) / sqrt(6). The node at (1, 2, 0) is 0.7071 right and 1.2247 up, at
        // 90 pixels a unit.
        let mut app = scene_app((1280, 720), isometric_camera, demo(5), view_at, one_label);
        let (translation, visibility) = the_label(&mut app);
        assert_ne!(visibility, Visibility::Hidden);
        assert_pixel(translation, Vec2::new(63.64, 110.23));
    }

    #[test]
    fn label_sits_on_its_node_for_a_perspective_camera() {
        let mut app = scene_app((1280, 720), perspective_camera, demo(4), view_at, one_label);
        let (translation, visibility) = the_label(&mut app);
        assert_ne!(visibility, Visibility::Hidden);
        // Node (0, 2, 0) is straight above the look target.
        assert!(translation.x.abs() < 0.5);
        assert!(translation.y > 10.0 && translation.y < 360.0);
    }

    #[test]
    fn label_is_hidden_when_its_node_is_behind_the_camera() {
        let mut app = scene_app(
            (1280, 720),
            perspective_camera,
            demo(0),
            view_behind_camera,
            one_label,
        );
        assert_eq!(the_label(&mut app).1, Visibility::Hidden);
    }

    #[test]
    fn label_is_hidden_when_there_is_no_scene_camera() {
        fn no_camera(_: &mut Commands) {}
        let mut app = scene_app((1280, 720), no_camera, demo(0), view_at, one_label);
        assert_eq!(the_label(&mut app).1, Visibility::Hidden);
    }

    #[test]
    fn label_is_hidden_when_its_node_is_behind_an_orthographic_camera() {
        let mut app = scene_app(
            (1280, 720),
            flat_camera,
            demo(0),
            view_behind_camera,
            one_label,
        );
        // The camera at z = 10 looks down -Z, so a node at z = 20 is behind it.
        assert_eq!(the_label(&mut app).1, Visibility::Hidden);
    }

    #[test]
    fn label_uses_configured_scene_layer_and_sets_pickable_ignore() {
        let mut app = App::new();
        app.add_plugins((
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: (1280, 720).into(),
                    ..default()
                }),
                ..default()
            },
            TransformPlugin,
        ));
        app.add_systems(Startup, |mut commands: Commands| {
            // Layer 0 camera offset far away (higher order) — must NOT be chosen when scene_layer == 5.
            commands.spawn((
                Camera3d::default(),
                Camera {
                    order: 10,
                    ..default()
                },
                fit_8_units(),
                Transform::from_xyz(50.0, 0.0, 10.0),
            ));
            // Target scene camera on layer 5.
            commands.spawn((
                Camera3d::default(),
                RenderLayers::layer(5),
                Camera {
                    order: 1,
                    clear_color: ClearColorConfig::None,
                    ..default()
                },
                fit_8_units(),
                Transform::from_xyz(0.0, 0.0, 10.0),
            ));
        });
        app.insert_resource(DragModel::new(demo(0), view_at))
            .insert_resource(LabelsResource::<Demo>::new(one_label, 3).with_scene_layer(5))
            .add_plugins(LabelPlugin::<Demo>::default());
        app.update();
        app.update();

        let (translation, visibility) = the_label(&mut app);
        assert_ne!(visibility, Visibility::Hidden);
        assert_pixel(translation, Vec2::new(-360.0, 180.0));

        // Verify spawned label carries `Pickable::IGNORE`.
        let mut query = app.world_mut().query::<(&LabelMarker, &Pickable)>();
        let pickables: Vec<_> = query.iter(app.world()).collect();
        assert_eq!(pickables.len(), 1);
        assert_eq!(*pickables[0].1, Pickable::IGNORE);
    }

    #[test]
    fn label_text_updates_live_from_preview_drop_state_during_drag() {
        use crate::ops::between;

        #[derive(Clone, Copy, PartialEq, Debug)]
        enum Mode {
            Left,
            Right,
        }

        let view = |mode: &Mode| {
            let x = match mode {
                Mode::Left => -2.0,
                Mode::Right => 2.0,
            };
            View::new().with(
                ViewNode::rectangle("knob", Vec2::ONE)
                    .at_xy(Vec2::new(x, 0.0))
                    .draggable(|| between([Mode::Left, Mode::Right])),
            )
        };
        let labels = |mode: &Mode, _: &View<Mode>| {
            let text = match mode {
                Mode::Left => "LEFT",
                Mode::Right => "RIGHT",
            };
            vec![Label::new("mode", text, "knob")]
        };

        let mut app = App::new();
        let mut model = DragModel::new(Mode::Left, view);
        model.set_transition_duration(0.0);
        app.insert_resource(model)
            .insert_resource(LabelsResource::<Mode>::new(labels, 3))
            .add_plugins(LabelPlugin::<Mode>::default());
        app.update();
        app.update();

        let read_text = |app: &mut App| -> String {
            app.world_mut()
                .query::<(&LabelMarker, &Text2d)>()
                .single(app.world())
                .unwrap()
                .1
                .0
                .clone()
        };
        assert_eq!(read_text(&mut app), "LEFT");

        // Start drag and move toward Right WITHOUT dropping: state() is still Left, but preview is Right.
        {
            let mut model = app.world_mut().resource_mut::<DragModel<Mode>>();
            assert!(model.begin_drag("knob", Vec3::new(-2.0, 0.0, 0.0)));
            assert!(model.update_drag(Vec3::new(2.0, 0.0, 0.0)));
            assert_eq!(*model.state(), Mode::Left);
            assert_eq!(model.preview_drop_state(), Some(&Mode::Right));
        }
        app.update();
        assert_eq!(read_text(&mut app), "RIGHT");

        // Cancel drag: label reverts to LEFT.
        app.world_mut()
            .resource_mut::<DragModel<Mode>>()
            .cancel_drag();
        app.update();
        assert_eq!(read_text(&mut app), "LEFT");
    }

    #[test]
    fn clamped_label_stays_within_viewport_margin_and_handles_tiny_viewports() {
        fn clamped_label(_: &Demo, _: &View<Demo>) -> Vec<Label> {
            vec![
                Label::at("edge", "Edge", Vec3::new(100.0, -100.0, 0.0))
                    .clamped(Vec2::new(40.0, 20.0)),
            ]
        }

        let mut app = scene_app((1280, 720), flat_camera, demo(0), view_at, clamped_label);
        // Half viewport is (640, 360); with margin (40, 20), limit is (600, 340).
        assert_pixel(the_label(&mut app).0, Vec2::new(600.0, -340.0));

        // Tiny viewport smaller than 2 * margin clamps safely to (0, 0) without panicking.
        let mut tiny = scene_app((30, 20), flat_camera, demo(0), view_at, clamped_label);
        assert_pixel(the_label(&mut tiny).0, Vec2::ZERO);
    }

    #[test]
    fn hud_layer_labels_work_with_scaled_hud_camera_and_zero_3d_cameras() {
        fn hud_view(_: &Demo) -> View<Demo> {
            View::new().with(
                ViewNode::rectangle("hud-btn", Vec2::new(120.0, 40.0))
                    .flat()
                    .on_layer(2)
                    .at_xy(Vec2::new(320.0, 180.0)),
            )
        }
        fn hud_labels(_: &Demo, _: &View<Demo>) -> Vec<Label> {
            vec![Label::new("btn", "Save", "hud-btn").with_offset(Vec2::new(0.0, 10.0))]
        }

        // Pure HUD app: NO layer-0 3D camera at all, only a 720-tall HUD Camera2d on layer 2 in a 1920x1080 window.
        let mut app = App::new();
        app.add_plugins(TransformPlugin);
        app.world_mut().spawn((
            PrimaryWindow,
            Window {
                resolution: (1920, 1080).into(),
                ..default()
            },
        ));
        app.add_systems(Startup, |mut commands: Commands| {
            commands.spawn((
                Camera2d,
                RenderLayers::layer(2),
                Camera {
                    order: 10,
                    clear_color: ClearColorConfig::None,
                    ..default()
                },
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::FixedVertical {
                        viewport_height: 720.0,
                    },
                    ..OrthographicProjection::default_2d()
                }),
            ));
        });
        app.insert_resource(DragModel::new(demo(0), hud_view))
            .insert_resource(LabelsResource::<Demo>::new(hud_labels, 3).with_hud_layer(2))
            .add_plugins(LabelPlugin::<Demo>::default());
        app.update();
        app.update();

        // 1920x1080 scales 720 HUD height by 1.5x: (320, 180) HUD -> (480, 270) px + (0, 10) offset.
        let (translation, visibility) = the_label(&mut app);
        assert_ne!(visibility, Visibility::Hidden);
        assert_pixel(translation, Vec2::new(480.0, 280.0));
    }

    #[test]
    fn mixed_scene_and_hud_labels_coexist_and_direct_hud_fallback_works_without_cameras() {
        fn mixed_view(_: &Demo) -> View<Demo> {
            View::new()
                .with(ViewNode::rectangle("scene-box", Vec2::ONE).at_xy(Vec2::new(-2.0, 1.0)))
                .with(
                    ViewNode::rectangle("hud-chip", Vec2::new(80.0, 30.0))
                        .flat()
                        .on_layer(2)
                        .at_xy(Vec2::new(200.0, -100.0)),
                )
        }
        fn mixed_labels(_: &Demo, _: &View<Demo>) -> Vec<Label> {
            vec![
                Label::new("scene", "3D", "scene-box"),
                Label::new("hud", "HUD", "hud-chip").in_hud_layer(2),
            ]
        }

        // Layer-0 scene camera exists, NO layer-2 HUD camera -> `hud` falls back to direct 2D pixel coords.
        let mut app = scene_app((1280, 720), flat_camera, demo(0), mixed_view, mixed_labels);
        let mut positions = HashMap::new();
        for (marker, transform, visibility) in app
            .world_mut()
            .query::<(&LabelMarker, &Transform, &Visibility)>()
            .iter(app.world())
        {
            positions.insert(marker.0.clone(), (transform.translation, *visibility));
        }
        assert_eq!(positions.len(), 2);
        let (scene_pos, scene_vis) = positions["scene"];
        assert_ne!(scene_vis, Visibility::Hidden);
        // `flat_camera` fits 8 vertical world units in 720px (90 px/unit): (-2, 1) -> (-180, 90).
        assert_pixel(scene_pos, Vec2::new(-180.0, 90.0));

        let (hud_pos, hud_vis) = positions["hud"];
        assert_ne!(hud_vis, Visibility::Hidden);
        assert_pixel(hud_pos, Vec2::new(200.0, -100.0));
    }

    #[test]
    fn box_fitted_label_downscales_selects_fallbacks_rotates_90_and_hides_below_min() {
        #[derive(Clone, Copy, PartialEq)]
        struct BoxState {
            world_box: Vec2,
            allow_rotate: bool,
        }

        fn box_view(state: &BoxState) -> View<BoxState> {
            View::new().with(ViewNode::rectangle("tile", state.world_box))
        }

        fn box_labels(state: &BoxState, _: &View<BoxState>) -> Vec<Label> {
            vec![
                Label::new("lbl", "Conference Room", "tile")
                    .with_font_size(24.0)
                    .with_min_font_size(8.0)
                    .with_fit_world_box(state.world_box)
                    .with_allow_rotate_90(state.allow_rotate)
                    .with_fallbacks(["Conf Rm", "CR"]),
            ]
        }

        // flat_camera fits 8 vertical world units in 720px -> 90 px per world unit.
        let mut app = App::new();
        app.add_plugins((
            WindowPlugin {
                primary_window: Some(Window {
                    resolution: (1280, 720).into(),
                    ..default()
                }),
                ..default()
            },
            TransformPlugin,
        ));
        app.add_systems(Startup, |mut commands: Commands| flat_camera(&mut commands));
        app.insert_resource(DragModel::new(
            BoxState {
                world_box: Vec2::new(3.0, 0.8), // 270 x 72 px -> full text fits comfortably.
                allow_rotate: false,
            },
            box_view,
        ))
        .insert_resource(LabelsResource::<BoxState>::new(box_labels, 3))
        .add_plugins(LabelPlugin::<BoxState>::default());
        app.update();
        app.update();

        let inspect = |app: &mut App| -> (String, f32, Quat, Visibility) {
            let mut q = app
                .world_mut()
                .query::<(&LabelMarker, &Text2d, &TextFont, &Transform, &Visibility)>();
            let (_, text, font, tf, vis) = q.single(app.world()).expect("single label");
            let FontSize::Px(px) = font.font_size else {
                panic!("expected Px font size");
            };
            (text.0.clone(), px, tf.rotation, *vis)
        };

        // 1) Wide box (270 x 72 px): full text fits, downscaled slightly if needed or at max 24px.
        let (text, fs, rot, vis) = inspect(&mut app);
        assert_eq!(text, "Conference Room");
        assert!((18.0..=24.0).contains(&fs), "fs={fs}");
        assert!(rot.angle_between(Quat::IDENTITY) < 1e-4);
        assert_eq!(vis, Visibility::Inherited);

        // 2) Downscale full text inside a narrower box (120 x 40 px -> 1.33 x 0.44 world units).
        app.world_mut()
            .resource_mut::<DragModel<BoxState>>()
            .set_state(BoxState {
                world_box: Vec2::new(1.33, 0.44),
                allow_rotate: false,
            });
        app.update();
        let (text, fs, rot, vis) = inspect(&mut app);
        assert_eq!(text, "Conference Room");
        assert!((8.0..16.0).contains(&fs), "expected downscaled font, got {fs}");
        assert!(rot.angle_between(Quat::IDENTITY) < 1e-4);
        assert_eq!(vis, Visibility::Inherited);

        // 3) Medium-narrow box (60 x 30 px -> 0.67 x 0.33 world): falls back to "Conf Rm".
        app.world_mut()
            .resource_mut::<DragModel<BoxState>>()
            .set_state(BoxState {
                world_box: Vec2::new(0.67, 0.33),
                allow_rotate: false,
            });
        app.update();
        let (text, fs, _, vis) = inspect(&mut app);
        assert_eq!(text, "Conf Rm");
        assert!(fs >= 8.0, "fs={fs}");
        assert_eq!(vis, Visibility::Inherited);

        // 4) Narrow tall vertical box (24 x 160 px -> 0.27 x 1.78 world) with allow_rotate_90:
        // rotates 90 degrees CCW so "Conference Room" fits vertically at > 8px!
        app.world_mut()
            .resource_mut::<DragModel<BoxState>>()
            .set_state(BoxState {
                world_box: Vec2::new(0.27, 1.78),
                allow_rotate: true,
            });
        app.update();
        let (text, fs, rot, vis) = inspect(&mut app);
        assert_eq!(text, "Conference Room");
        assert!(fs >= 12.0, "expected readable vertical font, got {fs}");
        assert!(
            rot.abs_diff_eq(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), 1e-5),
            "expected +90 deg Z rotation, got {rot:?}"
        );
        assert_eq!(vis, Visibility::Inherited);

        // 5) Tiny box (8 x 8 px -> 0.09 x 0.09 world): even "CR" cannot reach min_font_size 8px -> hidden.
        app.world_mut()
            .resource_mut::<DragModel<BoxState>>()
            .set_state(BoxState {
                world_box: Vec2::new(0.09, 0.09),
                allow_rotate: true,
            });
        app.update();
        assert_eq!(inspect(&mut app).3, Visibility::Hidden);

        // 6) Reshaping wide again restores visibility and resets rotation to identity.
        app.world_mut()
            .resource_mut::<DragModel<BoxState>>()
            .set_state(BoxState {
                world_box: Vec2::new(2.5, 0.6),
                allow_rotate: true,
            });
        app.update();
        let (text, _, rot, vis) = inspect(&mut app);
        assert_eq!(text, "Conference Room");
        assert!(rot.angle_between(Quat::IDENTITY) < 1e-4);
        assert_eq!(vis, Visibility::Inherited);
    }
}
