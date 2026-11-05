# Building SatMasker on your Mac

A step-by-step guide to running `packaging/build-mac.sh`, which builds
`SatMasker.app` and the `SatMasker-1.3.16.dmg` installer.

You need an Apple Silicon Mac (M1 or later) on macOS 12 or newer, about 5 GB
of free disk space, and an internet connection for the first build.

---

## 1. Copy the project to the Mac

The script expects the same folder layout as on the PC: the `Rust` folder
inside the `SatMasker` folder, with the model one level up.
The easiest way is to copy the whole `SatMasker` folder (USB drive, network
share or cloud drive) to, for example, your home folder. You can leave these
out to save space, since they are Windows-only or rebuilt anyway:

- `SatMasker/dist`, `SatMasker/build`, `SatMasker/installer`
- `SatMasker/Rust/target`, `SatMasker/Rust/dist`, `SatMasker/Rust/installer`

What must be there:

```
SatMasker/
├── Models/sat_20261023.onnx
├── Models/sat_20261023_fp16.onnx   (optional: the build makes it if missing)
├── Trail/                      (optional: test frames)
└── Rust/
    ├── Cargo.toml, Cargo.lock, build.rs
    ├── src/, runtime/
    ├── assets/                 (icons, including Sat_Icon.icns)
    └── packaging/build-mac.sh
```

In the commands below, replace `~/SatMasker` with wherever you put it.

## 2. Install Apple's command-line developer tools

Open **Terminal** (Applications → Utilities) and run:

```
xcode-select --install
```

Click **Install** in the dialog and wait for it to finish. If it says the
tools are already installed, you're set. Check with:

```
xcode-select -p
```

It should print a path such as `/Library/Developer/CommandLineTools`.

## 3. Install Rust

```
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Press **Enter** to accept the standard installation. When it finishes, load
Rust into the current Terminal window (new windows do this automatically):

```
source "$HOME/.cargo/env"
```

Check the version. It must be 1.95 or newer:

```
rustc --version
```

If Rust was already installed and is older, update it with `rustup update`.

## 4. Get ONNX Runtime for macOS

SatMasker runs the model through ONNX Runtime, which on the Mac uses Apple's
CoreML for GPU acceleration (MLProgram format; see "CoreML speed" below). The script needs
`libonnxruntime.dylib`, version **1.24** to match the Windows build. Use
either option.

### Option A: download the official release (no Python needed)

1. Open https://github.com/microsoft/onnxruntime/releases and find the
   newest **v1.24.x** release.
2. Under **Assets**, download `onnxruntime-osx-arm64-1.24.x.tgz`.
3. Unpack it and copy the library into the project:

```
cd ~/Downloads
tar -xzf onnxruntime-osx-arm64-1.24.*.tgz
cp onnxruntime-osx-arm64-1.24.*/lib/libonnxruntime.1.24.*.dylib ~/SatMasker/Rust/runtime/libonnxruntime.dylib
```

### Option B: let the script take it from Python

The script copies the library automatically from the `onnxruntime` Python
package if `runtime/libonnxruntime.dylib` is missing. This needs Python 3.10
or newer (macOS's built-in `python3` is too old; install one from
python.org or Homebrew). Using a virtual environment:

```
python3 -m venv ~/ort-env
source ~/ort-env/bin/activate
python3 -m pip install "onnxruntime==1.24.*" onnx onnxconverter-common
python3 -c "import onnxruntime as o; print(o.__version__, o.get_available_providers())"
```

The last line should show a 1.24 version and include
`CoreMLExecutionProvider`. Keep this Terminal window open (the environment
active) for step 5.

Whichever option you used, the build also needs Python with `onnx` and
`onnxconverter-common` the first time (and whenever the model changes), to
make the model's FP16 copy (see "CoreML speed"). With Option A, install
them in the same kind of virtual environment:
`python3 -m pip install onnx onnxconverter-common`. Or set `PYTHON` to a
Python that has them: `PYTHON=~/ort-env/bin/python3 bash packaging/build-mac.sh`.

## 5. Run the build

```
cd ~/SatMasker/Rust
bash packaging/build-mac.sh
```

The first build downloads and compiles about 400 open-source Rust libraries
and takes 5–10 minutes; later builds take well under a minute. It finishes
with:

```
== SatMasker 1.3.16, model sat_20261023.onnx
== making ../Models/sat_20261023_fp16.onnx     (first build only)
FP16 copy -> ../Models/sat_20261023_fp16.onnx
== cargo build --release
    Finished `release` profile [optimized] target(s) in ...
== signing (ad-hoc)
== building the .dmg
== done: dist/SatMasker.app and installer/SatMasker-1.3.16.dmg
```

## 6. Test it before installing

Start the app straight from the build folder:

```
open dist/SatMasker.app
```

Check that the status pill in the top-right corner says **Ready · CoreML**.
If it says **CPU**, see Troubleshooting.

For a quick command-line test on the benchmark frames (if you copied
`Trail`):

```
dist/SatMasker.app/Contents/MacOS/satmasker-cli -o ~/Desktop/sat-test ../Trail
```

It should print `Inference backend: ONNX Runtime (CoreML, GPU, FP16)` or
`(CoreML, Neural Engine, FP16)`, then the speed test's result on the first
run (later runs say the choice was remembered), and clean each frame. Open one of the cleaned `.xisf` files in PixInsight to confirm it
reads correctly.

## 7. Install

```
open installer/SatMasker-1.3.16.dmg
```

Drag **SatMasker** onto the **Applications** folder in the window that opens,
then eject the disk image.

Because the app isn't signed with an Apple Developer ID, macOS may block the
first launch:

- **macOS 14 and earlier:** right-click SatMasker in Applications, choose
  **Open**, then **Open** again.
- **macOS 15 and later:** try to open it once, then go to **System Settings →
  Privacy & Security**, scroll down and click **Open Anyway**.

You only need to do this once. A copy built on your own Mac often opens
without the prompt; a `.dmg` copied to another Mac always shows it.

## Troubleshooting

| Message or symptom | Fix |
|---|---|
| `xcrun: error: invalid active developer path` or linker errors | Step 2: `xcode-select --install` |
| `rustc ... is not supported` / requires a newer rustc | `rustup update` |
| `ONNX Runtime not found: put libonnxruntime.dylib in runtime/...` | Step 4 (with Option B, activate the environment first) |
| `default model not found: ../Models/sat_20261023.onnx` | Copy `Models/sat_20261023.onnx` next to the `Rust` folder (step 1) |
| `cp: ../Sat_Icon.icns: No such file or directory` | Your `packaging/build-mac.sh` is an old copy; replace it with the current one from the PC |
| `app icon not found: need Rust/assets/Sat_Icon.icns or Rust/Sat_Icon.png` | Copy `Rust/assets` (or `Rust/Sat_Icon.png`) from the PC |
| App shows **CPU** instead of **CoreML** | Start it from Terminal to see why: `dist/SatMasker.app/Contents/MacOS/SatMasker`, then look for a "GPU (CoreML) unavailable" line. Make sure the ONNX Runtime library is the official macOS build. |
| Build stops with `could not make the FP16 model` | Python lacks the converter: `python3 -m pip install onnx onnxconverter-common`, or point `PYTHON` at a Python that has it (see step 4) |
| Cleaning is slow (~6 s per 26 MP frame on an M-series Max) and Terminal shows `GPU (CoreML) unavailable: ... Required param 'pad' is missing` | The model has Conv / MaxPool nodes without explicit `pads`, so CoreML fell back to the older, slower NeuralNetwork format. Patch it: `pip install onnx`, then `python packaging/add_explicit_pads.py ../Models/<model>.onnx` (same math, same results) |
| App shows **ONNX Runtime not found** | `dist/SatMasker.app/Contents/Frameworks/libonnxruntime.dylib` is missing; rerun the script |

If anything else fails, copy the Terminal output and send it over.

## CoreML speed

The app asks CoreML for the **MLProgram** format on the GPU, falling back to
the older NeuralNetwork format, then to the CPU. On an M5 Max, the network on
a 26 MP frame (236 tiles) takes 1.7 s with MLProgram vs 6.8 s with
NeuralNetwork (no faster than the CPU): 5.6 -> 1.8 s per frame overall.
With the FP32 model, adding the Neural Engine was 3-18x slower (it only
computes in FP16; see below), and batches larger than 16 were slower too. MLProgram needs explicit `pads` on every Conv
/ MaxPool node; `packaging/add_explicit_pads.py` adds them (zeros, which is
what a missing `pads` means anyway). `Models/sat_20261023.onnx` is already
patched. Export new models with explicit pads, or run the script on them.

### GPU or Neural Engine

The app bundles an FP16 copy of the model (`sat_20261023_fp16.onnx`, made by
`packaging/make_fp16.py`) and runs it on the GPU or the Neural Engine,
whichever is faster on that Mac. The first run with a model times both
(a few seconds, while the status shows Loading) and remembers the winner in
`~/Library/Application Support/SatMasker/coreml_units.json`; the test runs
again when the model file, the Mac (chip or macOS version) or the SatMasker
version changes. Delete that file to force a new test.

| Mac | FP32 GPU | FP16 GPU | FP16 Neural Engine |
|---|---|---|---|
| M1 Pro (16", 2021) | 7.2 s | 6.0 s | **3.3 s** |
| M5 Max | 1.9 s | **1.2 s** | 1.8 s |

Seconds per 26 MP frame. Trail detection scores were the same for all three
(`evaluate_real.py` on `Trail/`). A model you pick yourself gets the same
treatment if `<name>_fp16.onnx` sits next to it (make one with
`python packaging/make_fp16.py <name>.onnx`) or if you pick an `_fp16` model
directly; otherwise it runs FP32 on the GPU. Windows keeps FP32: FP16 ran
slower there under DirectML.

Test aid: `SATMASKER_COREML_UNITS=gpu`, `ane` or `all` skips the speed test
and uses those compute units.

## Rebuilding after changes

Copy the updated project files over, then run step 5 again. To release a new
version, change `version` in `Rust/Cargo.toml` first; the app, `Info.plist`
and `.dmg` name all follow it.

## Optional: signing for other people's Macs

With an Apple Developer account ($99 a year) you can sign and notarize the app
so it opens anywhere without warnings. One-time setup, using an app-specific
password from appleid.apple.com:

```
xcrun notarytool store-credentials satmasker-notary --apple-id YOUR_APPLE_ID --team-id YOUR_TEAM_ID
```

Then build with your Developer ID certificate (listed by
`security find-identity -v -p codesigning`):

```
CODESIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" NOTARY_PROFILE=satmasker-notary bash packaging/build-mac.sh
```

The script signs with the hardened runtime, submits the `.dmg` to Apple,
waits for approval, and staples the result.
