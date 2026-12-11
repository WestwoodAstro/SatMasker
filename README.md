![SatMasker: finds and masks satellite trails in your astro subframes, automatically](docs/banner.png)

# SatMasker

[![Release](https://img.shields.io/github/v/release/WestwoodAstro/SatMasker)](https://github.com/WestwoodAstro/SatMasker/releases)
[![ License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

SatMasker finds satellite trails in astrophotography subframes and masks them before you stack.
It writes a cleaned copy of each frame with the trail pixels set to zero, so your stacker can reject them.

## Highlights

- **Masks, never invents data.** Trail pixels become zero; every other pixel stays bit-for-bit identical.
- **FITS or XISF in, the same format out.** Headers, metadata, bit depth, and image size are kept.
- **Catches faint, wide, and crossing trails,** including trails over galaxies, clusters, and nebulae.
- **GPU accelerated.** DirectML on Windows; CoreML on Apple Silicon, using the GPU or the Neural Engine.
- **Watch mode** cleans each frame as your capture software saves it.
- **Review and revert.** Step through every result and undo any frame with a false detection.
- **Desktop app and command-line tool** for Windows 10/11 and macOS 12 or later.

| | |
|---|---|
| ![The SatMasker main window in the dark theme after a finished run](docs/screenshot-dark.png) | ![The SatMasker main window in the light theme after a finished run](docs/screenshot-light.png) |

*Figure 1: The main window after a run, in the dark and light themes.*

## Overview

SatMasker is a pre-processing utility for astrophotography subframes.
A neural network scans each frame and gives every pixel a trail probability.
SatMasker then keeps only straight-line detections and masks them, plus a 2 px margin for the trail's glow (Figure 2).

![A 180 s subframe before and after SatMasker: the trail becomes a band of masked, zero-valued pixels](docs/before-after.png)

*Figure 2: A crop of a 180 s luminance subframe (ZWO ASI2600MM Pro), same stretch on both sides. The masked trail shows as black.*

### Why mask instead of remove?

- **Removal** fills the trail with an estimate from nearby pixels or an AI model. Those invented values enter the stack at full weight.
- **Masking** marks the trail as "no data." The other subframes supply real signal for that patch of sky.
- **Pixel rejection alone** is statistical. It can miss faint trails and halos, especially with few subframes.

Masking tells the stacker exactly which pixels to ignore, so every value in the final image comes from real photons.

## Install

Download the installer for your system from the [Releases page](https://github.com/WestwoodAstro/SatMasker/releases).

| System | Installer |
|---|---|
| Windows 10/11, 64-bit | Run `SatMasker-<version>-setup.exe`. Installs per user (no admin rights) or for all users. |
| macOS 12 or later, Apple Silicon | Open `SatMasker-<version>.dmg` and drag SatMasker to **Applications**. |

> [!IMPORTANT]
> Neither installer is code-signed, and the app isn't notarized.
> **Windows:** if SmartScreen appears, choose **More info > Run anyway**.
> **macOS 14 and earlier:** right-click the app and choose **Open**.
> **macOS 15 and later:** click **Open Anyway** in **System Settings > Privacy & Security**.

Start the app and check the status pill in the top-right corner:

- **Ready · DirectML** or **Ready · CoreML** means the GPU is in use.
- **Ready · CPU** means no usable GPU was found. Cleaning still works, several times slower.

## Clean a folder of subframes

1. Set **Input** to your subframe folder and **Output** to a folder for the cleaned copies.
   Use **Browse**, or drop a folder onto either field.
2. Optional: turn on **Enhance faint trails** in the **Detection** card.
   Each trail is then followed as far as the frame still shows it. This can add false detections.
3. Optional: set a **Master dark** if your camera has amp glow. See [Use a master dark](#use-a-master-dark).
4. Click **Start**.

Each frame appears in the results table as **Trail masked** or **Clean**, with its masked pixel count (Figure 1).
The cleaned copies are named `sat_<original name>`. Your original frames are never modified.

> [!TIP]
> On a Mac, the first run with a model takes a few extra seconds.
> SatMasker times the GPU and the Neural Engine, uses the faster one, and remembers the choice.

## Check and fix the results

1. Double-click a file name in the results to open the cleaned frame.
   Masked pixels show in red. Clear **Highlight masked pixels** to see them as zeros.
2. After the run, click **Review** at the top of the results to step through every frame.
   Use the arrow buttons or the **←** / **→** keys.
3. On masked frames, drag the **Before / after** divider, or click the image to move it (Figure 3).
4. If something other than a trail was masked, click **Revert**.
   SatMasker replaces the cleaned copy with an exact copy of the original and marks the frame **Reverted**.

Close the viewer with the **X**, Esc, or a click outside it. Cleaning continues while the viewer is open.

![The Review viewer with the before / after slider: the original trail on the left, the masked trail in red on the right](docs/screenshot-viewer.png)

*Figure 3: Review, with the original on the left of the divider and the masked trail on the right.*

## Stack the cleaned frames

Your stacker must leave zero-valued pixels out of the stack.

- **PixInsight ImageIntegration:** In **Pixel Rejection (1)**, select **Clip low range**.
  In **Pixel Rejection (3)**, set **Range low** to `0`. Every zero pixel is then rejected.
- **PixInsight WBPP:** These range settings aren't exposed.
  The masked pixels are extreme low outliers, so low-side rejection normally removes them.
- **Other software:** Check how it treats pixels with a value of zero.

Each cleaned file records what was done in its header.
For example, `TRAILCLN` marks a cleaned frame, `TRAILPX` holds the masked pixel count, and `TRAILTHR` holds the threshold.

## Use a master dark

Amp glow can look like a trail on uncalibrated frames. A master dark prevents that.

- Set **Master dark** to a FITS or XISF master, or to a folder of darks for SatMasker to combine.
- Match your subframes' camera, gain, temperature, and binning. A different exposure time is scaled.
- The dark is used for detection only. Your cleaned frames are **not** dark-subtracted.

You can skip the master dark if you run SatMasker on calibrated frames.

## Watch mode and saved sessions

- **Watch input folder** cleans the frames already in the folder, then each new frame once it's fully written.
  In watch mode, **Review** appears after you click **Stop**.
- Every run writes a plain-text log, `satmasker_<time>.log`, to the output folder.
- To reopen a past run, click **Open session…** or drop its log onto the window.
  Review and Revert work as before. Click **Close session** to start a new run.

SatMasker ships with one bundled model. To use your own, click **Change…** or drop an `.onnx` file onto the window.

## Command line

`satmasker-cli` does the same job from a terminal or script.
It's next to `SatMasker.exe` on Windows, and in `SatMasker.app/Contents/MacOS/` on macOS.

```bash
satmasker-cli -o cleaned lights/                    # every FITS / XISF file in a folder
satmasker-cli -o cleaned a.xisf b.fits              # specific files
satmasker-cli -o cleaned --extend verified lights/  # Enhance faint trails
satmasker-cli -o cleaned --dark darks/ lights/      # master dark (file or folder of darks)
```

It prints the inference backend and a timing summary:

```text
Inference backend: ONNX Runtime (CoreML, GPU, FP16)
...
Wall time: 3.6s for 3 frames = 1.18s per frame (stages overlapped)
```

Run `satmasker-cli --help` for all options, including `--threshold`, `--scales`, and `--threads`.

## How it works

1. **Normalize.** SatMasker subtracts the master dark, if set, and removes row and column banding.
   It scales each 512 × 512 tile by its background median and noise (MAD, median absolute deviation).
2. **Detect.** The network gives every pixel a trail probability. Overlapping tiles are averaged, so there are no seams.
3. **Widen.** Passes at 2× and 4× binning catch the full width of wide trails.
   They may only extend trails found at full resolution, which protects galaxy disks.
4. **Clean up.** The map is thresholded at 0.5. Gaps are closed and broken segments are joined with Hough line detection.
   Round blobs and diffraction spikes are dropped.
5. **Keep straight lines.** A detection must be straight to within a few pixels and at least 600 px long.
   Very straight lines qualify at 400 px, or 150 px if one end reaches the frame edge.
6. **Enhance faint trails (optional).** SatMasker sums brightness along the trail's path and beside it, walking outward.
   The mask stops where the trail no longer stands out from the sky.
7. **Mask.** The mask grows by 2 px to cover the halo. Those pixels are set to zero in the copy.

The network was trained on synthetic trails drawn over real subframes, from faint to saturated and thin to wide.

### Performance

The GPU runs one frame while the next is read and the previous one is written.
CPU work runs on a few low-priority threads, so capture software stays responsive.

| Mac | Seconds per 26 MP frame |
|---|---|
| M1 Pro (Neural Engine, chosen automatically) | 3.3 |
| M5 Max (GPU, chosen automatically) | 1.2 |

For the best speed, write the cleaned frames to a fast internal drive with free space.

## Limitations

- **Memory:** A run holds up to seven frames at once, about 1.3 GB for 26 MP frames.
- **Formats:** Tile-compressed FITS (`.fz`) isn't supported.
  XISF images must use attached data blocks (PixInsight's default).
- **Color:** Images must be single-channel: mono, or not yet debayered.
- **Amp glow:** It can be mistaken for a trail on uncalibrated frames. Use a master dark or calibrated frames.
- **Near-horizontal or near-vertical trails:** Within about 0.3° of either axis, banding removal flattens them, so they may be partly masked.
- **Very wide trails:** Trails wider than about 20 px may be partly masked.
- **Short trails:** A trail shorter than 400 px that lies fully inside the frame isn't masked. The minimum is 150 px if it reaches an edge.

## Build from source

### Prerequisites

- [Rust](https://rustup.rs), stable.
- Windows: Visual Studio C++ build tools. macOS: Xcode command-line tools.
- ONNX Runtime 1.24 in `runtime/`:
  - Windows: `onnxruntime.dll`, `DirectML.dll`, and `onnxruntime_providers_shared.dll`, from the `onnxruntime-directml` 1.24 package.
  - macOS: `libonnxruntime.dylib`, from the official `onnxruntime-osx-arm64` 1.24 release.
- The default model, `Models/sat_20261023.onnx`.

### Build and test

```bash
cargo build --release
cargo test --lib
```

This builds `target/release/SatMasker` (the app) and `target/release/satmasker-cli`.
The build copies the runtime next to them, so both run in place. The version comes from `Cargo.toml`.

### Build the installers

- **Windows**, with [Inno Setup 6](https://jrsoftware.org/isinfo.php). Writes `installer\SatMasker-<version>-setup.exe`:

  ```powershell
  powershell -ExecutionPolicy Bypass -File packaging\build-windows.ps1
  ```

- **macOS.** Writes `installer/SatMasker-<version>.dmg`:

  ```bash
  bash packaging/build-mac.sh
  ```

  The Mac build also bundles an FP16 (16-bit floating-point) copy of the model for the GPU and Neural Engine.
  It creates the copy when missing, which needs Python with `onnx` and `onnxconverter-common`.
  [packaging/MAC-BUILD.md](packaging/MAC-BUILD.md) covers the full process, including signing and notarization.

To get the GPU / Neural Engine choice on a Mac with your own model, run `python packaging/make_fp16.py <model>.onnx`.
Keep the resulting `<model>_fp16.onnx` next to the original.

### Project layout

| Path | Contents |
|---|---|
| `src/main.rs`, `src/gui/` | Desktop app (egui / eframe) |
| `src/bin/cli.rs` | Command-line tool |
| `src/model.rs` | Model loading, GPU / CPU inference, Mac speed test |
| `src/pipeline.rs` | Normalization, tiling, multi-scale detection, mask building |
| `src/morph.rs`, `src/hough.rs`, `src/spikes.rs` | Morphology, line bridging, diffraction-spike filter |
| `src/lines.rs` | Straight-line filter (drops nebula filaments and dust lanes) |
| `src/extend.rs` | Trail extension (Enhance faint trails) |
| `src/dark.rs` | Master dark: load one, or combine a folder of darks |
| `src/destripe.rs` | Row and column banding removal |
| `src/io.rs` | Single-frame cleaning, and overlapped read / detect / write for batches |
| `src/parallel.rs` | Low-priority CPU thread pool |
| `src/fits.rs`, `src/xisf.rs` | FITS and XISF reading and writing |
| `assets/` | App icons |
| `packaging/` | Installer scripts, model tools, third-party license notices |

## Feedback

Found a bug or have an idea? [Open an issue](https://github.com/WestwoodAstro/SatMasker/issues).


## License and credits

Copyright © 2026 Loran Hughes.

SatMasker is released under the [MIT License](LICENSE), which covers the source code and the trained models in `Models/`.

SatMasker is by Loran Hughes ([WestwoodAstro.net](https://westwoodastro.net)).
It uses [ONNX Runtime](https://onnxruntime.ai) (MIT License), [egui](https://github.com/emilk/egui), and many other open-source Rust libraries.
ONNX Runtime's license and notices are in `packaging/licenses/`.
The installers include those notices and a list of every Rust library with its license.
