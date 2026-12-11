"""Measure the Release benchmark_pcm_session example in fresh processes (requires psutil)."""

import argparse
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import sys
import time

import psutil


def child_cpu_seconds(process, sampled):
    if sys.platform != "win32":
        return sampled, "last psutil sample"
    import ctypes
    from ctypes.wintypes import FILETIME

    clocks = [FILETIME() for _ in range(4)]
    success = ctypes.windll.kernel32.GetProcessTimes(
        ctypes.c_void_p(int(process._handle)), *(ctypes.byref(clock) for clock in clocks)
    )
    if not success:
        return sampled, "last psutil sample"
    ticks = sum((clock.dwHighDateTime << 32) + clock.dwLowDateTime for clock in clocks[2:])
    return ticks / 10_000_000, "GetProcessTimes kernel + user"


def measure(executable, arguments, background_limit):
    idle_load = psutil.cpu_percent(interval=3)
    if background_limit is not None and idle_load > background_limit:
        print(f"Waiting for background CPU below {background_limit:g}% (sample {idle_load:g}%)", flush=True)
        while idle_load > background_limit:
            idle_load = psutil.cpu_percent(interval=3)
    started = time.perf_counter()
    with subprocess.Popen(
        [str(executable), *map(str, arguments)], stdout=subprocess.PIPE, stderr=subprocess.PIPE
    ) as child:
        process = psutil.Process(child.pid)
        cpu_seconds = 0.0
        peak = 0
        rss_by_second = []
        host_load = []
        psutil.cpu_percent()
        while child.poll() is None:
            try:
                with process.oneshot():
                    memory = process.memory_info()
                    cpu = process.cpu_times()
                cpu_seconds = cpu.user + cpu.system
                peak = max(peak, getattr(memory, "peak_wset", memory.rss))
                elapsed = time.perf_counter() - started
                if len(rss_by_second) <= int(elapsed):
                    rss_by_second.append(round(memory.rss / 1048576, 2))
                    if len(rss_by_second) > 1:
                        host_load.append(psutil.cpu_percent())
            except psutil.NoSuchProcess:
                break
            time.sleep(0.05)
        stdout, stderr = child.communicate()
        wall = time.perf_counter() - started
        cpu_seconds, cpu_method = child_cpu_seconds(child, cpu_seconds)
    if child.returncode:
        raise RuntimeError(stderr.decode(errors="replace") or f"exit {child.returncode}")
    row = json.loads(stdout)
    row.update(
        child_wall_seconds=wall,
        child_cpu_seconds=cpu_seconds,
        cpu_method=cpu_method,
        host_cpu_percent_before=idle_load,
        mean_logical_cores=cpu_seconds / wall,
        peak_working_set_mib=round(peak / 1048576, 2),
        working_set_mib_by_second=rss_by_second,
        mean_host_cpu_percent=round(sum(host_load) / len(host_load), 1) if host_load else None,
    )
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--seconds", type=int, default=32)
    parser.add_argument("--stress-seconds", type=int, default=300)
    parser.add_argument("--profiles", nargs="+", choices=("idx3", "idx4"), default=("idx3", "idx4"))
    parser.add_argument("--layouts", nargs="+", choices=("7.1.4", "9.1.6"), default=("7.1.4", "9.1.6"))
    parser.add_argument("--background-cpu-limit", type=float, help="Wait for a three-second host CPU sample at or below this percentage before each case.")
    args = parser.parse_args()
    if args.seconds <= 0 or args.stress_seconds < 0 or args.output.exists():
        parser.error("provide a fresh result path and positive matrix duration")
    if args.background_cpu_limit is not None and not 0 < args.background_cpu_limit <= 100:
        parser.error("--background-cpu-limit must be in (0, 100]")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.executable.open("rb") as source:
        exe_hash = hashlib.file_digest(source, "sha256").hexdigest()
    report = {
        "system": platform.platform(),
        "processor": platform.processor(),
        "physical_cores": psutil.cpu_count(logical=False),
        "logical_cores": psutil.cpu_count(),
        "memory_gib": round(psutil.virtual_memory().total / 2**30, 2),
        "executable_sha256": exe_hash,
        "records": [],
    }
    cases = []
    for layout in args.layouts:
        for profile in args.profiles:
            for size, storage, polling in ((1536, "interleaved", "eager"), (257, "planar", "pressure")):
                cases.append((layout, profile, args.seconds * 48000 + 17, size, storage, polling))
    if args.stress_seconds:
        cases.append((args.layouts[-1], args.profiles[-1], args.stress_seconds * 48000 + 17, 1536, "interleaved", "eager"))
    reference = {}
    for case in cases:
        print(" ".join(map(str, case)), flush=True)
        try:
            row = measure(args.executable, case, args.background_cpu_limit)
        except RuntimeError as error:
            row = {"layout": case[0], "profile": case[1], "frames": case[2], "chunk_frames": case[3],
                   "storage": case[4], "polling": case[5], "error": str(error)}
        key = case[:3]
        if "sha256" in row:
            row["matches_previous_input"] = (reference[key] == row["sha256"]) if key in reference else None
            reference[key] = row["sha256"]
        report["records"].append(row)
        pending = args.output.with_suffix(".partial")
        pending.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        pending.replace(args.output)
        if "error" in row:
            print(row["error"], flush=True)
            continue
        if row["matches_previous_input"] is False:
            raise RuntimeError("identical PCM with a different host chunk schedule produced different AUs")
        print(f'{row["aus"]} AUs, {row["realtime_multiple"]:.2f}x, {row["peak_working_set_mib"]:.1f} MiB', flush=True)
    return int(any("error" in row for row in report["records"]))


if __name__ == "__main__":
    sys.exit(main())
