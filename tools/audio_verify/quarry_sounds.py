"""Synthesize the original mono stems and footsteps in the Echo Quarry project."""
from math import sin, exp, tau
from pathlib import Path
from random import Random
import struct
import wave

ROOT = Path(__file__).resolve().parents[2] / "testdata" / "quarry" / "audio"
RATE = 16000

def write(name, seconds, synth):
    with wave.open(str(ROOT / (name + ".wav")), "wb") as out:
        out.setparams((1, 2, RATE, 0, "NONE", ""))
        rng = Random(47)
        samples = (int(max(-1, min(1, synth(i / RATE, rng))) * 32767)
                   for i in range(round(RATE * seconds)))
        out.writeframes(b"".join(struct.pack("<h", v) for v in samples))

def mallet(t, _):
    age = t % 0.25
    note = (220, 330, 392, 294, 247, 330, 294, 262)[int(t * 4) % 8]
    return 0.24 * exp(-17 * age) * (sin(tau * note * age) + 0.23 * sin(tau * note * 3 * age))

def pulse(t, _):
    age = t % 0.5
    return 0.22 * exp(-9 * age) * sin(tau * (82 if t < 1 else 98) * age)

def drums(t, rng):
    age = t % 0.25
    return 0.3 * exp(-28 * age) * sin(tau * (58 * age + 0.7 * (1-exp(-32 * age)))) + 0.12 * exp(-65 * age) * rng.uniform(-1, 1)

if __name__ == "__main__":
    for name, synth in (("mallets", mallet), ("pulse", pulse), ("drums", drums)):
        write(name, 2, synth)
    write("gravel", 0.16, lambda t, rng: 0.42 * exp(-32*t) * rng.uniform(-1, 1))
    write("wood", 0.18, lambda t, _: 0.45 * exp(-30*t) * (sin(tau*160*t) + 0.3*sin(tau*510*t)))
    write("beacon", 1.4, lambda t, _: 0.28 * exp(-1.7*t) * (sin(tau*440*t) + 0.4*sin(tau*1320*t)))
