# pattern: Imperative Shell
"""Generate channel-identifiable WAVs and compare a normal multichannel render.

Requires NumPy, SciPy and SoundFile. Native PCM takes scene speaker order.
OpenJOC preset renders use WAVE bed order, including the 9.1.6 CAF preset.
"""

import argparse
import json
from pathlib import Path

import numpy as np
import soundfile as sf
from scipy import signal


RATE = 48000
SLOT = 12288
GUARD = 1536
PROBE = SLOT - 2 * GUARD
LAYOUTS = {
    "5.1": "FL FR FC LFE SL SR",
    "7.1": "FL FR FC LFE SL SR BL BR",
    "5.1.2": "FL FR FC LFE SL SR TML TMR",
    "5.1.4": "FL FR FC LFE SL SR TFL TFR TBL TBR",
    "7.1.2": "FL FR FC LFE SL SR BL BR TML TMR",
    "7.1.4": "FL FR FC LFE SL SR BL BR TFL TFR TBL TBR",
    "7.1.6": "FL FR FC LFE SL SR BL BR TFL TFR TML TMR TBL TBR",
    "9.1.4": "FL FR FC LFE SL SR BL BR WL WR TFL TFR TBL TBR",
    "9.1.6": "FL FR FC LFE SL SR BL BR WL WR TFL TFR TML TMR TBL TBR",
}
CASES = ("channels", "antiphase", "silence", "short", "beq", "beq-safe", "last-impulse", "last-tone")


def channel_order(layout, explicit, render=False):
    channels = LAYOUTS[layout].split()
    if explicit:
        order = explicit.replace(",", " ").upper().split()
        if layout.startswith("5.") and "BL" in order and "BR" in order:
            channels = ["BL" if key == "SL" else "BR" if key == "SR" else key for key in channels]
        if len(order) != len(channels) or set(order) != set(channels):
            raise ValueError(f"expected one of each speaker in {channels}")
        return order
    if render and layout.endswith(".2"):
        raise ValueError("OpenJOC labels its .2 preset top-front but uses top-middle geometry; declare the intended --render-order")
    if render and "BL" in channels:
        channels[4:8] = ["BL", "BR", "SL", "SR"]
    return channels


def marker_order(order):
    """Keep each speaker's time slot fixed across physical input permutations."""
    return [key for key in LAYOUTS["9.1.6"].split() if key in order]


def marker(label):
    # The aperiodic chirp locates the shared delay. The impulse exposes transients
    # and the steady tone provides an independent phase observation.
    t = np.arange(6144) / RATE
    low, high, tone_hz = (19, 115, 53) if label == "LFE" else (60, 17000, 997)
    chirp = signal.chirp(t, low, t[-1], high, method="logarithmic")
    out = np.zeros(PROBE)
    out[:len(t)] = 0.18 * chirp * signal.windows.tukey(len(t), 0.12)
    out[6624] = 0.5
    t = np.arange(2048) / RATE
    out[-len(t):] = 0.18 * np.sin(2 * np.pi * tone_hz * t) * signal.windows.tukey(len(t), 0.1)
    return out


def make_pcm(case, order, short_samples, tail_role="FC", extra_silence=0):
    if case == "channels":
        out = np.zeros((len(order) * SLOT, len(order)))
        for i, label in enumerate(marker_order(order)):
            start = i * SLOT + GUARD
            out[start:start + PROBE, order.index(label)] = marker(label)
        return out
    if case == "short":
        out = np.zeros((short_samples, len(order)))
        out[0, order.index("FL")] = 0.5
        out[-1, order.index("FR")] = -0.375
        return out
    if case.startswith("last-"):
        out = np.zeros((short_samples + extra_silence, len(order)))
        if case == "last-impulse":
            out[short_samples - 1, order.index(tail_role)] = 0.45
        else:
            length = min(short_samples, 640 if tail_role == "LFE" else 320)
            hz = 63 if tail_role == "LFE" else 660
            tone = 0.32 * np.sin(2 * np.pi * hz * np.arange(length) / RATE) * np.hanning(length)
            out[short_samples - length:short_samples, order.index(tail_role)] = tone
        return out
    out = np.zeros((8 * SLOT, len(order)))
    if case == "antiphase":
        x = marker("FL")
        out[2 * SLOT:2 * SLOT + PROBE, order.index("FL")] = x
        out[2 * SLOT:2 * SLOT + PROBE, order.index("FR")] = -x
    elif case in ("beq", "beq-safe"):
        t = np.arange(len(out)) / RATE
        # A +12 dB low-frequency stem boost on floating point samples. The
        # unboosted bass and dry melody each fit comfortably under full scale.
        bass = 0.37 * 10 ** (12 / 20) * np.sin(2 * np.pi * 37 * t)
        melody = 0.17 * np.sin(2 * np.pi * signal.sawtooth(2 * np.pi * t * 2) + 2 * np.pi * 440 * t)
        ramp = signal.windows.tukey(len(t), 0.15)
        out[:, order.index("FL")] = ramp * (bass + melody)
        out[:, order.index("LFE")] = ramp * bass
        if case == "beq-safe":
            out *= 0.5
    return out


def energy(samples):
    return float(np.dot(samples, samples))


def ratio_db(numerator, denominator):
    if denominator <= 0:
        return None
    if numerator == 0:
        return "-inf"
    return float(10 * np.log10(numerator / denominator))


def segment(samples, start, length):
    """Use zeros outside the actual decoded programme so tails remain measurable."""
    out = np.zeros((length, samples.shape[1]))
    lo, hi = max(start, 0), min(start + length, len(samples))
    if hi > lo:
        out[lo - start:hi - start] = samples[lo:hi]
    return out


def locate(reference, decoded, order, output_order, case, max_lag):
    votes = np.zeros(2 * max_lag + 1)
    row_lags = {}
    target_lags = {}
    for i, label in enumerate(order):
        if case == "channels":
            start, count = marker_order(order).index(label) * SLOT + GUARD, PROBE
        else:
            start, count = 0, len(reference)
        cue = reference[start:start + count, i]
        if not np.any(cue):
            continue
        region = segment(decoded, start - max_lag, len(cue) + 2 * max_lag)
        correlations = np.array([
            np.abs(signal.correlate(ch, cue, "valid", method="fft")) for ch in region.T
        ])
        amplitude = np.max(correlations, axis=0)
        target = correlations[output_order.index(label)]
        if np.any(target):
            target_lags[label] = int(np.argmax(target) - max_lag)
        if amplitude.max() > 0:
            votes += amplitude / amplitude.max()
            row_lags[label] = int(np.argmax(amplitude) - max_lag)
    if not np.any(votes):
        return None, row_lags, target_lags
    return int(np.argmax(votes) - max_lag), row_lags, target_lags


def compare_channel(ref, actual):
    cue_energy = energy(ref)
    err = energy(actual - ref)
    relation = float(np.dot(actual, ref))
    combined = np.sqrt(energy(actual) * cue_energy)
    return {
        "input_rms": float(np.sqrt(np.mean(ref ** 2))),
        "output_rms": float(np.sqrt(np.mean(actual ** 2))),
        "input_peak": float(np.max(np.abs(ref))),
        "output_peak": float(np.max(np.abs(actual))),
        "signed_correlation": float(relation / combined) if combined else None,
        "linear_gain": relation / cue_energy if cue_energy else None,
        "error_rms": float(np.sqrt(err / len(ref))),
        "snr_db": "+inf" if err == 0 and cue_energy else ratio_db(cue_energy, err),
    }


def analyze_marker(ref, actual, label):
    bands = [(20, 50), (50, 115)] if label == "LFE" else [
        (80, 250), (250, 1000), (1000, 4000), (4000, 8000), (8000, 16000)
    ]
    # Measure energy only in the isolated swept-frequency part of the cue.
    spectrum = np.abs(np.fft.rfft(np.array([ref[:6144], actual[:6144]]), axis=1)) ** 2
    freq = np.fft.rfftfreq(6144, 1 / RATE)
    gains = {}
    for lo, hi in bands:
        input_energy, output_energy = spectrum[:, (freq >= lo) & (freq < hi)].sum(axis=1)
        gains[f"{lo}-{hi}"] = ratio_db(output_energy, input_energy)
    hz = 53 if label == "LFE" else 997
    phase_vector = np.exp(-2j * np.pi * hz * np.arange(2048) / RATE)
    src = np.dot(ref[-2048:], phase_vector)
    result = np.dot(actual[-2048:], phase_vector)
    phase = float(np.angle(result / src, deg=True)) if abs(src) and abs(result) else None
    return {"sweep_gain_db": gains, "tone_hz": hz, "tone_phase_error_degrees": phase}


def report_metrics(reference, decoded, source_order, output_order, case, max_lag):
    if case == "channels" and len(reference) != SLOT * len(source_order):
        raise ValueError("the channel-marker reference length differs from the generated programme")
    lag, row_lags, target_lags = locate(reference, decoded, source_order, output_order, case, max_lag)
    aligned = segment(decoded, lag or 0, len(reference))
    channels, routing_failures = {}, []
    for i, label in enumerate(source_order):
        j = output_order.index(label)
        ref, actual = reference[:, i], aligned[:, j]
        stats = compare_channel(ref, actual)
        if case == "channels":
            slot = marker_order(source_order).index(label)
            start = slot * SLOT + GUARD
            if not np.any(ref[start:start + PROBE]):
                raise ValueError(f"missing reference marker for {label}")
            # Attribute all outputs during this source's whole isolated slot.
            rendered = aligned[slot * SLOT:(slot + 1) * SLOT]
            powers = np.sum(rendered ** 2, axis=0)
            dominant = output_order[int(np.argmax(powers))] if np.any(powers) else None
            others = np.delete(powers, j)
            stats.update({
                "dominant_output": dominant, "marker_delay_samples": row_lags.get(label),
                "target_delay_samples": target_lags.get(label),
                "energy_by_output": dict(zip(output_order, powers.tolist())),
                "target_energy_fraction": float(powers[j] / powers.sum()) if powers.sum() else None,
                "max_crosstalk_db_relative_to_target": ratio_db(np.max(others), powers[j]),
            })
            if label in target_lags:
                cue = ref[start:start + PROBE]
                local = segment(decoded[:, [j]], start + target_lags[label], PROBE)[:, 0]
                local_stats = compare_channel(cue, local)
                gain = local_stats["linear_gain"]
                residual = energy(local - cue * gain)
                stats["local_signed_correlation"] = local_stats["signed_correlation"]
                stats["local_linear_gain"] = gain
                stats["local_gain_fitted_snr_db"] = ratio_db(energy(cue * gain), residual) if residual else "+inf"
            stats.update(analyze_marker(ref[start:start + PROBE], actual[start:start + PROBE], label))
            if dominant != label or powers[j] <= np.max(others):
                routing_failures.append(label)
        channels[label] = stats
    return {
        "sample_rate_hz": RATE, "source_order": source_order, "render_order": output_order,
        "source_samples": len(reference), "render_samples": len(decoded),
        "length_delta_samples": len(decoded) - len(reference),
        "global_delay_samples": lag, "lag_search_limit_samples": max_lag,
        "delay_at_search_boundary": lag is not None and abs(lag) == max_lag,
        "input_samples_above_full_scale": int(np.count_nonzero(np.abs(reference) > 1)),
        "render_samples_above_full_scale": int(np.count_nonzero(np.abs(decoded) > 1)),
        "render_peak": float(np.max(np.abs(decoded))),
        "channels": channels, "target_not_uniquely_dominant": routing_failures if case == "channels" else None,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    generate = commands.add_parser("generate")
    measure = commands.add_parser("measure")
    for cmd in [generate, measure]:
        cmd.add_argument("reference", type=Path)
        cmd.add_argument("--layout", required=True, choices=LAYOUTS)
        cmd.add_argument("--case", required=True, choices=CASES)
        cmd.add_argument("--source-order", help="comma-separated speaker tokens in input file order")
    generate.add_argument("--samples", "--short-samples", dest="short_samples", type=int, default=257,
                          help="active programme length for short and last-* cases")
    generate.add_argument("--tail-role", default="FC", help="speaker excited by last-* cases")
    generate.add_argument("--extra-silence", type=int, default=0,
                          help="append this many zero frames after the last-* input event")
    generate.add_argument("--format", choices=["PCM_16", "PCM_24", "PCM_32", "FLOAT"])
    measure.add_argument("render", type=Path)
    measure.add_argument("--render-layout", choices=LAYOUTS,
                         help="output preset, defaults to the source layout; may include extra speakers")
    measure.add_argument("--render-order", help="defaults to the OpenJOC preset speaker order")
    measure.add_argument("--max-delay", type=int, default=8192, help="symmetric search in samples")
    measure.add_argument("--report", type=Path, help="JSON file, defaults to stdout")
    measure.add_argument("--require-routing", action="store_true",
                         help="exit 1 if the target output is not uniquely loudest in every isolated slot")
    args = parser.parse_args()
    src_order = channel_order(args.layout, args.source_order)
    if args.command == "generate":
        if args.short_samples < 1 or args.extra_silence < 0 or args.tail_role not in src_order:
            parser.error("use a positive sample count, an included tail speaker and nonnegative extra silence")
        sample_format = args.format or ("FLOAT" if args.case == "beq" else "PCM_24")
        if args.case == "beq" and sample_format != "FLOAT":
            parser.error("the over-full-scale BEQ case requires FLOAT")
        pcm = make_pcm(args.case, src_order, args.short_samples, args.tail_role, args.extra_silence)
        sf.write(args.reference, pcm, RATE, subtype=sample_format, format="WAV")
        return
    if args.max_delay < 0 or (args.require_routing and args.case != "channels"):
        parser.error("use a nonnegative search limit and apply the routing check to channels")
    out_order = channel_order(args.render_layout or args.layout, args.render_order, render=True)
    if not set(src_order).issubset(out_order):
        parser.error("the render geometry must contain each measured source speaker")
    source, source_rate = sf.read(args.reference, always_2d=True)
    decoded, decoded_rate = sf.read(args.render, always_2d=True)
    for pcm, hz, roles in [(source, source_rate, src_order), (decoded, decoded_rate, out_order)]:
        if hz != RATE or pcm.shape[1] != len(roles) or len(pcm) == 0 or not np.all(np.isfinite(pcm)):
            parser.error(f"expected finite, nonempty {len(roles)}-channel {RATE} Hz audio")
    result = report_metrics(source, decoded, src_order, out_order, args.case, args.max_delay)
    output = json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False)
    if args.report:
        args.report.write_text(output + "\n", encoding="utf-8")
    else:
        print(output)
    if args.require_routing and result["target_not_uniquely_dominant"]:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
