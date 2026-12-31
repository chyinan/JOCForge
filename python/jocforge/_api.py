"""Imperative shell. All bitstream and signal processing stays in JOCForge."""
import os
import subprocess
import sys
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from threading import Lock
from weakref import finalize

from cffi import FFI
import numpy as np

_DIR = Path(__file__).resolve().parent / "_vendor"
_F = FFI()
_F.cdef((_DIR / "pcm.cdef").read_text())
_LIB = _F.dlopen(str(_DIR / (
    "jocforge_capi.dll" if os.name == "nt" else
    "libjocforge_capi.dylib" if sys.platform == "darwin" else "libjocforge_capi.so"
)))
_CLI = _DIR / ("jocforge.exe" if os.name == "nt" else "jocforge")
# This is a pointer extent check, not just an input usability check. Never infer a layout.
_COUNTS = {"5.1": 6, "7.1": 8, "5.1.2": 8, "5.1.4": 10, "7.1.2": 10, "7.1.4": 12,
           "7.1.6": 14, "9.1.4": 14, "9.1.6": 16}


class EncoderError(RuntimeError):
    """Failure reported by the native encoder."""


@dataclass(frozen=True)
class AccessUnit:
    data: bytes
    pts_samples: int
    epoch: int
    valid_samples: int
    skip_samples: int


def _cstring(value):
    if not isinstance(value, str) or "\0" in value:
        raise ValueError("expected a string without NUL characters")
    return _F.new("char[]", value.encode("utf-8"))


class Encoder:
    """One 48 kHz frame-major PCM session. Use as a context manager and call finish()."""
    def __init__(self, layout, *, dialnorm, sample_rate=48000, channel_order=None,
                 joc_layout=3, bitrate_kbps=1024, line_drc="none", rf_drc="none"):
        if layout not in _COUNTS:
            raise ValueError(f"unsupported input layout: {layout!r}")
        self._channels = _COUNTS[layout]
        order = None
        if channel_order is not None:
            if isinstance(channel_order, str):
                raise TypeError("channel_order must be a sequence of individual roles")
            roles = tuple(channel_order)
            if len(roles) != self._channels or any(not isinstance(r, str) or "," in r for r in roles):
                raise ValueError("channel_order must contain one role per input channel")
            order = ",".join(roles)
        self._lock = Lock()
        self._finished = False
        # Keep all pointees alive across the native call; configuration strings are borrowed.
        strings = [_cstring(layout), _F.NULL if order is None else _cstring(order),
                   _cstring(line_drc), _cstring(rf_drc)]
        config = _F.new("JocforgePcmConfig *", [*strings, sample_rate, bitrate_kbps, joc_layout, dialnorm])
        out = _F.new("JocforgePcmEncoder **")
        err = _F.new("JocforgePcmError *")
        if _LIB.jocforge_pcm_open(config, out, err) != _LIB.JOCFORGE_PCM_OK:
            raise EncoderError(_F.string(err.message).decode("utf-8", "replace"))
        self._handle = out[0]
        self._destroy = finalize(self, _LIB.jocforge_pcm_destroy, self._handle)

    def __copy__(self):
        raise TypeError("encoder sessions cannot be copied")

    def __deepcopy__(self, memo):
        raise TypeError("encoder sessions cannot be copied")

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def close(self):
        """Destroy the handle; does not implicitly finish or emit pending AUs."""
        with self._lock:
            self._destroy()

    def _call(self, fn, *args):
        if not self._destroy.alive:
            raise EncoderError("encoder is closed")
        err = _F.new("JocforgePcmError *")
        code = fn(self._handle, *args, err)
        if code < 0:
            self._destroy()
            raise EncoderError(_F.string(err.message).decode("utf-8", "replace"))
        return code

    def _drain(self, expected):
        out = _F.new("JocforgePcmAu *")
        units = []
        while True:
            status = self._call(_LIB.jocforge_pcm_pull, out)
            if status == expected:
                return units
            if status != _LIB.JOCFORGE_PCM_OK:
                raise EncoderError(f"unexpected pull status {status}")
            units.append(AccessUnit(bytes(_F.buffer(out.data, out.size)), out.pts_samples,
                                    out.epoch, out.valid_samples, out.skip_samples))

    def push(self, pcm):
        """Submit one NumPy float32 block with shape (frames, channels); return owned AUs."""
        with self._lock:
            if not self._destroy.alive:
                raise EncoderError("encoder is closed")
            if self._finished:
                raise EncoderError("PCM input already ended")
            if not isinstance(pcm, np.ndarray) or pcm.dtype != np.dtype(np.float32):
                raise TypeError("expected a native-endian NumPy float32 array")
            # Private snapshot supports strided arrays and keeps the native borrow isolated.
            block = np.array(pcm, dtype=np.float32, order="C", copy=True, subok=False)
            if block.ndim != 2 or block.shape[1] != self._channels:
                raise ValueError(f"expected shape (frames, {self._channels})")
            data = _F.from_buffer("float[]", block)
            consumed = _F.new("size_t *")
            pos, units = 0, []
            while pos < len(block):
                status = self._call(_LIB.jocforge_pcm_push_interleaved, data + pos * self._channels,
                                    len(block) - pos, consumed)
                if status not in (_LIB.JOCFORGE_PCM_OK, _LIB.JOCFORGE_PCM_BACKPRESSURE):
                    raise EncoderError(f"unexpected push status {status}")
                pulled = self._drain(_LIB.JOCFORGE_PCM_NEED_INPUT)
                if not (0 <= consumed[0] <= len(block) - pos) or not (consumed[0] or pulled):
                    raise EncoderError("encoder made no progress")
                units.extend(pulled)
                pos += consumed[0]
            return units

    def finish(self):
        """Signal EOF once and return all AUs, including codec delay and the short tail."""
        with self._lock:
            self._call(_LIB.jocforge_pcm_finish)
            self._finished = True
            return self._drain(_LIB.JOCFORGE_PCM_FINISHED)

    def latency(self):
        """Sample/frame counters for the current session. Unobserved timings are None."""
        with self._lock:
            out = _F.new("JocforgePcmLatency *")
            self._call(_LIB.jocforge_pcm_latency, out)
            result = {k: getattr(out, k) for k in (
                "codec_delay_samples", "callback_lookahead_samples", "first_live_au_input_frames",
                "steady_programme_lookahead_samples", "accepted_frames", "delivered_aus")}
            for key, available in (("first_au_produced_at_frames", out.has_produced),
                                   ("first_au_pulled_at_frames", out.has_pulled),
                                   ("last_live_lookahead_frames", out.has_live_lookahead)):
                result[key] = getattr(out, key) if available else None
            result["first_au_produced_after_finish"] = bool(out.first_au_produced_after_finish) if out.has_produced else None
            return result


def encode_pcm(pcm, *, layout, dialnorm, **settings):
    """Encode one in-memory array and return EC-3 bytes. For long programmes use Encoder."""
    with Encoder(layout, dialnorm=dialnorm, **settings) as encoder:
        return b"".join(au.data for au in encoder.push(pcm) + encoder.finish())


def _layout_flag(layout: int | str | None) -> str | None:
    if type(layout) is int:
        if not 0 <= layout <= 4:
            raise ValueError("numeric joc_layout must be in 0..4")
        return f"idx{layout}"
    if layout is None or isinstance(layout, str):
        return layout
    raise TypeError("joc_layout must be a numeric index, CLI layout name, or None")


def _file_options(values, switches=()):
    """Only emit explicitly supplied settings; let the native CLI validate its contract."""
    args = []
    for name, value in values:
        if value is not None:
            if type(value) not in (str, int):
                raise TypeError(f"{name} must be a string, integer or None")
            # An equals sign keeps a value starting with '-' from becoming a second flag.
            args.append(f"--{name}={value}")
    for name, enabled in switches:
        if type(enabled) is not bool:
            raise TypeError(f"{name} must be a bool")
        if enabled:
            args.append(f"--{name}")
    return args


def encode_adm(
    source: str | os.PathLike[str] | None = None,
    destination: str | os.PathLike[str] | None = None,
    *,
    joc_layout: int | str | None = None,
    bitrate_kbps: int | None = None,
    total_rate_kbps: int | None = None,
    joc_objects: int | None = None,
    surround_ex: int | None = None,
    etsi_strict: bool = False,
    container: str | None = None,
    carriage: str | None = None,
    emdf_profile: str | None = None,
    block_partition: str | None = None,
    dependent_count: int | None = None,
    lfe_owner: str | None = None,
    job_xml: str | os.PathLike[str] | None = None,
    preflight_only: bool = False,
) -> None:
    """Encode ADM BWF (raw EC-3 or CMAF) or run an XML job with the bundled native CLI.

    Use either source and destination, or job_xml. Omitted settings retain the native
    CLI defaults (including container-dependent bitrates). Native errors raise
    CalledProcessError; job XML supplies the detailed loudness, timing and mix options.
    """
    if job_xml is None:
        if source is None or destination is None:
            raise ValueError("source and destination are required without job_xml")
        if preflight_only:
            raise ValueError("preflight_only requires job_xml")
        paths = ["--", os.path.abspath(source), os.path.abspath(destination)]
    else:
        if source is not None or destination is not None:
            raise ValueError("job_xml cannot be combined with source or destination")
        paths = ["--job-xml=" + os.path.abspath(job_xml)]
    args = _file_options(
        (("joc-layout", _layout_flag(joc_layout)), ("data-rate", bitrate_kbps),
         ("total-rate", total_rate_kbps), ("joc-objects", joc_objects),
         ("surround-ex", surround_ex), ("container", container), ("carriage", carriage),
         ("emdf-profile", emdf_profile), ("block-partition", block_partition),
         ("dependent-count", dependent_count), ("lfe-owner", lfe_owner)),
        (("etsi-strict", etsi_strict), ("preflight-only", preflight_only)),
    )
    subprocess.run([str(_CLI), "encode", *args, *paths], check=True)


def encode_pcm_file(
    source: str | os.PathLike[str],
    destination: str | os.PathLike[str],
    *,
    channel_layout: str | None = None,
    channel_order: Sequence[str] | None = None,
    input_format: str | None = None,
    sample_rate: int | None = None,
    joc_layout: int | str | None = None,
    joc_objects: int | None = None,
    bitrate_kbps: int | None = None,
    total_rate_kbps: int | None = None,
    line_mode_drc_profile: str | None = None,
    rf_mode_drc_profile: str | None = None,
    custom_dialnorm: int | None = None,
    experimental_flat7x: bool = False,
) -> None:
    """Encode a WAVE or headerless PCM file through the full native file path.

    With no custom_dialnorm the CLI performs its usual offline loudness measurement.
    Use Encoder for in-process streaming; this function is for actual filesystem paths.
    """
    if isinstance(channel_order, str):
        raise TypeError("channel_order must be a sequence of individual roles")
    order = None
    if channel_order is not None:
        roles = tuple(channel_order)
        if any(not isinstance(role, str) or "," in role for role in roles):
            raise ValueError("channel_order must contain individual role strings")
        order = ",".join(roles)
    args = _file_options(
        (("channel-layout", channel_layout), ("channel-order", order),
         ("input-format", input_format), ("sample-rate", sample_rate),
         ("joc-layout", _layout_flag(joc_layout)), ("joc-objects", joc_objects),
         ("data-rate", bitrate_kbps), ("total-rate", total_rate_kbps),
         ("line-mode-drc-profile", line_mode_drc_profile),
         ("rf-mode-drc-profile", rf_mode_drc_profile), ("custom-dialnorm", custom_dialnorm)),
        (("experimental-flat7x", experimental_flat7x),),
    )
    subprocess.run([str(_CLI), "encode-pcm", *args, "--",
                    os.path.abspath(source), os.path.abspath(destination)], check=True)
