"""Make the FP16 copy of a model that the Mac app runs through CoreML.

On Apple Silicon the Neural Engine computes only in FP16, and the GPU is
also faster with it (M1 Pro 7.2 -> 6.0 s per frame, M5 Max 1.9 -> 1.2 s).
The app looks for <model>_fp16.onnx next to the model it is given and runs a
short speed test once to pick the GPU or the Neural Engine. The trail
detection scores were the same as with FP32 (evaluate_real.py on Trail/).
Windows keeps the FP32 model: there FP16 ran slower under DirectML.

The weights are rounded to FP16; the input and output stay FP32
(keep_io_types), so the app feeds and reads the model unchanged. Explicit
pads are added first (see add_explicit_pads.py), which CoreML's fast
MLProgram format needs.

    pip install onnx onnxconverter-common
    python make_fp16.py model.onnx [model_fp16.onnx]
"""
import os
import sys
import warnings

import onnx
from onnxconverter_common import float16

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from add_explicit_pads import add_explicit_pads  # noqa: E402


def main() -> None:
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    src = sys.argv[1]
    dst = sys.argv[2] if len(sys.argv) == 3 else os.path.splitext(src)[0] + "_fp16.onnx"
    model = onnx.load(src)
    add_explicit_pads(model)
    # A few weights are too small for FP16 and become +-1e-7 (the converter
    # warns about each one); that has no effect on the result.
    warnings.filterwarnings("ignore", message="the float32 number", category=UserWarning)
    model = float16.convert_float_to_float16(model, keep_io_types=True)
    onnx.checker.check_model(model)
    # Write-then-rename so an interrupted run never leaves a broken file.
    onnx.save(model, dst + ".tmp")
    os.replace(dst + ".tmp", dst)
    print(f"FP16 copy -> {dst}")


if __name__ == "__main__":
    main()
