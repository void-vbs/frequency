"""Makes frequency-voices-1.safetensors, the file with the AI voices.

    pip install torch numpy
    python build-voices.py <folder with the three checkpoints and LICENSE> <output>

The checkpoints are those of Beatrice 2, under the MIT licence, from
https://huggingface.co/fierce-cats/beatrice-trainer/tree/f34836de014b86956096878aecb8d3b17feaaa0b/assets/pretrained
They are PyTorch files, so they are checked against their hash and opened with
`weights_only`, which cannot run code.

Each voice is the average of six or more speakers of LibriTTS-R (CC BY 4.0),
chosen by how high their resonances are. None of them belongs to a person.
"""

import gzip
import hashlib
import io
import json
import struct
import sys
from pathlib import Path

import torch

CHECKPOINTS = {
    "122_checkpoint_03000000.pt": "46e2d609825ace2158c83672cfc9cc1dcb3c2b7c8d294ee911fcb6840a592bae",
    "104_3_checkpoint_00300000.pt": "174e5411009e0e4f6ee8a8c97c4cd2f646791eae1b9aa2b425acb797e0353ef4",
    "151_checkpoint_libritts_r_200_02750000.pt.gz": "14ecdb01e51cf22b80664973daa3dedeeb0bada48bbf5262e58950c818cdcb1a",
}
VOICES = {
    "ai_girl": [165, 42, 43, 184, 196, 122, 110, 98, 191, 167, 0, 125],
    "ai_anime": [110, 98, 191, 167, 0, 125],
    "ai_boy": [108, 180, 41, 4, 51, 114, 152, 73, 32, 78, 154, 141],
    "ai_narrator": [74, 171, 135, 189, 60, 81, 71, 22, 24, 198, 116, 79],
}

def read(folder, name):
    data = (folder / name).read_bytes()
    if hashlib.sha256(data).hexdigest() != CHECKPOINTS[name]:
        sys.exit(f"{name} is not the expected file")
    if name.endswith(".gz"):
        data = gzip.decompress(data)
    return torch.load(io.BytesIO(data), map_location="cpu", weights_only=True)


class Source:
    """The weights of one network, by name."""

    def __init__(self, weights, prefix=""):
        self.weights, self.prefix = weights, prefix

    def __getitem__(self, name):
        return self.weights[self.prefix + name].float()

    def __contains__(self, name):
        return self.prefix + name in self.weights

    def inside(self, name):
        return Source(self.weights, f"{self.prefix}{name}.")


OUT = {}


def weight(layer):
    if "weight_v" in layer:  # weight normalisation
        v = layer["weight_v"]
        return v * (layer["weight_g"] / v.flatten(1).norm(dim=1).view(-1, *[1] * (v.dim() - 1)))
    w = layer["weight"]
    if "gain" in layer:  # weight standardisation
        axes = list(range(1, w.dim()))
        variance, mean = torch.var_mean(w, axes, keepdim=True)
        return layer["gain"] * (w[0].numel() * variance + 1e-8).rsqrt() * (w - mean)
    return w


def linear(name, layer, scale=1.0):
    w = weight(layer) * scale
    if w.dim() == 3:  # a convolution, by rows of time and then channel
        w = w.transpose(1, 2).reshape(w.size(0), -1)
    OUT[f"{name}.w"] = w
    if "bias" in layer:
        OUT[f"{name}.b"] = layer["bias"] * scale


def norm(name, layer):
    OUT[f"{name}.g"], OUT[f"{name}.b"] = layer["weight"], layer["bias"]


def stack(name, net, attention=None):
    normed = "norm.weight" in net
    linear(f"{name}.embed", net.inside("embed"))
    if normed:
        norm(f"{name}.norm", net.inside("norm"))
        norm(f"{name}.out_norm", net.inside("final_layer_norm"))
    i = 0
    while f"convnext.{i}.dwconv.weight" in net:
        block, out = net.inside(f"convnext.{i}"), f"{name}.{i}"
        scaled = "pre_scale" in block
        before = block["pre_scale"] if scaled else 1.0
        after = block["post_scale"] * block["post_scale_weight"] if scaled else torch.tensor(1.0)
        OUT[f"{out}.dw.w"] = (weight(block.inside("dwconv"))[:, 0] * before).T.reshape(-1)
        OUT[f"{out}.dw.b"] = block["dwconv.bias"]
        if normed:
            norm(f"{out}.norm", block.inside("norm"))
            after = after * block["gamma"]
        linear(f"{out}.up", block.inside("pwconv1"))
        down = block.inside("pwconv2")
        OUT[f"{out}.down.w"] = weight(down) * after.view(-1, 1)
        OUT[f"{out}.down.b"] = down["bias"] * after
        if attention:
            norm(f"{out}.att_norm", block.inside("attn_norm"))
            mha = block.inside("mha")
        if attention == "self":
            OUT[f"{out}.qkv.w"], OUT[f"{out}.qkv.b"] = mha["in_proj_weight"], mha["in_proj_bias"]
            linear(f"{out}.att_out", mha.inside("out_proj"))
        elif attention == "cross":
            for ours, theirs in (("q", "q_projection"), ("kv", "kv_projection"), ("att_out", "out_projection")):
                linear(f"{out}.{ours}", mha.inside(theirs))
        i += 1


def main(folder, output):
    phone = Source(read(folder, "122_checkpoint_03000000.pt")["phone_extractor"])
    pitch = Source(read(folder, "104_3_checkpoint_00300000.pt")["pitch_estimator"])
    voice = Source(read(folder, "151_checkpoint_libritts_r_200_02750000.pt.gz")["net_g"])

    for i in range(6):
        linear(f"phone.conv{i}", phone.inside(f"feature_extractor.conv{i}"))
    norm("phone.in_norm", phone.inside("feature_projection.norm"))
    stack("phone", phone.inside("backbone"), "self")
    linear("phone.head", phone.inside("head"))

    for kind in ("instfreq", "corr"):
        for i in (0, 1):
            linear(f"pitch.{kind}{i}", pitch.inside(f"{kind}_embed_{i}"))
    stack("pitch", pitch.inside("backbone"))
    linear("pitch.head", pitch.inside("head"))

    vocoder = voice.inside("vocoder")
    stack("pre", vocoder.inside("prenet"), "cross")
    for ours, theirs, scale in (
        ("ir", "ir_generator", "ir_scale"),
        ("ap", "aperiodicity_generator", "aperiodicity_scale"),
        ("pf", "post_filter_generator", "post_filter_scale"),
    ):
        stack(ours, vocoder.inside(theirs))
        linear(f"{ours}.post", vocoder.inside(f"{theirs}_post"), float(vocoder[scale]))
    OUT["ir.window"] = vocoder["ir_window"]

    linear("embed.phone", voice.inside("embed_phone"))
    linear("embed.features", voice.inside("embed_pitch_features"))
    OUT["embed.pitch"] = voice["embed_quantized_pitch.weight"]
    OUT["embed.formant"] = voice["embed_formant_shift.weight"]
    speakers = voice["embed_speaker.weight"]
    traits = voice["key_value_speaker_embedding.weight"].view(len(speakers), 384, 128)
    for name, chosen in VOICES.items():
        OUT[f"voice.{name}.speaker"] = speakers[chosen].mean(0)
        OUT[f"voice.{name}.kv"] = traits[chosen].mean(0)

    header = {
        "__metadata__": {
            "format": "frequency-voices-1",
            "source": "https://huggingface.co/fierce-cats/beatrice-trainer f34836de014b86956096878aecb8d3b17feaaa0b",
            "license": (folder / "LICENSE").read_text(encoding="utf-8"),
            "credits": "Beatrice 2 (MIT), by Project Beatrice and contributors. Voices averaged from speakers of "
            "LibriTTS-R (CC BY 4.0), by Google. Weights merged and in half precision for Frequency.",
        }
    }
    data = bytearray()
    for name, tensor in OUT.items():
        kind = "F16" if tensor.dim() == 2 else "F32"
        array = tensor.detach().contiguous().numpy().astype("<f2" if kind == "F16" else "<f4")
        end = len(data) + array.nbytes
        header[name] = {"dtype": kind, "shape": list(array.shape), "data_offsets": [len(data), end]}
        data += array.tobytes()
    text = json.dumps(header, separators=(",", ":")).encode()
    text += b" " * (-len(text) % 8)
    result = struct.pack("<Q", len(text)) + text + data
    output.write_bytes(result)
    print(output, len(result), hashlib.sha256(result).hexdigest())


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
