![SatMasker: finds and masks satellite trails in your astro subframes, automatically](docs/banner.png)

# SatMasker

SatMasker finds satellite trails in your astrophotography subframes and masks
them out before you stack. A neural network scans each frame. Satelliite trail pixels, with a small margin for the
trail's glow, are set to a value of zero in a copy of the frame. Your stacking software
then ignores those pixels and the rest of the stack fills them in with
real data.

- **FITS and/or PixInsight XISF** in, the same format out, with all headers and
  metadata kept. Pixel data keeps its original type too, so a 16-bit frame
  stays 16-bit and the same size.
- **GPU accelerated**: DirectML on any DirectX 12 GPU in Windows (the
  highest performance GPU if you have more than one), CoreML on Apple Silicon Macs.
  About 1.7 s per 26-megapixel frame (RTX 3080, saving to a fast drive):
  while the GPU checks one frame, the next is read and the previous one is
  written. A slow output drive adds to that: a nearly full SSD, a USB hard
  drive or a network folder can take seconds to save some frames. SatMasker
  keeps a few finished frames waiting so short stalls don't hold up the GPU,
  but for the best speed save the cleaned frames to a fast internal drive
  with free space. The CPU work runs
  on a few low-priority threads, so capture software and other programs stay
  responsive. Without a usable GPU it runs on the CPU (several times
  slower), with the whole app at below-normal priority during a run.
- **Faint, bright, wide and multiple trails**, including trails crossing
  galaxies, star clusters and nebulae, with a low rate of false positive detections.
- **Watch mode** cleans frames as your capture software saves them.
- **Optional master dark** to compensate for amp glow and hot pixels. Subframes remain uncalibrated.
- **Frame viewer and Review**: double-click any result to see the cleaned
  frame with the masked pixels highlighted, or step through every frame of a
  finished run. Revert any frame where something that wasn't a trail
is masked.
- **Desktop app and command-line tool**, for Windows 10/11 and macOS 12+.

| | |
|---|---|
| ![SatMasker, dark theme](docs/screenshot-dark.png) | ![SatMasker, light theme](docs/screenshot-light.png) |

## Before and after

![A 180 s subframe before and after SatMasker: the trail becomes a band of masked (zero) pixels](docs/before-after.png)

A crop from a 180 s luminance subframe (ZWO ASI2600MM Pro), shown with the
same stretch on both sides. On the right, every pixel the trail impacted is
now set to 0 and shows as black. All other pixels are unchanged, bit for bit.

## Why mask instead of remove?

There are two ways to deal with a trail in a subframe:

- **Removal** replaces the trail with an estimate of what was underneath it
  by interpolating from neighboring pixels or by having an AI fill it in.
  The frame looks clean, but those pixels are invented. They go into your
  stack weighted the same as real data. Smooth patches, faint ghosts of the trail
  or misplaced stars become a permanent part of the stacked image.
- **Masking** marks the trail pixels as "no data"
  (zero) and changes nothing else. At integration those pixels are left out,
  and the other subframes, where the satellite wasn't, provide real signal
  for that part of the sky. Every value in your final image comes from real
  photons.

Why not rely on the stacker's pixel rejection alone? Sigma clipping catches many trails, but it works statistically. It can miss faint trails and
the soft halo around bright ones and struggles when you have only a few
subframes or several trails cross the same region. Masking tells the
stacker exactly which pixels are bad, so nothing depends on the statistics.

SatMasker keeps you in control:

- Your original frames are never modified; SatMasker writes cleaned copies
  named `sat_<name>`.
- Each copy records what was done in its FITS/XISF header: `TRAILCLN`, `TRAILPX` (how
  many pixels were masked), `TRAILTHR` (threshold), and so on.

**Stacking with masked frames:** your stacker needs to leave the zero-valued
pixels out of the stack.

- **PixInsight ImageIntegration:** check **Clip low range** in the
  *Pixel Rejection (1)* section, and set **Range low** to 0 in
  *Pixel Rejection (3)*. Every zero pixel is then rejected, whatever the
  rejection algorithm.
- **PixInsight WBPP:** these range settings aren't shown. The masked pixels
  are still extreme low outliers, so the low-side pixel rejection (Sigma low,
  Linear fit low, and so on) normally removes them.
- **Other software:** check how it treats pixels with a value of 0.

## Install

Download the installer for your system from the Releases page.

- **Windows 10/11 (64-bit):** run `SatMasker-<version>-setup.exe`. It
  installs for your user account without needing administrator rights, or
  for all users if you choose. The installer isn't code-signed yet, so
  Windows SmartScreen may show "Windows protected your PC": choose **More
  info → Run anyway**.
- **macOS 12 or later, Apple Silicon:** open `SatMasker-<version>.dmg` and
  drag SatMasker to Applications. The app isn't notarized yet:
  - macOS 14 and earlier: right-click SatMasker and choose **Open**.
  - macOS 15 and later: go to **System Settings → Privacy & Security** and
    click **Open Anyway**.

## Using the app

1. Choose the folder with your subframes (**Input**) and where the cleaned
   copies should go (**Output**). Use Browse, or drop a folder onto either
   field.
2. If you want to detect faint trails, turn on **Enhance faint
   trails** in the **Detection** card (off by default). Each trail is then
   followed as far as the frame still shows it, usually to the frame edges.
   A trail that really ends partway isn't masked any further. This setting may increase false detections.
3. If you use a camera with amp glow, set a **Master dark** file
   (FITS or XISF) or a folder of dark frames which
   SatMasker will combine. It must match your subframes (camera, gain,
   temperature, binning; a different exposure time is scaled). It is
   used for trail detection only. SatMasker subtracts it before looking for
   trails, but your cleaned frames are not dark-subtracted. Alternatively,
   run SatMasker on calibrated frames.
4. Press **Start**. The results table shows each frame as **Trail masked**
   or **Clean**, with the number of pixels masked.
5. Double-click a file name in the results to check what was masked. The
   cleaned frame opens in a pop-up, stretched so faint detail shows, with
   the masked pixels in red (uncheck **Highlight masked pixels** to see them
   as the black, zero-valued pixels they are in the file). Close it with the
   **X**, Esc, or a click outside it. Cleaning carries on while it's open.
6. When the run is complete, press **Review** at the top of the results to
   step through all the cleaned frames in the same viewer. Use the arrow
   buttons or the ← / → keys; each frame shows its **Trail masked** or
   **Clean** pill. On frames with a mask, a before / after slider compares
   the original (left) with the cleaned frame (right): drag the divider, or
   click anywhere on the image to move it there. Uncheck **Before / after**
   to see the whole cleaned frame. Close it with the **X** or Esc. (In
   watch mode, Review appears once you press Stop.)
7. If SatMasker masked something that isn't a trail, press **Revert** in
   the viewer. The cleaned copy (`sat_<name>`) is replaced by an exact copy
   of the original frame and the frame is
   marked **Reverted** in the viewer and the results. Your original frame
   isn't touched, and the revert is noted in the run's log file.

![Review with the before / after slider: the original trail on the left, the masked trail in red on the right](docs/screenshot-viewer.png)

**Coming back to a run later:** every run writes a log, `satmasker_<time>.log`
(plain text), to the output folder. It records the input and output folders
and every frame's result. Click **Open session…** at the top of the results
pane or drop the log onto the window,to bring that run back: the results and
folders fill in and **Review** works as before, including **Revert**, which
is noted in the same log. **Start** is grayed out while a previous session
is shown; click **Close session** to start a new run.

Turn on **Watch input folder** to keep the session running while you image.
Frames already in the folder are cleaned first; after that, each new frame is
cleaned once your capture software has finished writing it. Every run also
writes a timestamped `satmasker_<time>.log` to the output folder.

The app follows your system's light or dark setting; the button in the
header switches between system, dark and light. To use a different model,
click **Change…** or drop an `.onnx` file onto the window.

## Command line

`satmasker-cli` (Windows: next to `SatMasker.exe`; macOS: inside
`SatMasker.app/Contents/MacOS/`) does the same from a terminal or a script:

```
satmasker-cli -o cleaned  lights/                # every FITS / XISF file in a folder
satmasker-cli -o cleaned  a.xisf b.fits          # specific files
satmasker-cli -o cleaned  --extend verified lights/   # Enhance faint trails
satmasker-cli -o cleaned  --dark darks/ lights/        # master dark (file or folder of darks)
```

Run `satmasker-cli --help` for all options.

## How it works

1. **Normalize.** Master dark (if defined) is subtracted first. Then any
   row and column banding is removed: each row and column
   offset is measured against the frame's large-scale background and
   subtracted, so a slightly bright band isn't mistaken for a trail. Each 512 × 512 tile is then scaled
   by its own background median and noise level (MAD) and very bright
   values are compressed, so faint and saturated trails both fall in the
   range the network was trained on.
2. **Detect.** A neural network gives
   every pixel a trail probability. Overlapping tiles are averaged, so there
   are no seams.
3. **Widen.** The frame is also run at 2× and 4× binning to catch the full
   width of wide trails. Those passes may only extend a trail already found
   at full resolution, which keeps galaxy disks from being masked.
4. **Clean up.** The probability map is thresholded, small gaps along each
   trail are closed, and broken segments of the same trail are joined
   (Hough line detection). Short or round blobs are dropped and diffraction
   spikes are ignored.
5. **Keep straight lines only.** Each
   detection is searched for straight lines. Only lines that are
   straight to within a few pixels and at least 600 px long are kept. Shorter
   lines are kept when they are very straight (within about a pixel) and at
   least 400 px long, or 150 px when one end runs into the frame edge.
6. **Enhance faint trails (optional).** SatMasker walks outward from where
   the trail was found, adding up the brightness
   in the trail's path and in the sky beside it. The mask goes as far as the
   trail still stands out. Added up over hundreds of pixels, this sees
   trails far too faint to show pixel by pixel.
7. **Mask.** The trail mask is widened by 2 pixels to cover its halo, and
   those pixels are set to 0 in a copy of the frame.

The network was trained on synthetic trails drawn over real subframes. They
span faint to saturated brightness, thin to wide trails, and mixed
with features it must learn to ignore.

## Limitations

- Several frames are in memory at once while a run is going (four being worked on, plus up to three waiting to be saved): about 1.3 GB for 26-megapixel frames, more for larger sensors.
- Tile-compressed FITS (`.fz`) isn't supported yet.
- XISF images must be stored as attached data blocks. This is PixInsight's default, but images embedded inside the XISF header aren't read.
- Color images are analyzed as a luminance channel and the same mask is applied to every channel. Images must be single-channel (mono, or not yet debayered).
- Amp glow can be mistaken for trails on uncalibrated frames. Set a master dark or run SatMasker on calibrated frames.
- A trail within about 0.3° of exactly horizontal or vertical is partly flattened by the banding removal process and may only be partly masked .
- Very wide trails (more than about 20 px across) may be masked only partially.
 
- Short trails are kept only when they are very straight and at least 400 px long, or 150 px when one end reaches the frame edge. A shorter or less straight trail that lies entirely inside the frame isn't masked.


## Building from source

You need [Rust](https://rustup.rs) (stable) plus, on Windows, the Visual
Studio C++ build tools, or on macOS, the Xcode command-line tools.

```
cargo build --release
```

This builds `target/release/SatMasker` (the app) and
`target/release/satmasker-cli`. Two sets of files must be in place:

| Path | Contents |
|---|---|
| `Models/sat_20261023.onnx` | The trained network (the default model). |
| `runtime/` | ONNX Runtime 1.24. Windows: `onnxruntime.dll`, `DirectML.dll`, `onnxruntime_providers_shared.dll` (from the `onnxruntime-directml` 1.24 package). macOS: `libonnxruntime.dylib` (from the official `onnxruntime-osx-arm64` 1.24 release). |

The build copies the runtime next to the programs, so
`target/release/SatMasker` runs as is.

**Installers:**

- **Windows**, with [Inno Setup 6](https://jrsoftware.org/isinfo.php):
  ```
  powershell -ExecutionPolicy Bypass -File packaging\build-windows.ps1
  ```
  Writes `installer\SatMasker-<version>-setup.exe`.
- **macOS:**
  ```
  bash packaging/build-mac.sh
  ```
  Writes `installer/SatMasker-<version>.dmg`.
  [packaging/MAC-BUILD.md](packaging/MAC-BUILD.md) walks through it step by
  step, including signing and notarization.

The version number comes from `Cargo.toml`. Run the unit tests with
`cargo test --lib`.

### Project layout

| Path | What it is |
|---|---|
| `src/main.rs`, `src/gui/` | Desktop app (egui / eframe) |
| `src/bin/cli.rs` | Command-line tool |
| `src/model.rs` | Model loading and GPU / CPU inference |
| `src/pipeline.rs` | Normalization, tiling, multi-scale detection, mask building |
| `src/morph.rs`, `src/hough.rs`, `src/spikes.rs` | Morphology, line bridging, diffraction-spike filter |
| `src/lines.rs` | Straight-line filter (drops nebula filaments and dust lanes) |
| `src/extend.rs` | Trail extension (to the edge, or following faint trails) |
| `src/dark.rs` | Master dark for detection (load, or combine a folder of darks) |
| `src/destripe.rs` | Row / column banding removal (for detection) |
| `src/io.rs` | Cleaning one frame, and many with reading, detection and writing overlapped |
| `src/parallel.rs` | Low-priority CPU thread pool, thread count |
| `src/fits.rs`, `src/xisf.rs` | FITS and XISF reading and writing |
| `assets/` | App icons |
| `packaging/` | Installer scripts and third-party license notices |

## 
## License

SatMasker is released under the [MIT License](LICENSE), which covers the
source code and the trained model in `Models/`.

## Credits

SatMasker is by Loran Hughes ([WestwoodAstro.net](https://westwoodastro.net)).
It uses [ONNX Runtime](https://onnxruntime.ai) (MIT license), and
[egui](https://github.com/emilk/egui) and many other open-source Rust
libraries. ONNX Runtime's license and notices are in `packaging/licenses/`.
The installers include those, plus a list of every Rust library with its
license, in a `licenses` folder.
