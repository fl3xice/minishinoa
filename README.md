# MiniShinoa

<p align="center">
  <img src="./assets/minishinoa.png" width="160" alt="MiniShinoa character" />
</p>

MiniShinoa is an always-on-top Windows overlay that displays memory usage and per-processor CPU activity alongside an animated character.

## Run on Windows x64

1. Download the Windows ZIP from [GitHub Releases](https://github.com/fl3xice/minishinoa/releases/latest).
2. Extract the archive and run `minishinoa.exe`. The overlay requires a DirectX 12 graphics driver.
3. Drag with the left mouse button to move the overlay. Scroll to zoom from 0.5x to 2.5x. Press Escape with the overlay focused to quit.

## Build from source

Install stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. From the repository root, run the following in PowerShell.

```powershell
cargo build --release --locked
.\target\release\minishinoa.exe
```

See the [project documentation](docs/README.md) for architecture, customization, troubleshooting and [release instructions](docs/README.md#publishing-a-release).

## Licenses

The code is available under the [MIT license](LICENSE). The embedded Unica One font uses the [SIL Open Font License 1.1](assets/OFL.txt).
