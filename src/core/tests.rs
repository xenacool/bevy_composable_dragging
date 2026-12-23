#[test]
fn the_default_presence_fades() {
    assert_eq!(crate::core::Presence::default(), crate::core::Presence::Fade);
}

mod view_tests {
    use bevy::math::Dir3;

    use crate::core::*;

    type TestView = View<()>;

    fn down_at(x: f32, y: f32) -> Ray3d {
        Ray3d::new(Vec3::new(x, y, 10.0), Dir3::NEG_Z)
    }

    #[test]
    fn world_transform_composes_through_parents() {
        let view: TestView = View::new()
            .with(ViewNode::rectangle("group", Vec2::ONE).at_xy(Vec2::new(10.0, 0.0)))
            .with(
                ViewNode::circle("item", 1.0)
                    .with_parent("group")
                    .at_xy(Vec2::new(2.0, 3.0)),
            );
        let position = view.world_position("item").unwrap();
        assert!(position.distance(Vec3::new(12.0, 3.0, 0.0)) < 1e-5);
    }

    #[test]
    fn unknown_parent_is_treated_as_the_world() {
        let view: TestView = View::new().with(
            ViewNode::circle("item", 1.0)
                .with_parent("gone")
                .at_xy(Vec2::X),
        );
        assert!(view.world_position("item").unwrap().distance(Vec3::X) < 1e-5);
    }

    #[test]
    fn parent_cycles_terminate() {
        let view: TestView = View::new()
            .with(ViewNode::circle("a", 1.0).with_parent("b"))
            .with(ViewNode::circle("b", 1.0).with_parent("a"));
        assert!(view.world_transform("a").is_some());
    }

    #[test]
    fn transform_builders_take_transforms_vectors_and_quaternions() {
        let node: ViewNode<()> = ViewNode::circle("n", 1.0)
            .with_transform(Transform::from_xyz(1.0, 2.0, 3.0))
            .scaled(Vec3::new(2.0, 3.0, 4.0))
            .with_rotation(Quat::from_rotation_y(1.0))
            .at(Vec3::new(5.0, 6.0, 7.0));
        assert_eq!(node.transform.translation, Vec3::new(5.0, 6.0, 7.0));
        assert_eq!(node.transform.scale, Vec3::new(2.0, 3.0, 4.0));
        assert_eq!(node.transform.rotation, Quat::from_rotation_y(1.0));
        let flat: ViewNode<()> = ViewNode::circle("n", 1.0)
            .at_xy(Vec2::new(1.0, 2.0))
            .with_z(3.0)
            .scaled_xy(Vec2::new(4.0, 5.0))
            .with_rotation_xy(0.5);
        assert_eq!(flat.transform.translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(flat.transform.scale, Vec3::new(4.0, 5.0, 1.0));
        assert_eq!(flat.transform.rotation, Quat::from_rotation_z(0.5));
        assert!(flat.casts_shadow && !flat.casts_shadow(false).casts_shadow);
    }

    #[test]
    fn set_world_transform_accounts_for_the_parent() {
        let mut view: TestView = View::new()
            .with(ViewNode::rectangle("group", Vec2::ONE).at_xy(Vec2::new(10.0, 0.0)))
            .with(ViewNode::circle("item", 1.0).with_parent("group"));
        assert!(view.set_world_transform("item", Transform::from_xyz(15.0, 4.0, 2.0)));
        let local = view.transform("item").unwrap().translation;
        assert!(local.distance(Vec3::new(5.0, 4.0, 2.0)) < 1e-4);
        assert!(!view.set_world_transform("missing", Transform::IDENTITY));
        assert!(view.transform("missing").is_none());
    }

    #[test]
    fn a_ray_hits_a_flat_rectangle_from_above() {
        let view: TestView = View::new()
            .with(ViewNode::rectangle("bar", Vec2::new(4.0, 1.0)).at_xy(Vec2::new(10.0, 0.0)))
            .with(
                ViewNode::rectangle("tilted", Vec2::new(4.0, 1.0))
                    .with_rotation_xy(std::f32::consts::FRAC_PI_2),
            );
        assert_eq!(view.hit_test(down_at(11.5, 0.4)).unwrap().id, "bar");
        assert!(view.hit_test(down_at(11.5, 0.6)).is_none());
        assert_eq!(view.hit_test(down_at(0.4, 1.5)).unwrap().id, "tilted");
        assert!(view.hit_test(down_at(1.5, 0.4)).is_none());
        let hit = view.hit_test(down_at(11.5, 0.4)).unwrap();
        assert!((hit.distance - 10.0).abs() < 0.05);
        assert!(hit.point.distance(Vec3::new(11.5, 0.4, 0.0)) < 0.05);
    }

    #[test]
    fn round_nodes_are_hit_as_ellipses_and_spheres() {
        let view: TestView =
            View::new().with(ViewNode::circle("disc", 2.0).at_xy(Vec2::new(0.0, 10.0)));
        assert!(view.hit_test(down_at(0.0, 10.9)).is_some());
        assert!(view.hit_test(down_at(0.8, 10.8)).is_none());
    }

    #[cfg(feature = "pbr")]
    #[test]
    fn a_mesh_of_your_own_is_hit_inside_its_measured_bounds() {
        let mesh = MeshGeometry::new(
            bevy::prelude::Handle::default(),
            &bevy::prelude::Mesh::from(bevy::prelude::Rectangle::new(4.0, 2.0)),
        );
        let view: TestView = View::new().with(ViewNode::mesh("terrain", mesh).at(Vec3::X * 10.0));
        assert_eq!(view.hit_test(down_at(11.5, 0.8)).unwrap().id, "terrain");
        assert!(view.hit_test(down_at(11.5, 1.2)).is_none());
        assert!(view.hit_test(down_at(12.5, 0.0)).is_none());
    }

    #[cfg(feature = "gradmesh")]
    #[test]
    fn a_concave_shape_is_only_hit_where_it_is_drawn() {
        let corner = Shape::arbitrary_polygon(
            vec![
                Vec2::new(-1.0, -1.0),
                Vec2::new(1.0, -1.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(0.0, 0.0),
                Vec2::new(0.0, 1.0),
                Vec2::new(-1.0, 1.0),
            ],
            bevy_gradmesh::ShapeDetail::Low,
        );
        let view: TestView = View::new()
            .with(ViewNode::grad("corner", corner).at(Vec3::X * 10.0))
            .with(ViewNode::rectangle("behind", Vec2::splat(4.0)).at(Vec3::new(10.0, 0.0, -1.0)));
        assert_eq!(view.hit_test(down_at(9.5, 0.5)).unwrap().id, "corner");
        assert_eq!(view.hit_test(down_at(10.5, -0.5)).unwrap().id, "corner");
        assert_eq!(
            view.hit_test(down_at(10.5, 0.5)).unwrap().id,
            "behind",
            "the notch lets the press through to what is behind"
        );
    }

    #[test]
    fn a_node_flattened_to_nothing_is_never_hit() {
        let view: TestView = View::new().with(ViewNode::rectangle("gone", Vec2::new(0.0, 0.0)));
        assert!(view.hit_test(down_at(0.0, 0.0)).is_none());
        let flat: TestView = View::new()
            .with(ViewNode::rectangle("flat", Vec2::ONE).scaled(Vec3::new(1.0, 1.0, 0.0)));
        assert!(flat.hit_test(down_at(0.0, 0.0)).is_none());
    }

    #[test]
    fn the_nearest_of_two_overlapping_nodes_wins() {
        let view: TestView = View::new()
            .with(ViewNode::rectangle("far", Vec2::splat(2.0)).with_z(-1.0))
            .with(ViewNode::rectangle("near", Vec2::splat(2.0)).with_z(1.0));
        let hit = view.hit_test(down_at(0.0, 0.0)).unwrap();
        assert_eq!(hit.id, "near");
        assert!((hit.distance - 9.0).abs() < 0.05);
        let tie: TestView = View::new()
            .with(ViewNode::rectangle("below", Vec2::splat(2.0)))
            .with(ViewNode::rectangle("above", Vec2::splat(2.0)));
        assert_eq!(tie.hit_test(down_at(0.0, 0.0)).unwrap().id, "above");
    }

    #[test]
    fn non_pickable_nodes_do_not_block_hit_test() {
        let view: TestView = View::new()
            .with(ViewNode::circle("target", 2.0).with_z(0.0))
            .with(ViewNode::circle("label", 4.0).with_z(5.0).pickable(false))
            .with(
                ViewNode::proxy("proxy-target", Geometry::Circle)
                    .scaled_xy(Vec2::splat(2.0))
                    .at_xy(Vec2::new(10.0, 0.0)),
            );
        assert_eq!(view.hit_test(down_at(0.0, 0.0)).unwrap().id, "target");
        assert_eq!(
            view.hit_test(down_at(10.0, 0.0)).unwrap().id,
            "proxy-target"
        );
    }

    #[test]
    fn a_layer_filter_hides_the_nodes_of_other_layers_from_a_ray() {
        let view: TestView = View::new()
            .with(ViewNode::rectangle("scene", Vec2::splat(2.0)))
            .with(
                ViewNode::rectangle("hud", Vec2::splat(2.0))
                    .on_layer(2)
                    .with_z(1.0),
            );
        let ray = down_at(0.0, 0.0);
        assert_eq!(view.hit_test(ray).unwrap().id, "hud");
        assert_eq!(view.hit_test_in(ray, |layer| layer == 2).unwrap().id, "hud");
        assert_eq!(
            view.hit_test_in(ray, |layer| layer == 0).unwrap().id,
            "scene"
        );
        assert!(view.hit_test_in(ray, |layer| layer == 1).is_none());
    }

    #[test]
    fn rendering_mode_and_layer_survive_a_rebind() {
        let node: ViewNode<()> = ViewNode::circle("n", 1.0).spatial().on_layer(3);
        assert_eq!(node.rendering, Some(Rendering::Spatial));
        let rebound = node.rebind::<u8>();
        assert_eq!(rebound.rendering, Some(Rendering::Spatial));
        assert_eq!(rebound.layer, 3);
        assert_eq!(ViewNode::<()>::circle("n", 1.0).layer, 0);
        assert_eq!(ViewNode::<()>::circle("n", 1.0).rendering, None);
    }

    #[test]
    fn a_ray_that_starts_inside_hits_at_distance_zero() {
        let view: TestView = View::new().with(ViewNode::circle("big", 100.0));
        let inside = Ray3d::new(Vec3::ZERO, Dir3::NEG_Z);
        assert_eq!(view.hit_test(inside).map(|hit| hit.distance), Some(0.0));
    }

    #[test]
    fn a_child_resolves_to_its_draggable_ancestor() {
        use crate::ops::state;
        let view: TestView = View::new()
            .with(ViewNode::circle("root", 1.0).draggable(|| state(())))
            .with(ViewNode::circle("middle", 1.0).with_parent("root"))
            .with(ViewNode::circle("leaf", 1.0).with_parent("middle"))
            .with(ViewNode::circle("orphan", 1.0));
        assert_eq!(view.draggable_ancestor("leaf").unwrap().id, "root");
        assert_eq!(view.draggable_ancestor("root").unwrap().id, "root");
        assert!(view.draggable_ancestor("orphan").is_none());
        assert!(view.draggable_ancestor("missing").is_none());
    }

    #[test]
    fn nodes_carry_their_drag_space() {
        use crate::ops::state;
        let space = DragSpace::axis(Vec3::ZERO, Dir3::X);
        let node: ViewNode<()> =
            ViewNode::circle("n", 1.0).draggable_in(space.clone(), || state(()));
        assert!(node.is_draggable());
        assert_eq!(node.drag_spec(&()).is_some(), node.is_draggable());
        let stripped = node.without_drag();
        assert!(!stripped.is_draggable());
        assert!(stripped.drag_spec(&()).is_none());
        assert_eq!(stripped.id, "n");
        assert_eq!(stripped.drag_space, Some(space.clone()));
        let node: ViewNode<()> =
            ViewNode::circle("n", 1.0).draggable_in(space.clone(), || state(()));
        assert!(node.is_draggable());
        assert_eq!(node.drag_space, Some(space.clone()));
        assert_eq!(
            ViewNode::<()>::circle("n", 1.0)
                .in_space(space.clone())
                .drag_space,
            Some(space.clone())
        );
        assert_eq!(node.rebind::<u8>().drag_space, Some(space));
    }

    #[test]
    fn opacity_multiplies_through_ancestors() {
        let view: TestView = View::new()
            .with(ViewNode::circle("group", 1.0).with_opacity(0.5))
            .with(
                ViewNode::circle("inner", 1.0)
                    .with_parent("group")
                    .with_opacity(0.5),
            )
            .with(ViewNode::circle("leaf", 1.0).with_parent("inner"))
            .with(ViewNode::circle("loose", 1.0).with_parent("gone"));
        let opacities = view.effective_opacities();
        assert!((opacities["group"] - 0.5).abs() < 1e-6);
        assert!((opacities["inner"] - 0.25).abs() < 1e-6);
        assert!((opacities["leaf"] - 0.25).abs() < 1e-6);
        assert!((opacities["loose"] - 1.0).abs() < 1e-6);
    }

    #[cfg(feature = "gradmesh")]
    #[test]
    fn a_group_draws_nothing_and_hides_nothing_that_hangs_from_it() {
        let group: ViewNode<()> = ViewNode::group("group");
        assert!(!group.pickable);
        assert!(!group.casts_shadow);
        assert!((group.opacity - 1.0).abs() < f32::EPSILON);
        let view: TestView = View::new()
            .with(group)
            .with(ViewNode::circle("leaf", 1.0).with_parent("group"));
        assert!((view.effective_opacities()["leaf"] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn opacity_is_clamped() {
        let node: ViewNode<()> = ViewNode::circle("n", 1.0).with_opacity(3.0);
        assert!((node.opacity - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn parent_cycles_do_not_hang_the_opacity() {
        let view: TestView = View::new()
            .with(ViewNode::circle("a", 1.0).with_parent("b"))
            .with(ViewNode::circle("b", 1.0).with_parent("a"));
        assert_eq!(view.effective_opacities().len(), 2);
    }

    #[cfg(feature = "gradmesh")]
    #[test]
    fn grad_nodes_are_hit_by_their_real_size() {
        let view: TestView = View::new().with(ViewNode::sphere("ball", 2.0)).with(
            ViewNode::cuboid("block", Vec3::new(4.0, 2.0, 2.0), 0.0).at_xy(Vec2::new(10.0, 0.0)),
        );
        assert!(view.hit_test(down_at(1.4, 1.4)).is_some());
        assert!(view.hit_test(down_at(1.6, 1.6)).is_none());
        assert_eq!(view.hit_test(down_at(11.9, 0.9)).unwrap().id, "block");
        assert!(view.hit_test(down_at(12.1, 0.0)).is_none());
    }

    #[cfg(feature = "gradmesh")]
    #[test]
    fn scale_still_sizes_grad_nodes() {
        let view: TestView = View::new()
            .with(ViewNode::cuboid("block", Vec3::ONE, 0.0).scaled_xy(Vec2::new(4.0, 1.0)));
        assert!(view.hit_test(down_at(1.9, 0.4)).is_some());
        assert!(view.hit_test(down_at(0.0, 0.6)).is_none());
    }

    #[cfg(feature = "gradmesh")]
    #[test]
    fn a_rotated_cuboid_is_hit_by_its_oriented_bounds() {
        // A bar 4 long and 1 high, turned a quarter around Z, is 1 wide and 4 high.
        let view: TestView = View::new().with(
            ViewNode::cuboid("bar", Vec3::new(4.0, 1.0, 1.0), 0.0)
                .with_rotation_xy(std::f32::consts::FRAC_PI_2),
        );
        assert!(view.hit_test(down_at(0.3, 1.8)).is_some());
        assert!(view.hit_test(down_at(1.8, 0.3)).is_none());
        // Tilted around X and looked at from the side, it is hit by its depth.
        let tilted: TestView = View::new().with(
            ViewNode::cuboid("block", Vec3::new(2.0, 2.0, 2.0), 0.0)
                .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_4)),
        );
        let side = Ray3d::new(Vec3::new(-10.0, 0.0, 0.0), Dir3::X);
        assert!((tilted.hit_test(side).unwrap().distance - 9.0).abs() < 0.05);
    }

    #[test]
    fn hidden_nodes_and_their_children_are_excluded_from_hit_test_and_world_bounds() {
        let view: TestView = View::new()
            .with(ViewNode::rectangle("visible", Vec2::new(2.0, 4.0)).at_xy(Vec2::new(1.0, 2.0)))
            .with(
                ViewNode::rectangle("hidden_parent", Vec2::new(10.0, 10.0))
                    .at_xy(Vec2::new(100.0, 0.0))
                    .visible(false),
            )
            .with(
                ViewNode::rectangle("hidden_child", Vec2::new(2.0, 2.0))
                    .with_parent("hidden_parent")
                    .at_xy(Vec2::new(50.0, 0.0)),
            );

        assert!(view.hit_test(down_at(100.0, 0.0)).is_none());
        assert!(view.hit_test(down_at(150.0, 0.0)).is_none());
        assert_eq!(view.hit_test(down_at(1.0, 2.0)).unwrap().id, "visible");

        let hz = Geometry::Rectangle.bounds().half_extents.z;
        let (min, max) = view.world_bounds().expect("visible node has bounds");
        assert!(min.distance(Vec3::new(0.0, 0.0, -hz)) < 1e-4, "{min}");
        assert!(max.distance(Vec3::new(2.0, 4.0, hz)) < 1e-4, "{max}");

        // Empty or all-hidden views return None.
        let none_view: TestView = View::new().with(ViewNode::rectangle("h", Vec2::ONE).visible(false));
        assert!(none_view.world_bounds().is_none());
        assert!(TestView::new().world_bounds().is_none());

        // Non-finite transforms are skipped safely without poisoning bounds.
        let mixed: TestView = View::new()
            .with(ViewNode::rectangle("good", Vec2::splat(2.0)).at_xy(Vec2::new(3.0, -1.0)))
            .with(ViewNode::rectangle("nan", Vec2::ONE).at(Vec3::NAN));
        let (min, max) = mixed.world_bounds().unwrap();
        assert!(min.distance(Vec3::new(2.0, -2.0, -hz)) < 1e-4);
        assert!(max.distance(Vec3::new(4.0, 0.0, hz)) < 1e-4);
    }

    #[test]
    fn world_bounds_accounts_for_parent_hierarchy_rotation_and_scale() {
        let view: TestView = View::new()
            .with(
                ViewNode::rectangle("parent", Vec2::splat(2.0))
                    .at(Vec3::new(5.0, 0.0, 0.0))
                    .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)),
            )
            .with(
                // Local (2, 0) rotated 90 deg around parent (scale 2) lands at (5, 4).
                ViewNode::rectangle("child", Vec2::splat(1.0))
                    .with_parent("parent")
                    .at(Vec3::new(2.0, 0.0, 0.0)),
            );
        let hz = Geometry::Rectangle.bounds().half_extents.z;
        let (min, max) = view.world_bounds().unwrap();
        // Parent occupies x in [4, 6], y in [-1, 1]; child scaled by parent (2x2) at (5, 4) occupies x in [4, 6], y in [3, 5].
        assert!(min.distance(Vec3::new(4.0, -1.0, -hz)) < 1e-4, "{min}");
        assert!(max.distance(Vec3::new(6.0, 5.0, hz)) < 1e-4, "{max}");
    }

    #[test]
    fn hit_test_in_slop_inflates_targets_and_prefers_exact_then_closest_center() {
        let view: TestView = View::new()
            .with(ViewNode::circle("left", 0.4).at_xy(Vec2::new(0.0, 0.0)))
            .with(ViewNode::circle("right", 0.4).at_xy(Vec2::new(0.6, 0.0)));

        // Ray at x = 0.25 misses both exact spheres (radius 0.2) when slop == 0.
        let near_left = Ray3d::new(Vec3::new(0.25, 0.0, 5.0), Dir3::NEG_Z);
        assert!(view.hit_test_in(near_left, |_| true).is_none());
        assert!(view.hit_test_in_slop(near_left, |_| true, 0.0).is_none());

        // With slop 0.4, both spheres' inflated bounds contain x = 0.25, and the closer center (`left`) wins.
        let hit = view
            .hit_test_in_slop(near_left, |_| true, 0.4)
            .expect("slop hit");
        assert_eq!(hit.id, "left");

        // Closer to `right` (x = 0.36) picks `right`.
        let near_right = Ray3d::new(Vec3::new(0.36, 0.0, 5.0), Dir3::NEG_Z);
        let hit = view
            .hit_test_in_slop(near_right, |_| true, 0.4)
            .expect("slop hit");
        assert_eq!(hit.id, "right");

        // An exact hit on `right` (x = 0.45) always beats a slop hit on `left`.
        let exact_right = Ray3d::new(Vec3::new(0.45, 0.0, 5.0), Dir3::NEG_Z);
        let hit = view
            .hit_test_in_slop(exact_right, |_| true, 0.5)
            .expect("exact hit");
        assert_eq!(hit.id, "right");
    }

    mod bounds_props {
        use proptest::prelude::*;

        use super::TestView;
        use crate::core::*;

        proptest! {
            #[test]
            fn world_bounds_contains_all_transformed_corners_of_visible_nodes(
                tx in -20.0_f32..20.0,
                ty in -20.0_f32..20.0,
                tz in -20.0_f32..20.0,
                rx in -std::f32::consts::PI..std::f32::consts::PI,
                ry in -std::f32::consts::PI..std::f32::consts::PI,
                rz in -std::f32::consts::PI..std::f32::consts::PI,
                sx in 0.1_f32..5.0,
                sy in 0.1_f32..5.0,
                sz in 0.1_f32..5.0,
                cx in -10.0_f32..10.0,
                cy in -10.0_f32..10.0,
                visible_child in any::<bool>(),
            ) {
                let parent_t = Transform {
                    translation: Vec3::new(tx, ty, tz),
                    rotation: Quat::from_euler(bevy::math::EulerRot::XYZ, rx, ry, rz),
                    scale: Vec3::new(sx, sy, sz),
                };
                let child_t = Transform::from_translation(Vec3::new(cx, cy, 0.0));
                let mut parent = ViewNode::<()>::rectangle("p", Vec2::ONE);
                parent.transform = parent_t;
                let mut child = ViewNode::<()>::rectangle("c", Vec2::ONE)
                    .with_parent("p")
                    .visible(visible_child);
                child.transform = child_t;

                let view: TestView = View::new().with(parent).with(child);
                let (min, max) = view.world_bounds().expect("parent is visible");
                prop_assert!(min.cmple(max + Vec3::splat(1e-4)).all());

                let worlds = view.world_transforms();
                for node in view.nodes() {
                    if !node.visible {
                        continue;
                    }
                    let world = worlds[node.id.as_ref()];
                    let b = node.geometry.bounds();
                    for ix in [-1.0_f32, 1.0] {
                        for iy in [-1.0_f32, 1.0] {
                            for iz in [-1.0_f32, 1.0] {
                                let p = world.transform_point(
                                    b.center + Vec3::new(ix * b.half_extents.x, iy * b.half_extents.y, iz * b.half_extents.z)
                                );
                                prop_assert!(p.cmpge(min - Vec3::splat(1e-3)).all(), "{p} < {min}");
                                prop_assert!(p.cmple(max + Vec3::splat(1e-3)).all(), "{p} > {max}");
                            }
                        }
                    }
                }
            }
        }
    }
}

mod branch_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::ops::closest_states;
    use crate::ops::testing::{Slot, context};
    #[test]
    fn frames_carry_the_requested_duration_and_a_branch_per_alternative() {
        let spec = closest_states([Slot(0), Slot(1)]).with_branch_transition(0.5);
        let mut behavior = spec.compile(&context());
        let left = behavior(Pointer::from(Vec2::new(0.0, 0.0)));
        let right = behavior(Pointer::from(Vec2::new(10.0, 0.0)));
        assert_eq!(left.branch_transition, Some(0.5));
        assert_ne!(left.branch, right.branch);
        assert_eq!(
            behavior(Pointer::from(Vec2::new(1.0, 0.0))).branch,
            left.branch
        );
    }
}

mod chaining_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::core::Chaining;
    use crate::ops::closest_states;
    use crate::ops::testing::{Slot, context};

    #[test]
    fn drop_transition_is_carried_on_the_frame() {
        let spec = closest_states([Slot(0)]).with_drop_transition(0.75);
        let frame = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        assert_eq!(frame.drop_transition, Some(0.75));
    }

    #[test]
    fn chains_only_when_the_drop_state_leaves_the_start_state() {
        let spec = closest_states([Slot(0), Slot(1)]).with_chaining();
        let mut behavior = spec.compile(&context());
        assert!(behavior(Pointer::from(Vec2::new(0.0, 0.0))).chain.is_none());
        assert!(
            behavior(Pointer::from(Vec2::new(10.0, 0.0)))
                .chain
                .is_some()
        );
    }

    #[test]
    fn chaining_options_are_passed_to_the_frame() {
        let spec = closest_states([Slot(1)])
            .with_chaining_options(Chaining::new().dragging("other").with_transition(0.0));
        let chain = spec.compile(&context())(Pointer::from(Vec2::ZERO))
            .chain
            .unwrap();
        assert_eq!(chain.dragged.as_deref(), Some("other"));
        assert_eq!(chain.transition, Some(0.0));
        assert!(chain.follow.is_none());
    }

    #[test]
    fn an_inner_chaining_request_wins() {
        let inner = closest_states([Slot(1)]).with_chaining_options(Chaining::new().dragging("a"));
        let spec = inner.with_chaining_options(Chaining::new().dragging("b"));
        let chain = spec.compile(&context())(Pointer::from(Vec2::ZERO))
            .chain
            .unwrap();
        assert_eq!(chain.dragged.as_deref(), Some("a"));
    }
}

mod change_tests {
    use crate::space::Pointer;
    use bevy::math::{Vec2, Vec3};

    use crate::ops::testing::{Slot, context};
    use crate::ops::{closest, state};

    #[test]
    fn change_gap_rescales_the_reported_gap() {
        let mut behavior = state(Slot(0))
            .change_gap(|gap| gap * 2.0)
            .compile(&context());
        let frame = behavior(Pointer::from(Vec2::new(3.0, 4.0)));
        assert!((frame.gap - 10.0).abs() < 1e-4);
    }

    #[test]
    fn change_gap_reweights_a_branch_of_closest() {
        let spec = closest([state(Slot(0)), state(Slot(1)).change_gap(|gap| gap * 0.1)]);
        let mut behavior = spec.compile(&context());
        // Slot 0 is nearer, but slot 1's gap is shrunk tenfold.
        assert_eq!(
            behavior(Pointer::from(Vec2::new(4.0, 0.0))).drop_state,
            Slot(1)
        );
    }

    #[test]
    fn change_result_can_rewrite_the_frame() {
        let spec = state(Slot(0)).change_result(|mut frame| {
            frame.drop_state = Slot(9);
            frame.branch_transition = Some(0.25);
            frame
        });
        let frame = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        assert_eq!(frame.drop_state, Slot(9));
        assert_eq!(frame.branch_transition, Some(0.25));
    }

    #[test]
    fn change_frame_remaps_the_pointer_for_the_inner_spec() {
        let spec = state(Slot(0)).change_frame(|point| point + Vec3::new(5.0, 0.0, 0.0));
        let frame = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        assert!((frame.gap - 5.0).abs() < 1e-4);
    }
}

mod during_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::ops::closest_states;
    use crate::ops::testing::{Slot, context};

    #[test]
    fn transforms_the_drop_state_and_renders_it_as_the_preview() {
        let spec = closest_states([Slot(0), Slot(1)]).during(|slot| Slot(slot.0 + 1));
        let mut behavior = spec.compile(&context());
        let frame = behavior(Pointer::from(Vec2::new(0.0, 0.0)));
        assert_eq!(frame.drop_state, Slot(1));
        assert!((frame.view.world_position("item").unwrap().x - 10.0).abs() < 1e-4);
        assert!((frame.view.world_position("other").unwrap().y - 51.0).abs() < 1e-4);
    }

    #[test]
    fn measures_the_gap_from_the_transformed_preview() {
        let spec = closest_states([Slot(0)]).during(|_| Slot(1));
        let mut behavior = spec.compile(&context());
        let frame = behavior(Pointer::from(Vec2::new(10.0, 3.0)));
        assert!((frame.gap - 3.0).abs() < 1e-4);
    }
}

mod floating_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::core::FloatingOptions;
    use crate::ops::closest_states;
    use crate::ops::testing::{Slot, context};

    fn nearest_slots() -> crate::DragSpec<Slot> {
        closest_states([Slot(0), Slot(1), Slot(2)])
    }

    #[test]
    fn the_float_follows_the_pointer_and_is_lifted() {
        let frame =
            nearest_slots().with_floating().compile(&context())(Pointer::from(Vec2::new(7.0, 3.0)));
        let item = frame.view.world_transform("item").unwrap().translation;
        assert!(item.truncate().distance(Vec2::new(7.0, 3.0)) < 1e-4);
        assert!(item.z > 0.4);
        assert_eq!(frame.drop_state, Slot(1));
    }

    #[test]
    fn the_float_is_lifted_along_the_normal_of_the_drag_space() {
        use bevy::math::{Dir3, Vec3};

        use crate::space::DragSpace;
        let ground = context().with_space(DragSpace::plane(Vec3::ZERO, Dir3::Y));
        let pointer = Pointer::at(Vec3::new(7.0, 0.0, 3.0));
        let frame = nearest_slots().with_floating().compile(&ground)(pointer);
        let item = frame.view.world_position("item").unwrap();
        assert!(item.distance(Vec3::new(7.0, 0.5, 3.0)) < 1e-4, "{item}");
    }

    #[test]
    fn the_lift_can_be_changed() {
        let spec = nearest_slots().with_floating_options(FloatingOptions::new().with_lift(3.0));
        let frame = spec.compile(&context())(Pointer::from(Vec2::new(7.0, 3.0)));
        let item = frame.view.world_transform("item").unwrap().translation;
        assert!((item.z - 3.0).abs() < 1e-4);
    }

    #[test]
    fn a_ghost_stays_where_dropping_would_put_the_node() {
        let spec = nearest_slots().with_floating_options(FloatingOptions::new().with_ghost(0.5));
        let frame = spec.compile(&context())(Pointer::from(Vec2::new(7.0, 3.0)));
        let ghost = frame.view.get("ghost-item").unwrap();
        assert!(!ghost.is_draggable());
        assert!((ghost.color.alpha - 0.5).abs() < 1e-6);
        assert!((frame.view.world_position("ghost-item").unwrap().x - 10.0).abs() < 1e-4);
        assert!((frame.view.world_position("item").unwrap().x - 7.0).abs() < 1e-4);
    }

    #[test]
    fn a_tether_limits_how_far_the_float_strays() {
        let spec = nearest_slots()
            .with_floating_options(FloatingOptions::new().with_tether(|d| d.min(2.0)));
        let mut behavior = spec.compile(&context());
        // Slot 1 is at x = 10; the pointer is 5 to its right, the leash is 2.
        let far = behavior(Pointer::from(Vec2::new(15.0, 0.0)));
        assert!((far.view.world_position("item").unwrap().x - 12.0).abs() < 1e-4);
        let near = behavior(Pointer::from(Vec2::new(11.0, 0.0)));
        assert!((near.view.world_position("item").unwrap().x - 11.0).abs() < 1e-4);
    }

    #[test]
    fn a_rubber_band_scales_the_distance() {
        let spec =
            nearest_slots().with_floating_options(FloatingOptions::new().with_tether(|d| d * 0.5));
        let frame = spec.compile(&context())(Pointer::from(Vec2::new(14.0, 0.0)));
        assert!((frame.view.world_position("item").unwrap().x - 12.0).abs() < 1e-4);
    }
}

mod init_context_tests {
    use crate::space::Pointer;
    use bevy::math::{Vec2, Vec3};

    use crate::ops::custom;
    use crate::core::*;
    use crate::core::Frame;
    use crate::ops::state;
    use crate::ops::testing::{Slot, context};

    #[test]
    fn custom_builds_a_behavior_from_scratch() {
        let spec = custom(|context| {
            let view = context.render(&Slot(2));
            Box::new(move |_| Frame::new(view.clone(), Slot(2), 0.0))
        });
        let frame = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        assert_eq!(frame.drop_state, Slot(2));
        assert!((frame.view.world_position("item").unwrap().x - 20.0).abs() < 1e-4);
    }

    #[test]
    fn the_inner_spec_sees_the_changed_context() {
        let spec =
            state(Slot(1)).with_init_context(|context| context.clone().with_dragged("other"));
        let frame = spec.compile(&context())(Pointer::from(Vec2::new(0.0, 51.0)));
        // "other" sits at (0, 51) in slot 1, so the gap is measured from it instead of "item".
        assert!(frame.gap < 1e-4);
    }

    #[test]
    fn the_start_state_can_be_replaced() {
        let probe = custom(|context: &DragContext<Slot>| {
            let start = context.start_state().clone();
            let view = context.render(&start);
            Box::new(move |_| Frame::new(view.clone(), start.clone(), 0.0))
        })
        .with_init_context(|context| context.clone().with_start_state(Slot(2)));
        assert_eq!(
            probe.compile(&context())(Pointer::from(Vec2::ZERO)).drop_state,
            Slot(2)
        );
    }

    // The two tests below are ported from Dragology's `userOps.test.tsx`: an operator and a
    // modifier written as a library user would, with only the public API.

    /// Jumps to whichever state puts the dragged node nearest the pointer.
    fn nearest(states: Vec<Slot>) -> DragSpec<Slot> {
        custom(move |context| {
            let candidates: Vec<(Slot, Vec3)> = states
                .iter()
                .filter_map(|slot| {
                    let view = context.render(slot);
                    Some((slot.clone(), context.anchor_in(&view)?))
                })
                .collect();
            let context = context.clone();
            Box::new(move |pointer| {
                let (slot, anchor) = candidates
                    .iter()
                    .min_by(|(_, a), (_, b)| {
                        a.distance(pointer.point)
                            .total_cmp(&b.distance(pointer.point))
                    })
                    .expect("at least one state");
                Frame::new(
                    context.render(slot),
                    slot.clone(),
                    anchor.distance(pointer.point),
                )
            })
        })
    }

    #[test]
    fn runs_a_user_defined_operator() {
        let frame =
            nearest(vec![Slot(0), Slot(1)]).compile(&context())(Pointer::from(Vec2::new(7.0, 0.0)));
        assert_eq!(frame.drop_state, Slot(1));
    }

    #[test]
    fn runs_a_user_defined_modifier_around_it() {
        let shifted =
            nearest(vec![Slot(0), Slot(1)]).change_frame(|point| point + Vec3::new(3.0, 0.0, 0.0));
        // 4 is nearer slot 0, but shifted to 7 it is nearer slot 1.
        assert_eq!(
            nearest(vec![Slot(0), Slot(1)]).compile(&context())(Pointer::from(Vec2::new(4.0, 0.0)))
                .drop_state,
            Slot(0)
        );
        assert_eq!(
            shifted.compile(&context())(Pointer::from(Vec2::new(4.0, 0.0))).drop_state,
            Slot(1)
        );
    }
}

mod modifier_tests {
    use bevy::math::Vec2;

    use crate::ops::closest_states;
    use crate::ops::testing::{Slot, context};
    use crate::space::Pointer;

    #[test]
    fn keeps_state_between_frames() {
        let spec = closest_states([Slot(0), Slot(1)]).wrap(|_, mut inner| {
            let mut frames = 0_u32;
            Box::new(move |pointer| {
                frames += 1;
                let mut frame = inner(pointer);
                frame.branch = u64::from(frames);
                frame
            })
        });
        let mut behavior = spec.compile(&context());
        let first = behavior(Pointer::from(Vec2::ZERO));
        let second = behavior(Pointer::from(Vec2::ZERO));
        assert_eq!((first.branch, second.branch), (1, 2));
    }

    #[test]
    fn each_drag_gets_its_own_state() {
        let spec = closest_states([Slot(0)]).wrap(|_, mut inner| {
            let mut frames = 0_u32;
            Box::new(move |pointer| {
                frames += 1;
                let mut frame = inner(pointer);
                frame.branch = u64::from(frames);
                frame
            })
        });
        let mut first = spec.compile(&context());
        first(Pointer::from(Vec2::ZERO));
        let second = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        assert_eq!(second.branch, 1);
    }

    #[test]
    fn sees_the_context_of_the_drag() {
        let spec = closest_states([Slot(0)]).wrap(|context, mut inner| {
            let dragged = context.dragged().len();
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                frame.branch = dragged as u64;
                frame
            })
        });
        let frame = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        assert_eq!(frame.branch, "item".len() as u64);
    }

    #[test]
    fn can_trail_the_pointer() {
        let spec = closest_states([Slot(0), Slot(1)]).wrap(|_, mut inner| {
            let mut trailing = None;
            Box::new(move |pointer| {
                let from = trailing.unwrap_or(pointer.point);
                let point = from.lerp(pointer.point, 0.5);
                trailing = Some(point);
                inner(pointer.moved_to(point))
            })
        });
        let mut behavior = spec.compile(&context());
        assert_eq!(
            behavior(Pointer::from(Vec2::ZERO)).drop_state,
            Slot(0),
            "starts at the pointer"
        );
        // The pointer jumps to x = 8, which is nearest slot 1 at x = 10, but the wrapped spec
        // sees x = 4 first and x = 6 on the next frame.
        assert_eq!(
            behavior(Pointer::from(Vec2::new(8.0, 0.0))).drop_state,
            Slot(0),
            "4 is nearer slot 0"
        );
        assert_eq!(
            behavior(Pointer::from(Vec2::new(8.0, 0.0))).drop_state,
            Slot(1),
            "6 is nearer slot 1"
        );
    }
}

mod on_drop_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::ops::testing::{Slot, context};
    use crate::ops::{closest_states, state};
    #[test]
    fn replaces_the_drop_state_but_keeps_the_preview() {
        let mut behavior = state(Slot(1)).on_drop(Slot(2)).compile(&context());
        let frame = behavior(Pointer::from(Vec2::new(10.0, 0.0)));
        assert_eq!(frame.drop_state, Slot(2));
        assert!((frame.view.world_position("item").unwrap().x - 10.0).abs() < 1e-4);
    }

    #[test]
    fn computes_the_drop_state_from_the_preview() {
        let spec = closest_states([Slot(0), Slot(1)]).on_drop_with(|slot| Slot(slot.0 + 1));
        let mut behavior = spec.compile(&context());
        assert_eq!(
            behavior(Pointer::from(Vec2::new(10.0, 0.0))).drop_state,
            Slot(2)
        );
        assert_eq!(
            behavior(Pointer::from(Vec2::new(0.0, 0.0))).drop_state,
            Slot(1)
        );
    }
}

mod overlay_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::ops::testing::{Slot, context};
    use crate::ops::{closest, state};
    use crate::core::ViewNode;

    #[test]
    fn appends_non_draggable_nodes_above_the_preview() {
        let spec = state(Slot(1)).with_overlay(|frame| {
            vec![
                ViewNode::circle("mark", 2.0)
                    .at_xy(Vec2::new(frame.gap, 0.0))
                    .draggable(|| state(Slot(0))),
            ]
        });
        let frame = spec.compile(&context())(Pointer::from(Vec2::new(10.0, 0.0)));
        let mark = frame.view.get("overlay-mark").unwrap();
        assert!(!mark.is_draggable());
        assert!(mark.transform.translation.z > 0.5);
        assert_eq!(frame.view.len(), 4);
    }

    #[test]
    fn the_lift_can_be_changed() {
        let spec = state(Slot(1)).with_overlay_options(
            |_| vec![ViewNode::circle("mark", 2.0)],
            crate::core::OverlayOptions::new().with_lift(4.0),
        );
        let frame = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        let mark = frame.view.get("overlay-mark").unwrap();
        assert!((mark.transform.translation.z - 4.0).abs() < 1e-6);
    }

    #[test]
    fn overlay_ids_never_collide_with_the_preview() {
        let spec = state(Slot(1)).with_overlay(|_| vec![ViewNode::circle("item", 2.0)]);
        let frame = spec.compile(&context())(Pointer::from(Vec2::new(10.0, 0.0)));
        assert!(frame.view.get("overlay-item").is_some());
        assert_eq!(
            frame
                .view
                .nodes()
                .iter()
                .filter(|node| node.id == "item")
                .count(),
            1
        );
        assert!((frame.view.world_position("item").unwrap().x - 10.0).abs() < 1e-4);
    }

    #[test]
    fn parents_stay_inside_the_overlay_or_name_the_preview() {
        let spec = state(Slot(1)).with_overlay(|_| {
            vec![
                ViewNode::circle("base", 2.0),
                ViewNode::circle("child", 1.0).with_parent("base"),
                ViewNode::circle("badge", 1.0).with_parent("item"),
            ]
        });
        let frame = spec.compile(&context())(Pointer::from(Vec2::ZERO));
        let parent = |id: &str| {
            frame
                .view
                .get(id)
                .unwrap()
                .parent
                .as_deref()
                .map(str::to_owned)
        };
        assert_eq!(parent("overlay-child").as_deref(), Some("overlay-base"));
        assert_eq!(parent("overlay-badge").as_deref(), Some("item"));
    }

    #[test]
    fn a_branch_shows_its_overlay_only_while_active() {
        let marked = |slot: usize, id: &'static str| {
            state(Slot(slot)).with_overlay(move |_| vec![ViewNode::circle(id, 1.0)])
        };
        let spec = closest([marked(0, "left"), marked(1, "right")]);
        let mut behavior = spec.compile(&context());
        let left = behavior(Pointer::from(Vec2::new(0.0, 0.0)));
        assert!(
            left.view.get("overlay-left").is_some() && left.view.get("overlay-right").is_none()
        );
        let right = behavior(Pointer::from(Vec2::new(10.0, 0.0)));
        assert!(
            right.view.get("overlay-right").is_some() && right.view.get("overlay-left").is_none()
        );
    }
}

mod snap_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::core::SnapOptions;
    use crate::ops::closest_states;
    use crate::ops::testing::{Slot, context};

    #[test]
    fn snaps_the_preview_inside_the_radius() {
        let spec = closest_states([Slot(0), Slot(1), Slot(2)])
            .with_floating()
            .with_snap_radius(2.0);
        let mut behavior = spec.compile(&context());
        let frame = behavior(Pointer::from(Vec2::new(9.0, 1.0)));
        assert_eq!(frame.drop_state, Slot(1));
        let item = frame.view.world_transform("item").unwrap().translation;
        assert!(item.truncate().distance(Vec2::new(10.0, 0.0)) < 1e-4);
        assert!(item.z.abs() < 1e-4, "the snapped item is not lifted");
    }

    #[test]
    fn keeps_floating_outside_the_radius() {
        let spec = closest_states([Slot(0), Slot(1), Slot(2)])
            .with_floating()
            .with_snap_radius(2.0);
        let mut behavior = spec.compile(&context());
        let frame = behavior(Pointer::from(Vec2::new(7.0, 0.0)));
        assert_eq!(frame.drop_state, Slot(1));
        assert!(
            frame
                .view
                .world_position("item")
                .unwrap()
                .truncate()
                .distance(Vec2::new(7.0, 0.0))
                < 1e-4
        );
    }

    fn snapping_with(options: SnapOptions) -> crate::DragSpec<Slot> {
        closest_states([Slot(0), Slot(1), Slot(2)])
            .with_floating()
            .with_snap_radius_options(2.0, options)
    }

    #[test]
    fn the_default_options_change_nothing() {
        let mut plain = snapping_with(SnapOptions::new()).compile(&context());
        let snapped = plain(Pointer::from(Vec2::new(9.0, 1.0)));
        let floating = plain(Pointer::from(Vec2::new(7.0, 0.0)));
        assert_eq!(snapped.branch, floating.branch);
        assert!(snapped.chain.is_none() && snapped.branch_transition.is_none());
    }

    #[test]
    fn a_transition_makes_snapping_a_branch_switch() {
        let mut behavior =
            snapping_with(SnapOptions::new().with_transition(0.2)).compile(&context());
        let snapped = behavior(Pointer::from(Vec2::new(9.0, 1.0)));
        let floating = behavior(Pointer::from(Vec2::new(7.0, 0.0)));
        assert_ne!(snapped.branch, floating.branch);
        assert_eq!(snapped.branch_transition, Some(0.2));
        assert_eq!(floating.branch_transition, Some(0.2));
    }

    #[test]
    fn chaining_continues_the_drag_once_snapped_to_another_state() {
        let mut behavior = snapping_with(SnapOptions::new().with_chain()).compile(&context());
        assert!(
            behavior(Pointer::from(Vec2::new(9.0, 1.0))).chain.is_some(),
            "snapped to slot 1"
        );
        assert!(
            behavior(Pointer::from(Vec2::new(7.0, 0.0))).chain.is_none(),
            "not snapped yet"
        );
        assert!(
            behavior(Pointer::from(Vec2::new(1.0, 0.0))).chain.is_none(),
            "snapped to the start state"
        );
    }

    #[test]
    fn the_chain_blends_over_the_snap_transition() {
        let options = SnapOptions::new().with_transition(0.3).with_chain();
        let frame = snapping_with(options).compile(&context())(Pointer::from(Vec2::new(9.0, 1.0)));
        assert_eq!(frame.chain.unwrap().transition, Some(0.3));
    }
}

mod when_far_tests {
    use crate::space::Pointer;
    use bevy::math::Vec2;

    use crate::ops::testing::{Slot, context};
    use crate::ops::{closest_states, state};
    #[test]
    fn switches_to_the_background_when_far_from_the_foreground() {
        let spec = closest_states([Slot(0), Slot(1)]).when_far(state(Slot(2)), 5.0);
        let mut behavior = spec.compile(&context());
        let near = behavior(Pointer::from(Vec2::new(2.0, 0.0)));
        assert_eq!(near.drop_state, Slot(0));
        let far = behavior(Pointer::from(Vec2::new(10.0, 40.0)));
        assert_eq!(far.drop_state, Slot(2));
        assert_ne!(near.branch, far.branch);
    }

    #[test]
    fn hysteresis_prevents_flicker_at_the_boundary() {
        let spec = closest_states([Slot(0)]).when_far_hysteresis(state(Slot(2)), 3.0, 6.0);
        let mut behavior = spec.compile(&context());
        let drop = |behavior: &mut crate::DragBehavior<Slot>, y: f32| {
            behavior(Pointer::from(Vec2::new(0.0, y))).drop_state.0
        };
        assert_eq!(drop(&mut behavior, 4.0), 0, "starts in the foreground");
        assert_eq!(drop(&mut behavior, 7.0), 2, "beyond gap_out");
        assert_eq!(
            drop(&mut behavior, 4.0),
            2,
            "between the thresholds it stays"
        );
        assert_eq!(drop(&mut behavior, 2.0), 0, "within gap_in it returns");
    }

    #[test]
    #[should_panic(expected = "gap_in")]
    fn inverted_thresholds_are_rejected() {
        let _ = state(Slot(0)).when_far_hysteresis(state(Slot(1)), 5.0, 2.0);
    }
}
