//! Headless ECS and property-based integration tests verifying that all public plugins are
//! headless-safe, asset-preserving, and idempotent across all feature combinations.

use bevy::prelude::*;
use bevy_composable_dragging::{DragHistory, DragHistoryPlugin, DragModel, View, ViewNode};
use proptest::prelude::*;

fn simple_view(value: i32) -> View<i32> {
    View::new().with(ViewNode::circle("knob", 0.5).at_xy(Vec2::new(value as f32, 0.0)))
}

#[test]
fn drag_history_plugin_is_headless_safe_and_idempotent_without_model() {
    let mut app = App::new();
    app.add_plugins((
        DragHistoryPlugin::<i32>::new(16),
        DragHistoryPlugin::<i32>::new(32),
    ));
    app.update();
    app.update();

    let history = app.world().resource::<DragHistory<i32>>();
    assert_eq!(history.undo_len(), 0);
}

#[test]
fn drag_history_plugin_preserves_prepopulated_history_and_records_once_when_duplicated() {
    let mut app = App::new();
    app.insert_resource(DragModel::new(0_i32, |v: &i32| simple_view(*v)));
    let mut pre = DragHistory::<i32>::new(8);
    pre.record_transition(0, 1);
    app.insert_resource(pre);

    app.add_plugins((
        DragHistoryPlugin::<i32>::new(64),
        DragHistoryPlugin::<i32>::new(64),
        DragHistoryPlugin::<i32>::new(64),
    ));
    app.update();

    assert_eq!(
        app.world().resource::<DragHistory<i32>>().undo_len(),
        1,
        "pre-populated DragHistory must be preserved across plugin registration"
    );

    {
        let mut model = app.world_mut().resource_mut::<DragModel<i32>>();
        model.set_state(1);
    }
    app.update();
    assert_eq!(app.world().resource::<DragHistory<i32>>().undo_len(), 1);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    #[test]
    fn drag_history_plugin_repeated_registration_is_idempotent(repeats in 1_usize..=6, pre_count in 0_u16..=5) {
        let mut app = App::new();
        let mut pre = DragHistory::<i32>::new(16);
        for i in 0..pre_count {
            pre.record_transition(i32::from(i), i32::from(i) + 1);
        }
        app.insert_resource(pre);
        for _ in 0..repeats {
            app.add_plugins(DragHistoryPlugin::<i32>::new(32));
        }
        app.update();
        prop_assert_eq!(
            app.world().resource::<DragHistory<i32>>().undo_len(),
            usize::from(pre_count)
        );
    }
}

#[cfg(feature = "pbr")]
mod pbr_headless {
    use super::*;
    use bevy::asset::AssetPlugin;
    use bevy::pbr::StandardMaterial;
    use bevy_composable_dragging::{DraggablePlugin, NodeEntities, ops};

    fn draggable_view(value: i32) -> View<i32> {
        View::new().with(
            ViewNode::circle("knob", 0.5)
                .at_xy(Vec2::new(value as f32, 0.0))
                .draggable(move || ops::between([0_i32, 1_i32])),
        )
    }

    #[test]
    fn draggable_plugin_runs_on_bare_app_and_minimal_plugins() {
        for with_minimal in [false, true] {
            let mut app = App::new();
            if with_minimal {
                app.add_plugins(MinimalPlugins);
            }
            app.add_plugins(DraggablePlugin::new(0_i32, |v: &i32| draggable_view(*v)));
            app.update();
            app.update();

            let entities = app.world().resource::<NodeEntities<i32>>();
            assert!(
                entities.get("knob").is_some(),
                "with_minimal={with_minimal}: DraggablePlugin should sync view node headlessly"
            );
        }
    }

    #[test]
    fn draggable_plugin_preserves_prepopulated_mesh_and_standard_material_assets() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        let mut meshes = Assets::<Mesh>::default();
        let sentinel_mesh = meshes.add(Mesh::from(Rectangle::new(3.0, 2.0)));
        app.insert_resource(meshes);

        let mut materials = Assets::<StandardMaterial>::default();
        let sentinel_color = Color::srgb(0.12, 0.34, 0.56);
        let sentinel_mat = materials.add(StandardMaterial::from_color(sentinel_color));
        app.insert_resource(materials);

        app.add_plugins((
            DraggablePlugin::new(0_i32, |v: &i32| draggable_view(*v)),
            DraggablePlugin::new(99_i32, |v: &i32| draggable_view(*v)),
        ));
        app.update();

        assert!(
            app.world()
                .resource::<Assets<Mesh>>()
                .get(&sentinel_mesh)
                .is_some(),
            "pre-populated Mesh handle must survive DraggablePlugin registration"
        );
        let stored_mat = app
            .world()
            .resource::<Assets<StandardMaterial>>()
            .get(&sentinel_mat)
            .expect("pre-populated StandardMaterial handle must survive");
        assert_eq!(stored_mat.base_color, sentinel_color);
        assert_eq!(
            *app.world().resource::<DragModel<i32>>().state(),
            0,
            "duplicate DraggablePlugin registration must keep first registration's model"
        );
    }

    #[test]
    fn draggable_plugin_works_with_asset_plugin_and_multiple_state_types() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        app.add_plugins((
            DraggablePlugin::new(0_i32, |v: &i32| draggable_view(*v)),
            DraggablePlugin::new(false, |on: &bool| {
                View::new().with(ViewNode::circle("toggle", 0.5).at_xy(Vec2::new(
                    if *on { 1.0 } else { -1.0 },
                    0.0,
                )))
            }),
        ));
        app.update();

        assert!(app.world().resource::<NodeEntities<i32>>().get("knob").is_some());
        assert!(
            app.world()
                .resource::<NodeEntities<bool>>()
                .get("toggle")
                .is_some()
        );
    }

    #[test]
    fn duplicate_draggable_and_history_plugins_record_exactly_one_commit() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins((
            DraggablePlugin::new(0_i32, |v: &i32| draggable_view(*v)).with_transition_duration(0.0),
            DraggablePlugin::new(0_i32, |v: &i32| draggable_view(*v)).with_transition_duration(0.0),
            DragHistoryPlugin::<i32>::new(16),
            DragHistoryPlugin::<i32>::new(16),
        ));
        app.update();

        {
            let mut model = app.world_mut().resource_mut::<DragModel<i32>>();
            assert!(model.begin_drag("knob", Vec3::ZERO));
            assert!(model.update_drag(Vec3::new(1.0, 0.0, 0.0)));
            assert!(model.commit_drag().is_some());
        }
        app.update();

        assert_eq!(*app.world().resource::<DragModel<i32>>().state(), 1);
        assert_eq!(
            app.world().resource::<DragHistory<i32>>().undo_len(),
            1,
            "duplicate plugin registrations must not record duplicate undo entries"
        );
    }
}

#[cfg(feature = "gradmesh")]
mod gradmesh_headless {
    use super::*;
    use bevy::pbr::StandardMaterial;
    use bevy::sprite_render::ColorMaterial;
    use bevy_composable_dragging::hud::{HudHost, HudOverlayCamera, HudPlugin, Layout, Screen, Theme};
    use bevy_composable_dragging::label::{Label, LabelCamera, LabelPlugin, LabelsResource};
    use bevy_composable_dragging::radial::{
        Petal, RadialHost, RadialMenuPlugin, Ring, glyph,
    };
    use bevy_composable_dragging::{DraggablePlugin, NodeEntities, ops};
    use bevy_gradmesh::{GradMeshMaterial, GradMeshMaterial2d, SdfMaterial2d, Shape, ShapeDetail, Style};

    #[derive(Component)]
    struct TestCam;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum TestRing {
        Root,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum TestPetal {
        Action,
    }

    #[derive(Clone, Debug, Default, PartialEq)]
    struct FullState {
        value: i32,
        screen: Screen,
        menu: Option<TestRing>,
    }

    impl HudHost for FullState {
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

    impl Petal<FullState> for TestPetal {
        fn name(&self) -> String {
            "action".into()
        }

        fn label(&self, _state: &FullState) -> String {
            "Act".into()
        }

        fn accent(&self) -> Color {
            Color::WHITE
        }

        fn glyph(&self) -> Shape {
            glyph::dots(5.0, &[(0.0, 0.0)])
        }

        fn press(&self, state: &FullState) -> FullState {
            FullState {
                value: state.value + 1,
                ..state.clone()
            }
        }
    }

    impl Ring<FullState> for TestRing {
        type Item = TestPetal;

        fn name(&self) -> String {
            "root".into()
        }

        fn items(&self, _state: &FullState) -> Vec<TestPetal> {
            vec![TestPetal::Action]
        }

        fn all(_state: &FullState) -> Vec<Self> {
            vec![TestRing::Root]
        }
    }

    impl RadialHost for FullState {
        type Ring = TestRing;

        fn root(&self) -> TestRing {
            TestRing::Root
        }

        fn menu(&self) -> Option<TestRing> {
            self.menu
        }

        fn with_menu(&self, menu: Option<TestRing>) -> Self {
            Self {
                menu,
                ..self.clone()
            }
        }

        fn pop_center(&self, layout: &Layout) -> Vec2 {
            layout.home()
        }

        fn status(&self) -> String {
            format!("Value: {}", self.value)
        }
    }

    fn full_view(state: &FullState) -> View<FullState> {
        let a = FullState {
            value: 0,
            ..state.clone()
        };
        let b = FullState {
            value: 1,
            ..state.clone()
        };
        View::new().with(
            ViewNode::grad("orb", Shape::sphere(0.5, ShapeDetail::Low))
                .at(Vec3::new(state.value as f32, 0.0, 0.0))
                .with_style(Style::opaque(Color::srgb(0.2, 0.6, 0.9)))
                .draggable(move || ops::between([a.clone(), b.clone()])),
        )
    }

    fn full_labels(_state: &FullState, _view: &View<FullState>) -> Vec<Label> {
        vec![Label::new("lbl-orb", "Orb", "orb")]
    }

    #[test]
    fn standalone_auxiliary_plugins_do_not_panic_without_draggable_plugin() {
        let mut app = App::new();
        app.add_plugins((
            HudPlugin::<FullState>::new(720.0)
                .with_overlay_camera(2, 1)
                .camera::<TestCam>(),
            LabelPlugin::<FullState>::default(),
            RadialMenuPlugin::<FullState>::new(Theme::default()),
            DragHistoryPlugin::<FullState>::new(16),
        ));
        app.update();
        app.update();
    }

    #[test]
    fn all_five_plugins_preserve_prepopulated_gradmesh_and_2d_assets() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);

        let mut meshes = Assets::<Mesh>::default();
        let mesh_h = meshes.add(Mesh::from(Rectangle::new(1.0, 1.0)));
        app.insert_resource(meshes);

        let mut std_mats = Assets::<StandardMaterial>::default();
        let std_h = std_mats.add(StandardMaterial::from_color(Color::WHITE));
        app.insert_resource(std_mats);

        let mut color_mats = Assets::<ColorMaterial>::default();
        let color_h = color_mats.add(ColorMaterial::from_color(Color::srgb(0.4, 0.5, 0.6)));
        app.insert_resource(color_mats);

        let mut grad_mats = Assets::<GradMeshMaterial>::default();
        let grad_h = grad_mats.add(Style::opaque(Color::srgb(0.9, 0.2, 0.1)).build());
        app.insert_resource(grad_mats);

        let mut grad2d_mats = Assets::<GradMeshMaterial2d>::default();
        let grad2d_h = grad2d_mats.add(Style::opaque(Color::srgb(0.1, 0.8, 0.3)).build_2d());
        app.insert_resource(grad2d_mats);

        let mut sdf_mats = Assets::<SdfMaterial2d>::default();
        let sdf_h = sdf_mats.add(SdfMaterial2d::disc(10.0).with_color(Color::srgb(0.3, 0.4, 0.9)));
        app.insert_resource(sdf_mats);

        app.insert_resource(LabelsResource::<FullState>::new(full_labels, 3));
        app.add_plugins((
            DraggablePlugin::new(FullState::default(), full_view),
            HudPlugin::<FullState>::new(720.0)
                .with_overlay_camera(2, 1)
                .camera::<TestCam>(),
            LabelPlugin::<FullState>::default(),
            RadialMenuPlugin::<FullState>::new(Theme::default()),
            DragHistoryPlugin::<FullState>::new(32),
        ));
        app.update();

        assert!(app.world().resource::<Assets<Mesh>>().get(&mesh_h).is_some());
        assert!(
            app.world()
                .resource::<Assets<StandardMaterial>>()
                .get(&std_h)
                .is_some()
        );
        assert!(
            app.world()
                .resource::<Assets<ColorMaterial>>()
                .get(&color_h)
                .is_some()
        );
        assert!(
            app.world()
                .resource::<Assets<GradMeshMaterial>>()
                .get(&grad_h)
                .is_some()
        );
        assert!(
            app.world()
                .resource::<Assets<GradMeshMaterial2d>>()
                .get(&grad2d_h)
                .is_some()
        );
        assert!(
            app.world()
                .resource::<Assets<SdfMaterial2d>>()
                .get(&sdf_h)
                .is_some()
        );
        assert!(
            app.world()
                .resource::<NodeEntities<FullState>>()
                .get("orb")
                .is_some()
        );
    }

    #[derive(Clone, Copy, Debug)]
    enum PluginKind {
        Draggable,
        Hud,
        Label,
        Radial,
        History,
    }

    const PLUGIN_KINDS: [PluginKind; 5] = [
        PluginKind::Draggable,
        PluginKind::Hud,
        PluginKind::Label,
        PluginKind::Radial,
        PluginKind::History,
    ];

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        #[test]
        fn arbitrary_plugin_registration_orders_and_repeats_are_headless_safe_and_idempotent(
            with_minimal in any::<bool>(),
            seq in prop::collection::vec(0_usize..5, 1..=14),
        ) {
            let mut app = App::new();
            if with_minimal {
                app.add_plugins(MinimalPlugins);
            }
            app.insert_resource(LabelsResource::<FullState>::new(full_labels, 3));

            let mut saw_draggable = false;
            let mut saw_hud = false;
            let mut saw_label = false;

            for idx in seq {
                match PLUGIN_KINDS[idx] {
                    PluginKind::Draggable => {
                        saw_draggable = true;
                        app.add_plugins(DraggablePlugin::new(FullState::default(), full_view));
                    }
                    PluginKind::Hud => {
                        saw_hud = true;
                        app.add_plugins(
                            HudPlugin::<FullState>::new(720.0)
                                .with_overlay_camera(2, 1)
                                .camera::<TestCam>(),
                        );
                    }
                    PluginKind::Label => {
                        saw_label = true;
                        app.add_plugins(LabelPlugin::<FullState>::default());
                    }
                    PluginKind::Radial => {
                        app.add_plugins(RadialMenuPlugin::<FullState>::new(Theme::default()));
                    }
                    PluginKind::History => {
                        app.add_plugins(DragHistoryPlugin::<FullState>::new(16));
                    }
                }
            }

            app.update();
            app.update();

            let hud_cams = app
                .world_mut()
                .query_filtered::<Entity, With<HudOverlayCamera>>()
                .iter(app.world())
                .count();
            prop_assert_eq!(hud_cams, usize::from(saw_hud));

            let label_cams = app
                .world_mut()
                .query_filtered::<Entity, With<LabelCamera>>()
                .iter(app.world())
                .count();
            prop_assert_eq!(label_cams, usize::from(saw_label));

            if saw_draggable {
                prop_assert!(
                    app.world()
                        .resource::<NodeEntities<FullState>>()
                        .get("orb")
                        .is_some()
                );
            }
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    struct StateA {
        tag: &'static str,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct StateB {
        tag: &'static str,
    }

    fn view_a(_state: &StateA) -> View<StateA> {
        View::new().with(
            ViewNode::grad("box-a", Shape::cuboid(Vec3::ONE, 0.05, ShapeDetail::Low))
                .at(Vec3::new(-1.0, 0.0, 0.0)),
        )
    }

    fn view_b(_state: &StateB) -> View<StateB> {
        View::new().with(
            ViewNode::rectangle("card-b", Vec2::new(80.0, 40.0)).at_xy(Vec2::new(40.0, 20.0)),
        )
    }

    #[test]
    fn dual_draggable_plugins_isolate_rendering_drag_plane_touch_and_render_config() {
        use bevy_composable_dragging::{
            DragPlane, DraggableConfig, RenderConfig, Rendering, TouchConfig,
        };

        for flat_second in [true, false] {
            let mut app = App::new();
            app.add_plugins(MinimalPlugins);

            let plugin_a = DraggablePlugin::new(StateA { tag: "A" }, view_a)
                .with_rendering(Rendering::Spatial)
                .with_drag_plane(DragPlane { z: 3.5 })
                .with_touch_config(TouchConfig::new().with_hit_slop(0.4))
                .with_render_config(RenderConfig::default().with_alpha_steps(8.0));
            let plugin_b = DraggablePlugin::new(StateB { tag: "B" }, view_b)
                .with_rendering(Rendering::Flat)
                .with_drag_plane(DragPlane { z: -2.0 })
                .with_touch_config(TouchConfig::new().with_hit_slop_px(24.0))
                .with_render_config(RenderConfig::default().with_alpha_steps(24.0));

            if flat_second {
                app.add_plugins((plugin_a, plugin_b));
            } else {
                app.add_plugins((plugin_b, plugin_a));
            }
            app.update();

            let ent_a = app
                .world()
                .resource::<NodeEntities<StateA>>()
                .get("box-a")
                .expect("StateA node spawned");
            let ent_b = app
                .world()
                .resource::<NodeEntities<StateB>>()
                .get("card-b")
                .expect("StateB node spawned");

            let ref_a = app.world().entity(ent_a);
            assert!(ref_a.contains::<Mesh3d>(), "StateA must render as Mesh3d");
            assert!(!ref_a.contains::<Mesh2d>(), "StateA must not render as Mesh2d");

            let ref_b = app.world().entity(ent_b);
            assert!(ref_b.contains::<Mesh2d>(), "StateB must render as Mesh2d");
            assert!(!ref_b.contains::<Mesh3d>(), "StateB must not render as Mesh3d");

            let cfg_a = app.world().resource::<DraggableConfig<StateA>>();
            let cfg_b = app.world().resource::<DraggableConfig<StateB>>();
            assert_eq!(cfg_a.rendering(), Rendering::Spatial);
            assert_eq!(cfg_b.rendering(), Rendering::Flat);
            assert_eq!(cfg_a.drag_plane(), Some(DragPlane { z: 3.5 }));
            assert_eq!(cfg_b.drag_plane(), Some(DragPlane { z: -2.0 }));
            assert_eq!(
                cfg_a.touch_config(),
                Some(TouchConfig::new().with_hit_slop(0.4))
            );
            assert_eq!(
                cfg_b.touch_config(),
                Some(TouchConfig::new().with_hit_slop_px(24.0))
            );
            assert_eq!(
                cfg_a.render_config(),
                Some(RenderConfig::default().with_alpha_steps(8.0))
            );
            assert_eq!(
                cfg_b.render_config(),
                Some(RenderConfig::default().with_alpha_steps(24.0))
            );

            // Runtime change of StateA's rendering updates StateA only.
            app.world_mut()
                .resource_mut::<DraggableConfig<StateA>>()
                .set_rendering(Rendering::Flat);
            app.update();
            assert!(app.world().entity(ent_a).contains::<Mesh2d>());
            assert!(app.world().entity(ent_b).contains::<Mesh2d>());
        }
    }

    #[test]
    fn toggling_draggable_active_gates_only_its_own_labels_and_label_camera() {
        use bevy::camera::visibility::RenderLayers;
        use bevy::transform::TransformPlugin;
        use bevy::window::PrimaryWindow;
        use bevy_composable_dragging::label::{LabelMarker, LabelScope};
        use bevy_composable_dragging::{DraggableActive, Rendering};

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin));
        app.world_mut().spawn((
            PrimaryWindow,
            Window {
                resolution: (1280, 720).into(),
                ..default()
            },
        ));
        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        app.world_mut().spawn((
            Camera2d,
            RenderLayers::layer(4),
            Camera {
                order: 5,
                clear_color: ClearColorConfig::None,
                ..default()
            },
        ));

        app.insert_resource(LabelsResource::<StateA>::new(
            |state, _| vec![Label::new("lbl-a", state.tag, "box-a")],
            10,
        ));
        app.insert_resource(
            LabelsResource::<StateB>::new(
                |state, _| vec![Label::new("lbl-b", state.tag, "card-b")],
                11,
            )
            .with_hud_layer(4),
        );
        app.add_plugins((
            DraggablePlugin::new(StateA { tag: "A1" }, view_a).with_rendering(Rendering::Spatial),
            DraggablePlugin::new(StateB { tag: "B1" }, view_b).with_rendering(Rendering::Flat),
            LabelPlugin::<StateA>::default(),
            LabelPlugin::<StateB>::default(),
        ));
        app.update();
        app.update();

        let label_state = |app: &mut App, key: &str| -> (String, Visibility) {
            app.world_mut()
                .query::<(&LabelMarker, &Text2d, &Visibility)>()
                .iter(app.world())
                .find(|(m, _, _)| m.0 == key)
                .map(|(_, t, v)| (t.0.clone(), *v))
                .expect("label exists")
        };
        let cam_active_a = |app: &mut App| -> bool {
            app.world_mut()
                .query_filtered::<&Camera, (With<LabelCamera>, With<LabelScope<StateA>>)>()
                .single(app.world())
                .expect("StateA label camera exists")
                .is_active
        };
        let cam_active_b = |app: &mut App| -> bool {
            app.world_mut()
                .query_filtered::<&Camera, (With<LabelCamera>, With<LabelScope<StateB>>)>()
                .single(app.world())
                .expect("StateB label camera exists")
                .is_active
        };

        assert_eq!(label_state(&mut app, "lbl-a"), ("A1".into(), Visibility::Inherited));
        assert_eq!(label_state(&mut app, "lbl-b"), ("B1".into(), Visibility::Inherited));
        assert!(cam_active_a(&mut app));
        assert!(cam_active_b(&mut app));

        // Pause StateA: only StateA's label and LabelCamera pause; StateB stays live.
        app.world_mut()
            .resource_mut::<DraggableActive<StateA>>()
            .set_active(false);
        app.update();

        assert_eq!(label_state(&mut app, "lbl-a").1, Visibility::Hidden);
        assert!(!cam_active_a(&mut app));
        assert_eq!(label_state(&mut app, "lbl-b"), ("B1".into(), Visibility::Inherited));
        assert!(cam_active_b(&mut app));

        // Mutate StateA while paused, advance a frame so change ticks pass, then resume.
        app.world_mut()
            .resource_mut::<DragModel<StateA>>()
            .set_state(StateA { tag: "A2" });
        app.update();
        assert_eq!(label_state(&mut app, "lbl-a").1, Visibility::Hidden);

        app.world_mut()
            .resource_mut::<DraggableActive<StateA>>()
            .set_active(true);
        app.update();

        assert_eq!(label_state(&mut app, "lbl-a"), ("A2".into(), Visibility::Inherited));
        assert!(cam_active_a(&mut app));
        assert_eq!(label_state(&mut app, "lbl-b"), ("B1".into(), Visibility::Inherited));
        assert!(cam_active_b(&mut app));
    }

    #[test]
    fn label_plugin_starting_inactive_stays_paused_until_enabled() {
        use bevy::transform::TransformPlugin;
        use bevy::window::PrimaryWindow;
        use bevy_composable_dragging::label::{LabelMarker, LabelScope};
        use bevy_composable_dragging::{DraggableActive, Rendering};

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin));
        app.world_mut().spawn((
            PrimaryWindow,
            Window {
                resolution: (1280, 720).into(),
                ..default()
            },
        ));
        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        app.insert_resource(LabelsResource::<StateA>::new(
            |state, _| vec![Label::new("lbl-a", state.tag, "box-a")],
            10,
        ));
        app.add_plugins((
            DraggablePlugin::new(StateA { tag: "Paused" }, view_a)
                .with_rendering(Rendering::Spatial)
                .with_active(false),
            LabelPlugin::<StateA>::default(),
        ));
        app.update();
        app.update();

        let cam_active = app
            .world_mut()
            .query_filtered::<&Camera, (With<LabelCamera>, With<LabelScope<StateA>>)>()
            .single(app.world())
            .expect("label camera exists")
            .is_active;
        assert!(!cam_active, "label camera should start inactive");
        let label_count = app
            .world_mut()
            .query_filtered::<Entity, With<LabelMarker>>()
            .iter(app.world())
            .count();
        assert_eq!(label_count, 0, "inactive plugin should not show labels");

        app.world_mut()
            .resource_mut::<DraggableActive<StateA>>()
            .set_active(true);
        app.update();

        let cam_active = app
            .world_mut()
            .query_filtered::<&Camera, (With<LabelCamera>, With<LabelScope<StateA>>)>()
            .single(app.world())
            .expect("label camera exists")
            .is_active;
        assert!(cam_active);
        let (text, vis) = app
            .world_mut()
            .query::<(&LabelMarker, &Text2d, &Visibility)>()
            .iter(app.world())
            .next()
            .map(|(_, t, v)| (t.0.clone(), *v))
            .expect("label spawned on activation");
        assert_eq!(text, "Paused");
        assert_eq!(vis, Visibility::Inherited);
    }
}

#[cfg(feature = "pbr")]
mod single_threaded_visibility {
    use super::*;
    use bevy::app::AppExit;
    use bevy::ecs::schedule::SingleThreadedExecutor;
    use bevy::render::RenderPlugin;
    use bevy::render::settings::WgpuSettings;
    use bevy::window::{ExitCondition, WindowPlugin};
    use bevy::winit::WinitPlugin;
    use bevy_composable_dragging::{DragNode, DraggablePlugin, NodeEntities, ops};

    fn dynamic_view(step: i32) -> View<i32> {
        let mut view = View::new().with(
            ViewNode::circle("knob", 0.5)
                .at_xy(Vec2::new(step as f32, 0.0))
                .draggable(move || ops::closest_states([0_i32, 1_i32, 2_i32])),
        );
        view.push(
            ViewNode::circle(format!("badge-{step}"), 0.25)
                .at_xy(Vec2::new(step as f32, 1.5)),
        );
        view
    }

    #[test]
    fn update_synced_nodes_are_visible_and_propagated_on_single_threaded_executor() {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(RenderPlugin {
                    render_creation: WgpuSettings {
                        backends: None,
                        ..default()
                    }
                    .into(),
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: ExitCondition::DontExit,
                    ..default()
                })
                .disable::<WinitPlugin>(),
        );
        app.add_plugins(DraggablePlugin::new(0_i32, |step: &i32| dynamic_view(*step)));
        app.edit_schedule(Update, |schedule| {
            schedule.set_executor(SingleThreadedExecutor::new());
        });
        app.edit_schedule(PostUpdate, |schedule| {
            schedule.set_executor(SingleThreadedExecutor::new());
        });
        app.world_mut().spawn((
            Camera3d::default(),
            Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        app.finish();
        app.cleanup();

        for step in 0..3_i32 {
            app.world_mut()
                .resource_mut::<DragModel<i32>>()
                .set_state(step);
            app.update();
            assert!(app.world().resource::<Messages<AppExit>>().is_empty());

            let entities = app.world().resource::<NodeEntities<i32>>();
            let knob = entities.get("knob").expect("knob entity exists");
            let badge = entities
                .get(&format!("badge-{step}"))
                .expect("step badge entity exists");

            for entity in [knob, badge] {
                let eref = app.world().entity(entity);
                assert!(eref.contains::<DragNode<i32>>());
                let tf = eref.get::<Transform>().expect("Transform");
                let gtf = eref.get::<GlobalTransform>().expect("GlobalTransform");
                let vis = eref.get::<ViewVisibility>().expect("ViewVisibility");
                assert!(
                    vis.get(),
                    "step {step}: DragNode spawned/updated in Update must have ViewVisibility == true on SingleThreadedExecutor"
                );
                assert!(
                    (tf.translation - gtf.translation()).length() < 1e-4,
                    "step {step}: GlobalTransform ({}) must match Transform ({})",
                    gtf.translation(),
                    tf.translation
                );
            }
        }
    }
}
