![SatMasker: finds and masks satellite trails in your astro subframes, automatically](docs/banner.png)

# SatMasker

SatMasker finds satellite trails in your astrophotography subframes and masks
them out before you stack. A neural network scans each frame. The trail pixels, together with a small margin for the
trail's glow, are set to zero in a copy of the frame. Your stacking software
then leaves those pixels out, and the rest of the stack fills them in with
real data.

- **FITS and/or PixInsight XISF** in, the same format out, with all headers and
  metadata kept. Pixel data keeps its original type too, so a 16-bit frame
  stays 16-bit and the same size.
- **GPU accelerated**: DirectML on any DirectX 12 GPU on Windows (the
  high-performance one on laptops with two), CoreML on Apple Silicon Macs.
  On a Mac, the first run times the GPU against the Neural Engine and keeps
  the faster one for later runs (which one wins depends on the chip); the
  log shows the result. About 1.7 s per 26-megapixel frame on an RTX 3080,
  1.2 s on an M5 Max and 3.3 s on an M1 Pro (saving to a fast drive):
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
  galaxies, star clusters and nebulae, without masking the galaxies, dust
  lanes or nebula filaments themselves.
- **Watch mode** cleans frames as your capture software saves them.
- **Optional master dark** so amp glow and hot pixels aren't mistaken for
  trails, without calibrating your frames first.
- **Frame viewer and Review**: double-click any result to see the cleaned
  frame with the masked pixels highlighted, or step through every frame of a
  finished run, and revert any frame where something that wasn't a trail
  was masked.
- **Desktop app and command-line tool**, for Windows 10/11 and macOS 12+.

| | |
|---|---|
| ![SatMasker, dark theme](docs/screenshot-dark.png) | ![SatMasker, light theme](docs/screenshot-light.png) |

## Before and after

![A 180 s subframe before and after SatMasker: the trail becomes a band of masked (zero) pixels](docs/before-after.png)

A crop from a 180 s luminance subframe (ZWO ASI2600MM Pro), shown with the
same stretch on both sides. On the right, every pixel the trail touched is
now 0 and shows as black. Every other pixel is unchanged, bit for bit.

## Why mask instead of remove?

There are two ways to deal with a trail in a subframe:

- **Removal** replaces the trail with an estimate of what was underneath it
  by interpolating from neighboring pixels or by having an AI fill it in.
  The frame looks clean, but those pixels are invented. They go into your
  stack weighted like real data. Smooth patches, faint ghosts of the trail
  or misplaced stars become a permanent part of the result, and they're hard
  to spot later.
- **Masking** marks the trail pixels as "no data"
  (zero) and changes nothing else. At integration those pixels are left out,
  and the other subframes, where the satellite wasn't, provide real signal
  for that part of the sky. Every value in your final image comes from real
  photons.

Why not rely on the stacker's pixel rejection alone? Sigma clipping does
catch many trails, but it works statistically. It can miss faint trails and
the soft halo around bright ones, and it struggles when you have only a few
subframes or several trails cross the same region. Masking tells the
stacker exactly which pixels are bad, so nothing depends on the statistics.

Masking also keeps you in control:

- Your original frames are never modified; SatMasker writes cleaned copies
  named `sat_<name>`.
- Each copy records what was done in its header: `TRAILCLN`, `TRAILPX` (how
  many pixels were masked), `TRAILTHR` (threshold), and so on.

**Stacking with masked frames:** your stacker needs to leave the zero-valued
pixels out of the stack.

- **PixInsight ImageIntegration:** check **Clip low range** in the
  *Pixel Rejection (1)* section, and set **Range low** to 0 in
  *Pixel Rejection (3)*. Every zero pixel is then rejected, whatever the
  rejection algorithm.
- **PixInsight WBPP:** these range settings aren't shown. The masked pixels
  are still extreme low outliers, so the low-side pixel rejection (Sigma low,
  Linear fit low, and so on) normally removes them. This works best with
  more subframes; use at least 8 to 10. To confirm, have WBPP generate
  rejection maps: the trail should show up in the low rejection map of the
  master light.
- **Other software:** check how it treats pixels with a value of 0.

## Install

Download the installer for your system from the
[Releases page](https://github.com/WestwoodAstro/SatMasker/releases/latest).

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
2. If faint trails come out only partly masked, turn on **Enhance faint
   trails** in the **Detection** card (off by default). Each trail is then
   followed as far as the frame still shows it, usually to the frame edges.
   A trail that really ends partway (the satellite entered Earth's shadow)
   isn't masked any further. It may increase false positives slightly.

   If your camera shows amp glow (a bright glow from a frame edge or
   corner), set a **Master dark** in the same card: a master dark file
   (FITS or XISF, e.g. from PixInsight) or a folder of dark frames, which
   SatMasker combines itself. It must match your subframes (camera, gain,
   temperature, binning; a different exposure time is scaled for). It is
   used for detection only: SatMasker subtracts it before looking for
   trails, but your cleaned frames are not dark-subtracted. Alternatively,
   run SatMasker on calibrated frames.
3. Press **Start**. The results table shows each frame as **Trail masked**
   or **Clean**, with the number of pixels masked.
4. Double-click a file name in the results to check what was masked. The
   cleaned frame opens in a pop-up, stretched so faint detail shows, with
   the masked pixels in red (uncheck **Highlight masked pixels** to see them
   as the black, zero-valued pixels they are in the file). Close it with the
   **X**, Esc, or a click outside it. Cleaning carries on while it's open.
5. When the run is complete, press **Review** at the top of the results to
   step through all the cleaned frames in the same viewer. Use the arrow
   buttons or the ← / → keys; each frame shows its **Trail masked** or
   **Clean** pill. On frames with a mask, a before / after slider compares
   the original (left) with the cleaned frame (right): drag the divider, or
   click anywhere on the image to move it there. Uncheck **Before / after**
   to see the whole cleaned frame. Close it with the **X** or Esc. (In
   watch mode, Review appears once you press Stop.)
6. If SatMasker masked something that isn't a trail, press **Revert** in
   the viewer. The cleaned copy (`sat_<name>`) is replaced by an exact copy
   of the original frame, so nothing in it is masked, and the frame is
   marked **Reverted** in the viewer and the results. Your original frame
   isn't touched, and the revert is noted in the run's log file. To mask the
   frame again, run SatMasker on it again. Revert is available in the
   double-click viewer too.

![Review with the before / after slider: the original trail on the left, the masked trail in red on the right](docs/screenshot-viewer.png)

**Coming back to a run later:** every run writes a log, `satmasker_<time>.log`
(plain text), to the output folder. It records the input and output folders
and every frame's result. Click **Open session…** at the top of the results,
or drop the log onto the window, to bring that run back: the results and
folders fill in and **Review** works as before, including **Revert**, which
is noted in the same log. **Start** is grayed out while a previous session
is shown; click **Close session** to start a new run. Logs from versions
before 1.3.11 open too, but don't record the input folder, so Revert isn't
available for them.

Turn on **Watch input folder** to keep the session running while you image.
Frames already in the folder are cleaned first; after that, each new frame is
cleaned once your capture software has finished writing it. Every run also
writes a timestamped `satmasker_<time>.log` to the output folder.

The app follows your system's light or dark setting; the button in the
header switches between system, dark and light. To use a different model,
click **Change…** or drop an `.onnx` file onto the window. On a Mac, a
half-precision copy named `<model name>_fp16.onnx` next to it is used
automatically when it is faster (`packaging/make_fp16.py` makes one).

## Command line

`satmasker-cli` (Windows: next to `SatMasker.exe`; macOS: inside
`SatMasker.app/Contents/MacOS/`) does the same from a terminal or a script:

```
satmasker-cli -o cleaned  lights/                # every FITS / XISF file in a folder
satmasker-cli -o cleaned  a.xisf b.fits          # specific files
satmasker-cli -o cleaned  --extend verified lights/   # Enhance faint trails
satmasker-cli -o cleaned  --dark darks/ lights/        # master dark (file or folder of darks)
```

Run `satmasker-cli --help` for all options, such as `--no-line-filter` to
keep curved detections (see step 5 below), or `--threads N` to set how many
CPU threads it uses (default: half your cores, at most 6). For each frame it
also prints how long reading, banding removal, the network, mask building
and writing took, and an average over the run at the end, which helps when
working out whether a slow disk or network folder is holding things up.

## How it works

1. **Normalize.** With a master dark, it is first subtracted. Then the
   sensor's row and column banding is removed: each row's and column's
   offset is measured against the frame's large-scale background and
   subtracted, so a slightly bright band isn't mistaken for a horizontal
   trail. Both are for detection only. Each 512 × 512 tile is then scaled
   by its own background median and noise level (MAD), and very bright
   values are compressed, so faint and saturated trails both fall in the
   range the network was trained on.
2. **Detect.** A U-Net segmentation network (ONNX, run by ONNX Runtime) gives
   every pixel a trail probability. Overlapping tiles are averaged, so there
   are no seams.
3. **Widen.** The frame is also run at 2× and 4× binning, to catch the full
   width of wide trails. Those passes may only extend a trail already found
   at full resolution, which keeps galaxy disks from being masked.
4. **Clean up.** The probability map is thresholded, small gaps along each
   trail are closed, and broken segments of the same trail are joined
   (Hough line detection). Short or round blobs are dropped, and diffraction
   spikes are left out: lines through a bright star that fade with distance
   from it.
5. **Keep straight lines only.** A satellite trail is straight across the
   frame; nebula filaments and galaxy dust lanes curve or are short. Each
   detection is searched for straight lines, and only lines that are
   straight to within a few pixels and at least 600 px long are kept. Shorter
   lines are kept when they are very straight (within about a pixel) and at
   least 400 px long, or 150 px when one end runs into the frame edge: a
   slow satellite, or one entering or leaving the frame during the
   exposure. A trail crossing a filament keeps its trail pixels and loses
   the filament around it.
6. **Enhance faint trails (optional).** SatMasker walks outward from where
   the trail was found, adding up the brightness
   in the trail's path and in the sky beside it, and compares that with
   parallel control lines away from the trail. The mask goes as far as the
   trail still stands out. Added up over hundreds of pixels, this sees
   trails far too faint to show pixel by pixel.
7. **Mask.** The trail mask is widened by 2 pixels to cover its halo, and
   those pixels are set to 0 in a copy of the frame.

The network was trained on synthetic trails drawn over real subframes. They
span faint to saturated brightness and thin to wide trails, and are mixed
with spiked stars and other features it must learn to ignore.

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
| `Models/sat_20261023_fp16.onnx` | macOS only: a half-precision copy for the Neural Engine / GPU speed test. The Mac build script makes it if it's missing or older than the model. |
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
  Writes `installer/SatMasker-<version>.dmg`. Making the half-precision
  model needs Python with the `onnx` and `onnxconverter-common` packages
  (`PYTHON=` picks which Python).
  [packaging/MAC-BUILD.md](packaging/MAC-BUILD.md) walks through it step by
  step, including signing and notarization.

The version number comes from `Cargo.toml`. Run the unit tests with
`cargo test --lib`.

### Project layout

| Path | What it is |
|---|---|
| `src/main.rs`, `src/gui/` | Desktop app (egui / eframe) |
| `src/bin/cli.rs` | Command-line tool |
| `src/model.rs` | Model loading and GPU / CPU inference (on macOS, the GPU / Neural Engine speed test) |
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
| `packaging/` | Installer scripts, third-party license notices, and the model tools `add_explicit_pads.py` (makes a model loadable by CoreML's faster format) and `make_fp16.py` (half-precision copy) |

## Limitations

- Several frames are in memory at once while a run is going (four being
  worked on, plus up to three waiting to be saved): about 1.3 GB for
  26-megapixel frames, more for larger sensors.
- On a Mac, a model of your own runs fastest after
  `packaging/add_explicit_pads.py` has been applied to it. Without that,
  CoreML falls back to its older format, which works but is several times
  slower. The bundled model is already done.
- Tile-compressed FITS (`.fz`) isn't supported yet.
- XISF images must be stored as attached data blocks. This is PixInsight's
  default, but images embedded inside the XISF header aren't read.
- Color XISF images are analyzed as one luminance channel, and the same mask
  is applied to every channel. Color FITS cubes aren't supported; FITS
  frames must be single-channel (mono, or not yet debayered).
- Amp glow can be mistaken for trails on uncalibrated frames. Set a master
  dark or run SatMasker on calibrated frames.
- A trail within about 0.3° of exactly horizontal or vertical is partly
  flattened by the banding removal and may be masked only partly
  (`satmasker-cli --no-destripe` turns that step off).
- Very wide trails (more than about 20 px across) may be masked only partly.
  Check the results on frames with unusually bright passes.
- Short trails are kept only when they are very straight and at least
  400 px long, or 150 px when one end reaches the frame edge. A shorter or
  less straight trail that lies entirely inside the frame isn't masked.

## License

SatMasker is released under the [MIT License](LICENSE), which covers the
source code and the trained model in `Models/`.

## Credits

SatMasker is by Loran Hughes ([WestwoodAstro.net](https://westwoodastro.net)).
It was developed with the help of
[Claude Code](https://claude.com/claude-code), Anthropic's AI coding
assistant.

It uses [ONNX Runtime](https://onnxruntime.ai) (MIT license), and
[egui](https://github.com/emilk/egui) and many other open-source Rust
libraries. ONNX Runtime's license and notices are in `packaging/licenses/`.
The installers include those, plus a list of every Rust library with its
license, in a `licenses` folder.
