#!/usr/bin/env python3
"""Writes src/weights.bin from Google's Selfie Segmenter (landscape), which 1.x has too.

usage: convert.py <selfie_segmenter_landscape.tflite>

The numbers stay as they are, 16-bit floats. Only their order changes, to the one in which
src/net.rs reads them: layer after layer, and in each the weights of eight outputs side by
side for every input, and then what is added. It needs nothing but Python.
"""

import hashlib
import struct
import sys
from pathlib import Path

ORIGINAL = "490e9ea734313e0de10fa0cd9e3c6133e36ea4db2b7a49bde9ef019f72796b8e"
CONV, DEPTHWISE, DEQUANTIZE, CUSTOM = 3, 4, 6, 32


class Table:
    """A table of a FlatBuffers file: each field by its number in the schema of TensorFlow Lite."""

    def __init__(self, data, at):
        self.data, self.at = data, at
        self.fields = at - self.number("<i", at)

    def number(self, form, at):
        return struct.unpack_from(form, self.data, at)[0]

    def field(self, index):
        if 4 + 2 * index >= self.number("<H", self.fields):
            return 0
        offset = self.number("<H", self.fields + 4 + 2 * index)
        return self.at + offset if offset else 0

    def small(self, index):
        at = self.field(index)
        return self.number("<b", at) if at else 0

    def whole(self, index):
        at = self.field(index)
        return self.number("<i", at) if at else 0

    def list(self, index):
        at = self.field(index)
        if not at:
            return 0, 0
        at += self.number("<I", at)
        return at + 4, self.number("<I", at)

    def numbers(self, index):
        at, count = self.list(index)
        return struct.unpack_from(f"<{count}i", self.data, at)

    def tables(self, index):
        at, count = self.list(index)
        return [Table(self.data, at + 4 * k + self.number("<I", at + 4 * k)) for k in range(count)]

    def bytes(self, index):
        at, count = self.list(index)
        return self.data[at:at + count]


def layers(data):
    """The weights and what is added, with their shapes, in the order of the network."""
    model = Table(data, struct.unpack_from("<I", data)[0])
    kinds = [max(code.small(0), code.whole(3)) for code in model.tables(1)]
    graph = model.tables(2)[0]
    tensors, buffers = graph.tables(0), model.tables(4)
    # Each is stored in 16 bits, and a step of the network makes 32 of them.
    stored = {}
    for step in graph.tables(3):
        if kinds[step.whole(0)] == DEQUANTIZE:
            stored[step.numbers(2)[0]] = step.numbers(1)[0]

    def read(index):
        tensor = tensors[stored[index]]
        raw = buffers[tensor.whole(2)].bytes(0)
        return tensor.numbers(0), struct.unpack(f"<{len(raw) // 2}H", raw)

    for step in graph.tables(3):
        kind = kinds[step.whole(0)]
        if kind in (CONV, DEPTHWISE, CUSTOM):
            _, weights, added = step.numbers(1)
            yield kind, *read(weights), read(added)[1]


def arranged(kind, shape, weights, added):
    if kind == DEPTHWISE:
        # One input for each output, so they lie as they are needed already.
        return [*weights, *added]
    if kind == CUSTOM:
        # The last step makes four pixels out of one: four outputs, and four that stay 0.
        (_, height, width, inputs), outputs = shape, 8
        weights = [*weights, *[0] * (height * width * inputs)]
        added = [*added * 4, *[0] * 4]
    else:
        outputs, height, width, depth = shape
        inputs = height * width * depth
    assert outputs % 8 == 0 and len(weights) == outputs * inputs and len(added) == outputs
    side = [
        weights[(first + lane) * inputs + one]
        for first in range(0, outputs, 8)
        for one in range(inputs)
        for lane in range(8)
    ]
    return [*side, *added]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    data = Path(sys.argv[1]).read_bytes()
    if hashlib.sha256(data).hexdigest() != ORIGINAL:
        sys.exit("This is another version of the model. Compare its layers with src/net.rs first.")
    numbers = [number for layer in layers(data) for number in arranged(*layer)]
    out = Path(__file__).resolve().parent.parent / "src/weights.bin"
    out.write_bytes(struct.pack(f"<{len(numbers)}H", *numbers))
    print(f"{out.name}: {len(numbers)} numbers")


if __name__ == "__main__":
    main()
