#!/usr/bin/env python3
"""Turn an AI4Bharat Indic-TTS voice into a model OpenBot Studio can run by itself.

    pip install numpy onnx
    wget https://github.com/AI4Bharat/Indic-TTS/releases/download/v1-checkpoints-release/kn.zip
    python3 convert.py kn.zip            # writes openbot-voice-kn.tar.bz2

The published voices are FastPitch + HiFi-GAN checkpoints (MIT licence). This rebuilds the two
networks as one ONNX graph straight from the weights, so PyTorch is not needed, and gives it the
inputs sherpa-onnx expects of a character-based voice.
"""

import argparse
import io
import json
import math
import pickle
import tarfile
import zipfile
from pathlib import Path

import numpy as np
import onnx
from onnx import TensorProto as T
from onnx import helper as h
from onnx import numpy_helper

NAMES = {
    "as": "Assamese", "bn": "Bengali", "brx": "Bodo", "en": "English", "gu": "Gujarati", "hi": "Hindi", "kn": "Kannada",
    "ml": "Malayalam", "mni": "Manipuri", "mr": "Marathi", "or": "Odia", "pa": "Punjabi", "raj": "Rajasthani",
    "ta": "Tamil", "te": "Telugu",
}
NOTICE = """AI4Bharat Indic-TTS voice, converted for OpenBot Studio.

Original models: https://github.com/AI4Bharat/Indic-TTS
Paper: Towards Building Text-To-Speech Systems for the Next Billion Users, arXiv:2211.09536

MIT License

Copyright (c) 2023 AI4Bhārat

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
"""


# ---- Reading checkpoints without PyTorch ---------------------------------------------------------

DTYPES = {"FloatStorage": np.float32, "HalfStorage": np.float16, "DoubleStorage": np.float64, "LongStorage": np.int64,
          "IntStorage": np.int32, "BoolStorage": np.bool_, "ByteStorage": np.uint8}


class Stub:
    """Stands in for every class the weights do not need. Nothing from the file is ever executed."""

    def __init__(self, *_, **__): pass
    def __setstate__(self, _): pass
    def __call__(self, *_, **__): return Stub()


class State(dict):
    """An ordered dict that, unlike dict, lets the unpickler hang attributes on it."""


class Lazy:
    def __init__(self, storage, offset, size, stride):
        self.args = storage, offset, size, stride

    def load(self, archive, prefix):
        (kind, key), offset, size, stride = self.args
        flat = np.frombuffer(archive.read(f"{prefix}/data/{key}"), dtype=DTYPES[kind])[offset:]
        step = [s * flat.itemsize for s in stride]
        return np.lib.stride_tricks.as_strided(flat, size, step).copy()


class Reader(pickle.Unpickler):
    def find_class(self, module, name):
        if (module, name) == ("collections", "OrderedDict"):
            return State
        if (module, name) == ("torch._utils", "_rebuild_tensor_v2"):
            return lambda storage, offset, size, stride, *_: Lazy(storage, offset, size, stride)
        if (module, name) == ("torch._utils", "_rebuild_parameter"):
            return lambda data, *_: data
        if module == "torch" and name in DTYPES:
            return name
        return type(name, (Stub,), {})

    def persistent_load(self, pid):
        return pid[1], pid[2]  # storage type, key


def weights(data, wanted=""):
    archive = zipfile.ZipFile(io.BytesIO(data))
    pkl = next(n for n in archive.namelist() if n.endswith("/data.pkl"))
    state = Reader(io.BytesIO(archive.read(pkl))).load()["model"]
    prefix = pkl[: -len("/data.pkl")]
    return {k[len(wanted):]: v.load(archive, prefix) for k, v in state.items() if k.startswith(wanted) and isinstance(v, Lazy)}


# ---- Building the graph --------------------------------------------------------------------------

class Graph:
    def __init__(self):
        self.nodes, self.inits, self.n = [], {}, 0
        self.small, self.in_transformer = set(), False

    def const(self, value, dtype=np.float32):
        value = np.asarray(value, dtype=dtype)
        name = f"c{len(self.inits)}"
        self.inits[name] = value
        if self.in_transformer:
            self.small.add(name)
        return name

    def op(self, kind, *inputs, **attrs):
        self.n += 1
        out = f"t{self.n}"
        self.nodes.append(h.make_node(kind, [i if isinstance(i, str) else self.const(i) for i in inputs], [out], **attrs))
        return out

    def ints(self, *values):
        return self.const(values, np.int64)


def fft_layers(g, x, w, prefix, count):
    """FastPitch's transformer block on [1, time, channels]."""
    g.in_transformer = True
    for i in range(count):
        p = lambda name: w[f"{prefix}.{i}.{name}"]
        c = p("norm1.weight").shape[0]
        proj, bias = p("self_attn.in_proj_weight"), p("self_attn.in_proj_bias")
        q, k, v = (g.op("Add", g.op("MatMul", x, proj[j * c:(j + 1) * c].T), bias[j * c:(j + 1) * c]) for j in range(3))
        score = g.op("Softmax", g.op("Div", g.op("MatMul", q, g.op("Transpose", k, perm=[0, 2, 1])), math.sqrt(c)), axis=-1)
        a = g.op("Add", g.op("MatMul", g.op("MatMul", score, v), p("self_attn.out_proj.weight").T), p("self_attn.out_proj.bias"))
        # The original adds the attention output twice.
        x = g.op("LayerNormalization", g.op("Add", x, g.op("Add", a, a)), p("norm1.weight"), p("norm1.bias"), axis=-1, epsilon=1e-5)
        t = g.op("Transpose", x, perm=[0, 2, 1])
        t = g.op("Conv", t, p("conv1.weight"), p("conv1.bias"), pads=[1, 1])
        t = g.op("Conv", g.op("Relu", t), p("conv2.weight"), p("conv2.bias"), pads=[1, 1])
        x = g.op("Add", x, g.op("Transpose", t, perm=[0, 2, 1]))
        x = g.op("LayerNormalization", x, p("norm2.weight"), p("norm2.bias"), axis=-1, epsilon=1e-5)
    g.in_transformer = False
    return x


def predictor(g, x, w, prefix):
    """The duration and pitch predictors, on [1, channels, time]."""
    for i in (1, 2):
        x = g.op("Relu", g.op("Conv", x, w[f"{prefix}.conv_{i}.weight"], w[f"{prefix}.conv_{i}.bias"], pads=[1, 1]))
        axis = g.ints(1)
        mean = g.op("ReduceMean", x, axis, keepdims=1)
        d = g.op("Sub", x, mean)
        var = g.op("ReduceMean", g.op("Mul", d, d), axis, keepdims=1)
        x = g.op("Div", d, g.op("Sqrt", g.op("Add", var, 1e-4)))
        x = g.op("Add", g.op("Mul", x, w[f"{prefix}.norm_{i}.gamma"]), w[f"{prefix}.norm_{i}.beta"])
    return g.op("Conv", x, w[f"{prefix}.proj.weight"], w[f"{prefix}.proj.bias"])


def acoustic(g, w, args):
    x = g.op("Gather", w["emb.weight"], "input")
    x = fft_layers(g, x, w, "encoder.encoder.fft_layers", args["encoder_params"]["num_layers"])
    if "emb_g.weight" in w:
        x = g.op("Add", x, g.op("Unsqueeze", g.op("Gather", w["emb_g.weight"], "sid"), g.ints(1)))
    x = g.op("Transpose", x, perm=[0, 2, 1])

    scale = g.op("Slice", "scales", g.ints(1), g.ints(2))
    dur = g.op("Mul", g.op("Sub", g.op("Exp", predictor(g, x, w, "duration_predictor")), 1.0), scale)
    dur = g.op("Reshape", g.op("Round", g.op("Max", dur, 1.0)), g.ints(-1))

    pitch = predictor(g, x, w, "pitch_predictor")
    pad = w["pitch_emb.weight"].shape[-1] // 2
    x = g.op("Add", x, g.op("Conv", pitch, w["pitch_emb.weight"], w["pitch_emb.bias"], pads=[pad, pad]))

    # Repeat every character's frame for its duration: frame f belongs to the first character whose
    # running total exceeds f.
    ends = g.op("CumSum", dur, g.const(0, np.int64))
    total = g.op("Squeeze", g.op("Slice", ends, g.ints(-1), g.ints(2**31)), g.ints(0))
    frames = g.op("Range", g.const(0.0), total, g.const(1.0))
    past = g.op("GreaterOrEqual", g.op("Unsqueeze", frames, g.ints(1)), g.op("Unsqueeze", ends, g.ints(0)))
    index = g.op("ReduceSum", g.op("Cast", past, to=T.INT64), g.ints(1), keepdims=0)
    x = g.op("Transpose", g.op("Gather", x, index, axis=2), perm=[0, 2, 1])

    if "pos_encoder.pe" in w:
        c = w["emb.weight"].shape[1]
        pe = w["pos_encoder.pe"][0].T[None, :4000]  # [1, time, channels]; about 46 seconds
        pe = g.op("Cast", g.const(pe, np.float16), to=T.FLOAT)
        n = g.op("Shape", x, start=1, end=2)
        pe = g.op("Slice", pe, g.ints(0), n, g.ints(1))
        if "pos_encoder.scale" in w:
            pe = g.op("Mul", pe, w["pos_encoder.scale"])
        x = g.op("Add", g.op("Mul", x, math.sqrt(c)), pe)
    x = fft_layers(g, x, w, "decoder.decoder.transformer_block.fft_layers", args["decoder_params"]["num_layers"])
    post = "decoder.decoder.postnet"
    return g.op("Conv", g.op("Transpose", x, perm=[0, 2, 1]), w[f"{post}.weight"], w[f"{post}.bias"])


def vocoder(g, x, w, cfg):
    def weight(name):
        if f"{name}.weight" in w:
            return w[f"{name}.weight"]
        v, scale = w[f"{name}.weight_v"], w[f"{name}.weight_g"]
        return v * (scale / np.sqrt((v**2).sum(axis=tuple(range(1, v.ndim)), keepdims=True)))

    def conv(x, name, dilation=1):
        k = weight(name)
        pad = (k.shape[-1] - 1) * dilation // 2
        extra = [w[f"{name}.bias"]] if f"{name}.bias" in w else []
        return g.op("Conv", x, k, *extra, pads=[pad, pad], dilations=[dilation])

    pads = g.ints(0, 0, 5, 0, 0, 5)
    x = conv(g.op("Pad", x, pads, mode="edge"), "conv_pre")
    kernels, dilations = cfg["resblock_kernel_sizes"], cfg["resblock_dilation_sizes"]
    for i, (rate, k) in enumerate(zip(cfg["upsample_factors"], cfg["upsample_kernel_sizes"])):
        pad = (k - rate) // 2
        x = g.op("ConvTranspose", g.op("LeakyRelu", x, alpha=0.1), weight(f"ups.{i}"), w[f"ups.{i}.bias"], strides=[rate], pads=[pad, pad])
        parts = []
        for j, dil in enumerate(dilations):
            y = x
            for n, d in enumerate(dil):
                name = f"resblocks.{i * len(kernels) + j}"
                z = conv(g.op("LeakyRelu", y, alpha=0.1), f"{name}.convs1.{n}", d)
                y = g.op("Add", y, conv(g.op("LeakyRelu", z, alpha=0.1), f"{name}.convs2.{n}"))
            parts.append(y)
        x = g.op("Div", g.op("Sum", *parts), float(len(kernels)))
    return g.op("Tanh", conv(g.op("LeakyRelu", x, alpha=0.01), "conv_post"))


def symbols(cfg):
    c = cfg["characters"]
    # The order the models were trained with; a symbol listed twice uses its last place.
    vocab = [c["pad"], *c["punctuations"], *c["characters"], c["blank"]]
    return {s: i for i, s in enumerate(vocab)}, len(vocab)


def convert(source, out_dir):
    with zipfile.ZipFile(source) as z:
        lang = z.namelist()[0].split("/")[0]
        read = lambda name: z.read(f"{lang}/{name}")
        cfg, voc = json.loads(read("fastpitch/config.json")), json.loads(read("hifigan/config.json"))
        print(f"{NAMES.get(lang, lang)}: reading weights")
        fast = weights(read("fastpitch/best_model.pth"))
        hifi = weights(read("hifigan/best_model.pth"), "model_g.")
    table, size = symbols(cfg)
    assert size == cfg["model_args"]["num_chars"] == fast["emb.weight"].shape[0], "unexpected symbol table"
    assert cfg["model_args"]["encoder_params"]["num_heads"] == 1

    g = Graph()
    audio = vocoder(g, acoustic(g, fast, cfg["model_args"]), hifi, voc["generator_model_params"])
    g.nodes.append(h.make_node("Reshape", [audio, g.ints(1, -1)], ["output"]))
    speakers = fast["emb_g.weight"].shape[0] if "emb_g.weight" in fast else 1
    inputs = [
        h.make_tensor_value_info("input", T.INT64, [1, "characters"]),
        h.make_tensor_value_info("input_lengths", T.INT64, [1]),
        h.make_tensor_value_info("scales", T.FLOAT, [3]),
        h.make_tensor_value_info("sid", T.INT64, [1]),
    ]
    # Store the transformer's weights as 8-bit integers with a scale for every row, and the other large
    # ones as 16-bit floats. The runtime widens them once while loading, so the download is a third of
    # the size at the same speed and without an audible difference.
    tensors, widen = [], []
    for name, value in g.inits.items():
        if value.dtype != np.float32 or value.size <= 1000:
            tensors.append(numpy_helper.from_array(value, name))
        elif name in g.small and value.ndim > 1:
            scale = np.maximum(np.abs(value).max(axis=tuple(range(1, value.ndim)), keepdims=True), 1e-9) / 127
            tensors.append(numpy_helper.from_array(np.round(value / scale).astype(np.int8), name + "_8"))
            tensors.append(numpy_helper.from_array(scale.astype(np.float32), name + "_scale"))
            widen.append(h.make_node("Cast", [name + "_8"], [name + "_wide"], to=T.FLOAT))
            widen.append(h.make_node("Mul", [name + "_wide", name + "_scale"], [name]))
        else:
            tensors.append(numpy_helper.from_array(value.astype(np.float16), name + "_16"))
            widen.append(h.make_node("Cast", [name + "_16"], [name], to=T.FLOAT))
    graph = h.make_graph(widen + g.nodes, "indic-tts", inputs, [h.make_tensor_value_info("output", T.FLOAT, [1, "samples"])], tensors)
    model = h.make_model(graph, opset_imports=[h.make_opsetid("", 18)], ir_version=9)
    meta = {"model_type": "vits", "comment": "coqui", "frontend": "characters", "language": NAMES.get(lang, lang), "add_blank": 0,
            "use_eos_bos": 0, "blank_id": table["<BLNK>"], "bos_id": 0, "eos_id": 0, "pad_id": 0, "n_speakers": speakers,
            "sample_rate": cfg["audio"]["sample_rate"], "maintainer": "OpenBot Studio", "license": "MIT"}
    h.set_model_props(model, {k: str(v) for k, v in meta.items()})
    onnx.checker.check_model(model)

    name = f"openbot-voice-{lang}"
    folder = Path(out_dir) / name
    folder.mkdir(parents=True, exist_ok=True)
    onnx.save(model, folder / "model.onnx")
    lines = [f"{s} {i}" for s, i in table.items() if len(s) == 1]
    (folder / "tokens.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
    names = {"0": "Female", "1": "Male"} if speakers == 2 else {}
    info = {"kind": "tts", "engine": "vits", "language": lang, "name": f"AI4Bharat {NAMES.get(lang, lang)}", "speakers": names,
            "spellNumbers": True, "license": "MIT", "source": "https://github.com/AI4Bharat/Indic-TTS"}
    (folder / "openbot.json").write_text(json.dumps(info, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    (folder / "LICENSE").write_text(NOTICE, encoding="utf-8")
    pack = Path(out_dir) / f"{name}.tar.bz2"
    with tarfile.open(pack, "w:bz2") as t:
        t.add(folder, name)
    print(f"wrote {pack} ({pack.stat().st_size / 1e6:.0f} MB)")


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("zip", nargs="+", help="voice package from the Indic-TTS releases page")
    p.add_argument("-o", "--output", default=".", help="folder to write to")
    a = p.parse_args()
    for path in a.zip:
        convert(path, a.output)
