EXAMPLES = toggle three_way reorder_list ring_of_beads slider stickiness equal_constraint clock scheduler lists_in_lists tessellations chain_of_cells blend_square tactile_tessellations tactile_tessellations_3d gizmo_3d curve_handles_demo gradient_hanoi_3d gradient_kanban_2d constellation dag graspable_math morph_and_presence operators_advanced hud_and_radial gears heightmap_brush widgets_and_selection surface_globe path_boolean_studio stroke_and_offset_lab cookie_cutter_3d instanced_grove memoized_mosaic cozy_castle kart_racer_editor physics_lab gradmesh_studio

# Examples that produce still PNG screenshots
STILLS =

# Examples that produce animated GIFs
ANIMATIONS = toggle three_way reorder_list ring_of_beads slider stickiness equal_constraint clock scheduler lists_in_lists tessellations chain_of_cells blend_square tactile_tessellations tactile_tessellations_3d gizmo_3d curve_handles_demo gradient_hanoi_3d gradient_kanban_2d constellation dag graspable_math morph_and_presence operators_advanced hud_and_radial gears heightmap_brush widgets_and_selection surface_globe path_boolean_studio stroke_and_offset_lab cookie_cutter_3d instanced_grove memoized_mosaic cozy_castle kart_racer_editor physics_lab gradmesh_studio

.PHONY: $(EXAMPLES) all-examples book screenshots release-zip release clean cozy_castle_tour kart_racer_editor_tour webgpu-build webgpu-serve test-webgpu

all-examples:
	cargo build --examples --features shapes-2d,shapes-3d,basic-terrain,shared-graph

book:
	mdbook build book

toggle:
	cargo run --example toggle --features pbr

three_way:
	cargo run --example three_way --features pbr

reorder_list:
	cargo run --example reorder_list --features pbr

ring_of_beads:
	cargo run --example ring_of_beads --features pbr

slider:
	cargo run --example slider --features pbr

stickiness:
	cargo run --example stickiness --features pbr

equal_constraint:
	cargo run --example equal_constraint --features pbr

clock:
	cargo run --example clock --features pbr

scheduler:
	cargo run --example scheduler --features pbr

lists_in_lists:
	cargo run --example lists_in_lists --features pbr

tessellations:
	cargo run --example tessellations --features pbr

chain_of_cells:
	cargo run --example chain_of_cells --features pbr

blend_square:
	cargo run --example blend_square --features pbr

tactile_tessellations:
	cargo run --example tactile_tessellations --features shapes-2d

tactile_tessellations_3d:
	cargo run --example tactile_tessellations_3d --features shapes-3d

gizmo_3d:
	cargo run --example gizmo_3d --features shapes-3d

curve_handles_demo:
	cargo run --example curve_handles_demo --features shapes-3d

constellation:
	cargo run --example constellation --features gradmesh

dag:
	cargo run --example dag --features gradmesh

graspable_math:
	cargo run --example graspable_math --features gradmesh,shared-graph

morph_and_presence:
	cargo run --example morph_and_presence --features shapes-3d

operators_advanced:
	cargo run --example operators_advanced --features gradmesh

hud_and_radial:
	cargo run --example hud_and_radial --features shapes-3d

gears:
	cargo run --example gears --features shapes-3d

heightmap_brush:
	cargo run --example heightmap_brush --features shapes-3d,basic-terrain

widgets_and_selection:
	cargo run --example widgets_and_selection --features shapes-2d

surface_globe:
	cargo run --example surface_globe --features shapes-3d

path_boolean_studio:
	cargo run --example path_boolean_studio --features shapes-2d

stroke_and_offset_lab:
	cargo run --example stroke_and_offset_lab --features shapes-2d

cookie_cutter_3d:
	cargo run --example cookie_cutter_3d --features shapes-3d

instanced_grove:
	cargo run --example instanced_grove --features shapes-3d

memoized_mosaic:
	cargo run --example memoized_mosaic --features gradmesh,shared-graph

gradient_hanoi_3d:
	cargo run --example gradient_hanoi_3d --features shapes-3d

gradient_kanban_2d:
	cargo run --example gradient_kanban_2d --features shapes-2d

cozy_castle:
	cargo run --example cozy_castle_3d --features shapes-3d

kart_racer_editor:
	cargo run --example kart_racer_editor --features shapes-3d,basic-terrain

physics_lab:
	cargo run --example physics_lab --features shapes-3d

gradmesh_studio:
	cargo run --example gradmesh_studio --features shapes-3d

# Detect whether we need a virtual display for screenshot capture
XVFB_RUN := $(shell if [ -z "$$DISPLAY" ] && [ -z "$$WAYLAND_DISPLAY" ] && [ -z "$$WAYLAND_SOCKET" ] && command -v xvfb-run >/dev/null 2>&1; then echo "xvfb-run --auto-servernum --server-args='-screen 0 1280x720x24'"; fi)

# Output directory for newly captured screenshots.  Defaults to screenshots-new/.
# Override via the environment or on the command line: make screenshots OUT_DIR=screenshots
OUT_DIR ?= screenshots-new
ANIMATION_WIDTH ?= 720
ANIMATION_FPS ?= 20
GIF_FILTER = fps=$(ANIMATION_FPS),scale=$(ANIMATION_WIDTH):-2:flags=lanczos,split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=2

# Feature map for `make screenshots` and single-example `make screenshot-<name>` targets.
feat_toggle = pbr
feat_three_way = pbr
feat_reorder_list = pbr
feat_ring_of_beads = pbr
feat_slider = pbr
feat_stickiness = pbr
feat_equal_constraint = pbr
feat_clock = pbr
feat_scheduler = pbr
feat_lists_in_lists = pbr
feat_tessellations = pbr
feat_chain_of_cells = pbr
feat_blend_square = pbr
feat_tactile_tessellations = shapes-2d
feat_tactile_tessellations_3d = shapes-3d
feat_gizmo_3d = shapes-3d
feat_curve_handles_demo = shapes-3d
feat_gradient_hanoi_3d = shapes-3d
feat_gradient_kanban_2d = shapes-2d
feat_constellation = gradmesh
feat_dag = gradmesh
feat_graspable_math = gradmesh,shared-graph
feat_morph_and_presence = shapes-3d
feat_operators_advanced = gradmesh
feat_hud_and_radial = shapes-3d
feat_gears = shapes-3d
feat_heightmap_brush = shapes-3d,basic-terrain
feat_widgets_and_selection = shapes-2d
feat_surface_globe = shapes-3d
feat_path_boolean_studio = shapes-2d
feat_stroke_and_offset_lab = shapes-2d
feat_cookie_cutter_3d = shapes-3d
feat_instanced_grove = shapes-3d
feat_memoized_mosaic = gradmesh,shared-graph
feat_kart_racer_editor = shapes-3d,basic-terrain
feat_physics_lab = shapes-3d
feat_gradmesh_studio = shapes-3d

# Arguments: example name, cargo features. Keeps still screenshots as crisp PNGs in $(OUT_DIR)/.
define capture_screenshot
	@echo "=== Capturing $(1) still screenshot ==="
	@rm -f screenshot_$(1).png
	$(XVFB_RUN) env DSD_SCREENSHOT=1 timeout 120 cargo run --example $(1) --features $(2) 2>&1 || true
	@if [ -f screenshot_$(1).png ]; then \
		if command -v pngcrush >/dev/null 2>&1; then \
			pngcrush -rem all -reduce screenshot_$(1).png $(OUT_DIR)/screenshot_$(1).png && \
			rm -f screenshot_$(1).png; \
		else \
			mv screenshot_$(1).png $(OUT_DIR)/screenshot_$(1).png; \
		fi; \
		echo "Saved $(OUT_DIR)/screenshot_$(1).png"; \
	elif [ -f $(OUT_DIR)/screenshot_$(1).png ]; then \
		echo "Saved $(OUT_DIR)/screenshot_$(1).png"; \
	else \
		echo "Warning: no screenshot produced for $(1)"; \
	fi
endef

# Arguments: example name, cargo features. Frames are captured on a fixed 30fps clock and encoded
# with a two-pass per-animation palette so flat backgrounds stay crisp and files stay compact.
define capture_animation
	@echo "=== Capturing $(1) animation ==="
	@mkdir -p frames
	@rm -f frames/screenshot_$(1)_frame_*.png
	$(XVFB_RUN) env DSD_SCREENSHOT=1 timeout 1800 cargo run --example $(1) --features $(2) 2>&1 || true
	@if ls frames/screenshot_$(1)_frame_*.png 1>/dev/null 2>&1; then \
		echo "Encoding frames to GIF..."; \
		ffmpeg -y -framerate 30 -i frames/screenshot_$(1)_frame_%04d.png \
			-vf "$(GIF_FILTER)" -loop 0 \
			$(OUT_DIR)/screenshot_$(1).gif 2>/dev/null && \
		echo "Saved $(OUT_DIR)/screenshot_$(1).gif" || \
		echo "Warning: ffmpeg GIF encoding failed for $(1)"; \
		rm -f frames/screenshot_$(1)_frame_*.png; \
	else \
		echo "Warning: no frames found for $(1)"; \
	fi
endef

# Arguments: example name, output name, cargo features. A long tour is recorded in release mode
# and encoded with the same two-pass palette pipeline.
define capture_tour
	@echo "=== Capturing $(2) tour ==="
	@mkdir -p frames
	@rm -f frames/screenshot_$(2)_frame_*.png
	$(XVFB_RUN) env DSD_SCREENSHOT=1 timeout 1800 cargo run --release --example $(1) --features $(3) 2>&1 || true
	@if ls frames/screenshot_$(2)_frame_*.png 1>/dev/null 2>&1; then \
		echo "Encoding frames to GIF..."; \
		ffmpeg -y -framerate 30 -i frames/screenshot_$(2)_frame_%04d.png \
			-vf "$(GIF_FILTER)" -loop 0 \
			$(OUT_DIR)/screenshot_$(2).gif 2>/dev/null && \
		echo "Saved $(OUT_DIR)/screenshot_$(2).gif" || \
		echo "Warning: ffmpeg GIF encoding failed for $(2)"; \
		rm -f frames/screenshot_$(2)_frame_*.png; \
	else \
		echo "Warning: no frames found for $(2)"; \
	fi
endef

# Single-example screenshot targets: `make screenshot-<name>` refreshes just that file.
ifneq ($(strip $(STILLS)),)
$(addprefix screenshot-,$(STILLS)): screenshot-%:
	@mkdir -p $(OUT_DIR)
	$(call capture_screenshot,$*,$(feat_$*))
endif

$(addprefix screenshot-,$(filter-out cozy_castle kart_racer_editor,$(ANIMATIONS))): screenshot-%:
	@mkdir -p $(OUT_DIR)
	$(call capture_animation,$*,$(feat_$*))

# Records only the tour of one of the two larger examples into $(OUT_DIR)/.
cozy_castle_tour:
	@mkdir -p $(OUT_DIR)
	$(call capture_tour,cozy_castle_3d,cozy_castle,shapes-3d)

kart_racer_editor_tour:
	@mkdir -p $(OUT_DIR)
	$(call capture_tour,kart_racer_editor,kart_racer_editor,$(feat_kart_racer_editor))

screenshots:
	@echo "=== Building all examples ==="
	cargo build --examples --features shapes-2d,shapes-3d,basic-terrain,shared-graph
	@mkdir -p $(OUT_DIR)
	@echo ""
	$(call capture_animation,toggle,$(feat_toggle))
	@echo ""
	$(call capture_animation,three_way,$(feat_three_way))
	@echo ""
	$(call capture_animation,reorder_list,$(feat_reorder_list))
	@echo ""
	$(call capture_animation,ring_of_beads,$(feat_ring_of_beads))
	@echo ""
	$(call capture_animation,slider,$(feat_slider))
	@echo ""
	$(call capture_animation,stickiness,$(feat_stickiness))
	@echo ""
	$(call capture_animation,equal_constraint,$(feat_equal_constraint))
	@echo ""
	$(call capture_animation,clock,$(feat_clock))
	@echo ""
	$(call capture_animation,scheduler,$(feat_scheduler))
	@echo ""
	$(call capture_animation,lists_in_lists,$(feat_lists_in_lists))
	@echo ""
	$(call capture_animation,tessellations,$(feat_tessellations))
	@echo ""
	$(call capture_animation,chain_of_cells,$(feat_chain_of_cells))
	@echo ""
	$(call capture_animation,blend_square,$(feat_blend_square))
	@echo ""
	$(call capture_animation,tactile_tessellations,$(feat_tactile_tessellations))
	@echo ""
	$(call capture_animation,tactile_tessellations_3d,$(feat_tactile_tessellations_3d))
	@echo ""
	$(call capture_animation,gizmo_3d,$(feat_gizmo_3d))
	@echo ""
	$(call capture_animation,curve_handles_demo,$(feat_curve_handles_demo))
	@echo ""
	$(call capture_animation,gradient_hanoi_3d,$(feat_gradient_hanoi_3d))
	@echo ""
	$(call capture_animation,gradient_kanban_2d,$(feat_gradient_kanban_2d))
	@echo ""
	$(call capture_animation,constellation,$(feat_constellation))
	@echo ""
	$(call capture_animation,dag,$(feat_dag))
	@echo ""
	$(call capture_animation,graspable_math,$(feat_graspable_math))
	@echo ""
	$(call capture_animation,morph_and_presence,$(feat_morph_and_presence))
	@echo ""
	$(call capture_animation,operators_advanced,$(feat_operators_advanced))
	@echo ""
	$(call capture_animation,hud_and_radial,$(feat_hud_and_radial))
	@echo ""
	$(call capture_animation,gears,$(feat_gears))
	@echo ""
	$(call capture_animation,heightmap_brush,$(feat_heightmap_brush))
	@echo ""
	$(call capture_animation,widgets_and_selection,$(feat_widgets_and_selection))
	@echo ""
	$(call capture_animation,surface_globe,$(feat_surface_globe))
	@echo ""
	$(call capture_animation,path_boolean_studio,$(feat_path_boolean_studio))
	@echo ""
	$(call capture_animation,stroke_and_offset_lab,$(feat_stroke_and_offset_lab))
	@echo ""
	$(call capture_animation,cookie_cutter_3d,$(feat_cookie_cutter_3d))
	@echo ""
	$(call capture_animation,instanced_grove,$(feat_instanced_grove))
	@echo ""
	$(call capture_animation,memoized_mosaic,$(feat_memoized_mosaic))
	@echo ""
	$(call capture_animation,gradmesh_studio,$(feat_gradmesh_studio))
	@echo ""
	@echo "!!! WARNING: cozy_castle and kart_racer_editor tours are NOT regenerated here."
	@echo "!!! Run 'make cozy_castle_tour' or 'make kart_racer_editor_tour' individually when needed."
	@echo ""
	$(call capture_animation,physics_lab,$(feat_physics_lab))
	@echo ""
	@echo "=== Screenshots saved to $(OUT_DIR)/ ==="
	@ls -la $(OUT_DIR)/

clean:
	cargo clean

# Release target: sanity-checks screenshots in $(OUT_DIR) and packages them into a zip for GitHub Releases.
# Run `make screenshots` (and tours if updated) first, then `make release-zip` or `make release`.
VERSION := $(shell grep '^version =' Cargo.toml | head -1 | sed 's/version = "\([^"]*\)".*/\1/')

release-zip:
	@echo "=== Validating screenshots in $(OUT_DIR)/ ==="
	@count=$$(ls $(OUT_DIR)/*.gif $(OUT_DIR)/*.png 2>/dev/null | wc -l | tr -d ' '); \
	if [ "$$count" -eq 0 ]; then \
		echo "ERROR: no screenshots found in $(OUT_DIR)/ — run 'make screenshots' first"; exit 1; \
	fi; \
	echo "Found $$count screenshot files"
	@for f in $(OUT_DIR)/*.gif; do \
		if [ -f "$$f" ]; then \
			if ! file "$$f" | grep -q "GIF"; then \
				echo "ERROR: $$f is not a valid GIF"; exit 1; \
			fi; \
		fi; \
	done
	@for f in $(OUT_DIR)/*.png; do \
		if [ -f "$$f" ]; then \
			if ! file "$$f" | grep -q "PNG"; then \
				echo "ERROR: $$f is not a valid PNG"; exit 1; \
			fi; \
		fi; \
	done
	@rm -f screenshots-v$(VERSION).zip
	@cd $(OUT_DIR) && zip -r ../screenshots-v$(VERSION).zip *.gif *.png 2>/dev/null || \
		(cd $(OUT_DIR) && zip ../screenshots-v$(VERSION).zip *.gif *.png)
	@echo "Created screenshots-v$(VERSION).zip ($$(du -h screenshots-v$(VERSION).zip | cut -f1))"

release: release-zip
	@echo ""
	@echo "Upload to GitHub with:"
	@echo "  gh release create v$(VERSION) screenshots-v$(VERSION).zip --title 'v$(VERSION)' --notes '...'"
	@echo ""
	@echo "Or amend an existing release:"
	@echo "  gh release upload v$(VERSION) screenshots-v$(VERSION).zip --clobber"

# WebGPU browser build, local server, and automated Chrome verification.
# Override example(s), profile, or port on the command line:
#   make test-webgpu WEBGPU_EXAMPLES="path_boolean_studio widgets_and_selection"
#   make webgpu-serve WEBGPU_EXAMPLE=widgets_and_selection WEBGPU_PORT=8080
WEBGPU_EXAMPLE ?= path_boolean_studio
WEBGPU_EXAMPLES ?= path_boolean_studio widgets_and_selection
WEBGPU_PROFILE ?= dev
WEBGPU_PORT ?= 8080
WEBGPU_TARGET_ROOT := $(or $(CARGO_TARGET_DIR),target)
WEBGPU_DIR := $(WEBGPU_TARGET_ROOT)/webgpu
WEBGPU_PROFILE_DIR := $(if $(filter release,$(WEBGPU_PROFILE)),release,debug)
WEBGPU_CARGO_FLAGS := $(if $(filter release,$(WEBGPU_PROFILE)),--release,)

define build_webgpu_example
	@echo "=== Building $(1) for wasm32 WebGPU ($(WEBGPU_PROFILE)) ==="
	@command -v wasm-bindgen >/dev/null 2>&1 || { echo "ERROR: wasm-bindgen CLI not found on PATH"; exit 1; }
	cargo build --target wasm32-unknown-unknown $(WEBGPU_CARGO_FLAGS) --example $(1) --features $(2),bevy/webgpu
	@mkdir -p $(WEBGPU_DIR)/$(1)
	wasm-bindgen --target web --no-typescript \
		--out-dir $(WEBGPU_DIR)/$(1) \
		$(WEBGPU_TARGET_ROOT)/wasm32-unknown-unknown/$(WEBGPU_PROFILE_DIR)/examples/$(1).wasm
	@printf '%s\n' \
		'<!doctype html>' \
		'<html lang="en">' \
		'<head>' \
		'  <meta charset="utf-8">' \
		'  <title>bevy_composable_dragging: $(1) (WebGPU)</title>' \
		'  <style>html, body { margin: 0; width: 100%%; height: 100%%; overflow: hidden; background: #0e111b; } canvas { display: block; width: 100%%; height: 100%%; }</style>' \
		'</head>' \
		'<body>' \
		'  <script type="module">' \
		'    import init from "./$(1).js";' \
		'    init().catch((err) => {' \
		'      if (!String(err).includes("Using exceptions for control flow")) {' \
		'        console.error("WASM init failed:", err);' \
		'        throw err;' \
		'      }' \
		'    });' \
		'  </script>' \
		'</body>' \
		'</html>' > $(WEBGPU_DIR)/$(1)/index.html
endef

webgpu-build:
	$(call build_webgpu_example,$(WEBGPU_EXAMPLE),$(feat_$(WEBGPU_EXAMPLE)))

webgpu-serve: webgpu-build
	@echo "Serving $(WEBGPU_EXAMPLE) on http://127.0.0.1:$(WEBGPU_PORT)/"
	python3 -m http.server $(WEBGPU_PORT) --bind 127.0.0.1 --directory $(WEBGPU_DIR)/$(WEBGPU_EXAMPLE)

test-webgpu:
	@command -v node >/dev/null 2>&1 || { echo "ERROR: node not found on PATH"; exit 1; }
	@for ex in $(WEBGPU_EXAMPLES); do \
		$(MAKE) --no-print-directory webgpu-build WEBGPU_EXAMPLE=$$ex WEBGPU_PROFILE=$(WEBGPU_PROFILE) || exit 1; \
		echo "=== Verifying $$ex in Chrome WebGPU ==="; \
		node scripts/webgpu_verify.mjs $(WEBGPU_DIR)/$$ex || exit 1; \
	done
