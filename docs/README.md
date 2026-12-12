# MiniShinoa

MiniShinoa is a small Windows desktop overlay that keeps a character visible in an always-on-top, borderless window. The character is rendered into a high-resolution canvas, then scaled to the current window size by a `wgpu` renderer.

<p align="center">
  <img src="../assets/minishinoa.png" width="240" alt="MiniShinoa character" />
</p>

## Features

- Live memory and CPU usage with up to 28 logical processors per page. Larger systems cycle through pages every four seconds.
- Borderless, transparent, always-on-top Windows window.
- Centered initial placement on the primary monitor.
- Drag the overlay with the left mouse button.
- Zoom from `0.5x` to `2.5x` with the mouse wheel.
- Smooth zoom animation around the window center.
- Periodic eye blinking using open, half-closed, and closed eye frames.
- Hover detection over the character with a smiling image variant.
- High-resolution raster drawing with `tiny-skia` and GPU presentation through `wgpu`.
- Escape key and the window close request both terminate the application.

## Requirements

- Windows.
- A working Rust toolchain with support for the Rust 2024 edition.
- A DirectX 12-capable graphics adapter and driver. The renderer currently requests the DX12 backend from `wgpu`.

The source contains an explicit Windows-only compile error, so building on another operating system is not supported.

## Build and run

Run these commands from the repository root:

```powershell
cargo check
cargo run
```

For an optimized executable:

```powershell
cargo build --release
```

The release binary is written to `target/release/minishinoa.exe`.

The Windows resource build script embeds `assets/icon.ico` into the executable. A release build also uses the Windows subsystem setting from `src/main.rs`, so it does not open a console window.

## Controls

| Input | Action |
| --- | --- |
| Left mouse button + drag | Move the overlay window |
| Mouse wheel | Zoom in or out |
| Move the pointer over the character | Show the smiling image variant |
| `Escape` | Exit |
| Window close request | Exit |

Zoom is clamped to the range configured by `MIN_ZOOM` and `MAX_ZOOM`. The overlay remains centered around its current screen center while zooming.

## Project layout

```text
.
|-- assets/
|   |-- icon.ico
|   |-- icon_16.png ... icon_256.png
|   |-- minishinoa.png
|   |-- minishinoa_half_closed.png
|   |-- minishinoa_closed.png
|   `-- minishinoa_smiling.png
|-- build.rs
|-- Cargo.toml
`-- src/
    |-- backend.rs
    |-- main.rs
    `-- win_info.rs
```

### `src/main.rs`

Owns the `winit` application handler and the application state. It loads the character frames, draws the transparent background and character with `tiny-skia`, handles input, and schedules zoom and blink updates through `ControlFlow::WaitUntil`.

The image state is selected in `App::draw`. The normal open-eye frame is used by default. The smiling frame is selected while the pointer is over the model and the eyes are open. Blink transitions use the half-closed and closed frames.

### `src/backend.rs`

Contains Windows and GPU integration:

- removes the standard window frame and keeps the popup borderless;
- reads and changes the native window bounds;
- calculates the initial centered position;
- creates the DX12 `wgpu` surface and canvas texture;
- uploads the `tiny-skia` pixmap;
- presents the texture through a fullscreen triangle with a filtered fragment shader.

### `src/win_info.rs`

Provides a small Windows system-information wrapper for memory usage, processor information and per-processor CPU sampling.

### `build.rs`

Embeds the application icon as a Windows resource and reruns when `assets/icon.ico` changes.

## Rendering flow

The application renders at the maximum supported zoom resolution instead of rebuilding a separate canvas for every zoom level.

1. `update_canvas` calculates a canvas size from the current DPI and `MAX_ZOOM`.
2. `tiny-skia` draws the rounded background and the selected character frame into that canvas.
3. `Gpu::upload_pixmap` copies the RGBA pixels into a `wgpu` texture.
4. `Gpu::present_scaled` presents a viewport matching the current zoom.

This keeps the character sharp while zooming and makes frame changes reuse the same upload path.

## Animation timing

Blinking is implemented as a small state machine:

```text
Open -> HalfClosed -> Closed -> Opening -> Open
```

The blink frame duration is configured by `BLINK_FRAME_DURATION` in `src/main.rs`. The delays between blinks are stored in `BLINK_DELAYS`. The current values use several different delays so the pattern does not repeat at a single fixed interval.

The event loop sleeps until the next animation or system statistics update. This avoids a continuously running render loop while the overlay is idle.

## Customization

The main visual constants are near the top of `src/main.rs`:

| Constant | Purpose |
| --- | --- |
| `APPLICATION_WIDTH` / `APPLICATION_HEIGHT` | Base logical window size |
| `MIN_ZOOM` / `MAX_ZOOM` | Zoom limits |
| `LOGO_SCALE` | Character size inside the canvas |
| `LOGO_MARGIN` | Character margin from the bottom-right corner |
| `BLINK_DELAYS` | Delays between blinks |
| `BLINK_FRAME_DURATION` | Duration of each blink phase |

The four character PNG files are compiled into the executable with `include_bytes!`. Keep replacement frames at the same dimensions and with transparent backgrounds so their placement remains aligned.

## Development checks

Use the following commands before committing changes:

```powershell
cargo fmt --all
cargo check
cargo test
```

The project currently has no unit tests, so `cargo test` primarily verifies that the test target builds successfully.

## Troubleshooting

### The application does not start

Check that Windows has a current DirectX 12 driver. Initialization fails if `wgpu` cannot create a compatible DX12 adapter or surface.

### The character is missing

Verify that all character PNG files are present under `assets/`. They are included at compile time, so a missing file is reported during compilation.

### The overlay is difficult to move

Drag from any point in the window with the left mouse button. The window intentionally has no standard title bar or border.

## Publishing a release

The [release workflow](../.github/workflows/release.yml) runs when you push a stable tag matching the package version in `Cargo.toml`. Enable GitHub Actions and allow the workflow to write repository contents.

Update the package version, run `cargo check` to refresh `Cargo.lock`, and commit both files. Push the commit to GitHub before tagging it. For version 0.1.0, run the following commands.

```powershell
git tag -a v0.1.0 -m "MiniShinoa 0.1.0"
git push origin v0.1.0
```

GitHub Actions runs the tests, builds the Windows x64 executable and publishes a release with generated notes, a ZIP containing the executable and licenses, and a SHA-256 checksum. The workflow uses the built-in GitHub token.

To verify a download, compare the hash below with the first field in the corresponding `.sha256` file.

```powershell
Get-FileHash .\MiniShinoa-v0.1.0-windows-x64.zip -Algorithm SHA256
```
