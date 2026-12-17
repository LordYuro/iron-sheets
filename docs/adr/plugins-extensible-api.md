# Extensible Plugin API (`api = 1`)

Where: `crates/core/src/plugins.rs`, `crates/app-core/src/plugins/`, `crates/ui-egui/src/plugin_*.rs`, `plugins/sdk/`
Status: accepted

## Context

Visual plugins such as Larp previously required hard-coding effects (shaders, particles, circadian tinting, CRT post-processing, custom overlays) into core. We want plugin authors to build rich visual, theme, editor, network, and custom-pane experiences purely in WebAssembly + GLSL without waiting on core changes.

## Decisions

1. **Generic primitives over built-in effects**: Core exposes programmable rendering primitives (`shaders`, `draw_layers`, `huds`, `UiWidget`, `theme_overrides`, `editor_style`, rich `DecoSpan`) rather than shipping Larp-specific shaders or effects.
2. **Dual visual model**: Plugins can use **both** declarative 2D draw lists (`DrawCmd`) rendered via `egui` painters AND full custom GLSL shaders (`ShaderOp`) rendered via `eframe::glow` (`egui_glow::CallbackFn`) across 6 layer targets (`window_bg`, `editor_underlay`, `editor_overlay`, `preview_overlay`, `window_overlay`, `pane:<id>`).
3. **GLSL portability**: Shaders omit platform-specific `#version` / `precision` headers and always receive a static vertex buffer attribute (`layout(location = 0) in vec2 a_pos`) for fullscreen passes—avoiding `gl_VertexID` and attributeless VAOs so shaders run identically across Linux desktop GL 3.3 Core and Windows GLES 3.0 / ANGLE.
4. **Fine-grained opt-in permissions**: Capabilities are independently gated in `plugin.toml` and **Settings > Plugins** (`read`, `write`, `visual`, `theme`, `input`, `network` + `network_domains`). Network requests enforce HTTPS-only (except loopback), domain allowlists, redirect re-validation, size caps, and rate limiting.
5. **Zero idle CPU/GPU cost**: Frame ticks (`0..=60 Hz`) and animated shader passes (`fps`) are strictly opt-in; when inactive, iron sheets schedules zero background repaints.
6. **No audio API**: Audio playback/capture is excluded to keep binary size, dependencies, and OS permissions minimal.

## Consequences

- `plugins/larp` and future visual plugins can be authored and updated independently of core builds.
- `api = 1` remains backwards compatible with existing plugins (`sample-wordcount`, `sample-chess`).
- All plugin GPU handles (`Program`, `Buffer`, `VertexArray`, `Framebuffer`, `Texture`) are tracked per `(plugin, id, rev)` and cleaned up on disable, reload, failure, and `App::on_exit`.
