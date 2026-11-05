"""Add explicit zero `pads` to Conv / MaxPool nodes that have none.

CoreML's MLProgram format (used on macOS, about 4x faster than the older
NeuralNetwork format on Apple Silicon) rejects a Conv or MaxPool without a
`pads` attribute ("Required param 'pad' is missing"). ONNX treats a missing
`pads` as all zeros, so writing the zeros out changes nothing in the math:
the patched model gives the same output on every runtime (CPU, DirectML,
CoreML).

    pip install onnx
    python add_explicit_pads.py model.onnx [patched.onnx]

With one argument the model is patched in place. Nodes that already have
`pads` or use `auto_pad` are left alone, so running it twice is harmless.
"""
import sys

import onnx
from onnx import helper


def add_explicit_pads(model) -> list:
    """Patch `model` (an onnx.ModelProto) in place; return the node names."""
    patched = []
    for node in model.graph.node:
        if node.op_type not in ("Conv", "MaxPool"):
            continue
        names = {a.name for a in node.attribute}
        if "pads" in names or "auto_pad" in names:
            continue
        kernel = next(a for a in node.attribute if a.name == "kernel_shape")
        node.attribute.append(helper.make_attribute("pads", [0] * (2 * len(kernel.ints))))
        patched.append(node.name)
    return patched


def main() -> None:
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    src = sys.argv[1]
    dst = sys.argv[2] if len(sys.argv) == 3 else src
    model = onnx.load(src)
    patched = add_explicit_pads(model)
    onnx.checker.check_model(model)
    onnx.save(model, dst)
    print(f"{len(patched)} node(s) given explicit pads -> {dst}")
    for name in patched:
        print("  " + name)


if __name__ == "__main__":
    main()
