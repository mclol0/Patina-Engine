"""Run one actual profiled desktop game and verify its completed frame capture."""
import argparse
import json
import os
from pathlib import Path
import queue
import subprocess
import threading
import time


def run(binary, output):
    messages = queue.Queue()
    env = dict(os.environ, RUST_LOG="info,wgpu_core=warn,wgpu_hal=warn,naga=warn")
    process = subprocess.Popen([str(binary.resolve())], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               text=True, errors="replace", env=env)
    def collect():
        for line in process.stdout:
            messages.put(line)
        messages.put(None)
    thread = threading.Thread(target=collect, daemon=True)
    thread.start()
    recent = []
    try:
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            try:
                line = messages.get(timeout=1)
            except queue.Empty:
                continue
            if line is None:
                break
            recent = (recent + [line])[-12:]
            if "PATINA_FRAME_BUDGET " not in line:
                continue
            receipt = json.loads(line.split("PATINA_FRAME_BUDGET ", 1)[1])
            output.mkdir(parents=True, exist_ok=True)
            (output / (binary.name + "-desktop.json")).write_text(json.dumps(receipt, indent=2) + "\n")
            if receipt["scene"] != binary.name or receipt["cpu"]["profile"] != "desktop" or not receipt["frame"]["draw_calls"]:
                raise ValueError(f"missing scene or renderer in {binary.name} capture")
            if receipt["gpu_timestamp_available"] and not receipt["gpu_frame_ns"]:
                raise ValueError("GPU timestamp query was granted but no measurement completed")
            gpu = receipt["gpu_window"]
            if gpu and gpu["p95_us"] > gpu["limit_us"]:
                raise ValueError(f"{binary.name} GPU frame p95: {gpu}")
            if receipt["cpu"]["breaches"]:
                raise ValueError(f'{binary.name}: {receipt["cpu"]["breaches"]}')
            print(binary.name, receipt["adapter"], receipt["cpu"]["frame"], flush=True)
            return
        raise ValueError("No completed desktop budget report. " + "".join(recent))
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        thread.join(timeout=2)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    run(args.binary, args.output)
