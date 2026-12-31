"""Run against an installed wheel, from outside the Python package source tree.

Optional independent baselines: set JOCFORGE_CLI to the separately built CLI and
JOCFORGE_C_FIXTURE/JOCFORGE_ADM_FIXTURE to the outputs of the checked-in C/Rust examples.
"""
import copy
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

import jocforge
import numpy as np


def tone(frames):
    x = np.zeros((frames, 12), dtype=np.float32)
    x[:, 0] = np.where(np.arange(frames) % 100 < 50, 0.125, -0.125)
    return x


class NativeTests(unittest.TestCase):
    def test_stream_and_timeline(self):
        frames = 31771  # 2-slot native queue fills more than once in a single push
        x = tone(frames)
        with jocforge.Encoder("7.1.4", dialnorm=-24) as encoder:
            before = encoder.latency()
            self.assertIsNone(before["first_au_produced_at_frames"])
            self.assertIsNone(before["first_au_pulled_at_frames"])
            units = encoder.push(x)
            self.assertGreater(len(units), 2)
            self.assertFalse(encoder.latency()["first_au_produced_after_finish"])
            units += encoder.finish()
            info = encoder.latency()
            self.assertEqual(info["accepted_frames"], frames)
            self.assertEqual(info["delivered_aus"], len(units))
        self.assertEqual(len(units), (frames + 256 + 1535)//1536)
        self.assertEqual(units[0].skip_samples, 256)
        offset = 0
        for au in units:
            self.assertEqual(au.pts_samples, offset)
            offset += au.valid_samples
        self.assertEqual(offset, frames)
        single = b"".join(au.data for au in units)
        with jocforge.Encoder("7.1.4", dialnorm=-24) as encoder:
            chunked = [au for pos in range(0, frames, 997) for au in encoder.push(x[pos:pos+997])]
            chunked += encoder.finish()
        self.assertEqual(chunked, units)
        cli = os.environ.get("JOCFORGE_CLI")
        if cli:
            proc = subprocess.run([cli, "encode-pcm", "-", "-", "--input-format", "f32le",
                                   "--sample-rate", "48000", "--channel-layout", "7.1.4",
                                   "--joc-layout", "idx3", "--data-rate", "1024",
                                   "--custom-dialnorm=-24", "--line-mode-drc-profile", "none",
                                   "--rf-mode-drc-profile", "none"],
                                  input=x.astype("<f4", copy=False).tobytes(), capture_output=True, check=True)
            self.assertEqual(proc.stdout, single)

    def test_reference_c_equal_and_strides(self):
        x = tone(8193)
        y = np.zeros((8193,24), dtype=np.float32)
        y[:,::2] = x
        data = jocforge.encode_pcm(y[:,::2], layout="7.1.4", dialnorm=-24)
        self.assertEqual(len(data), 24576)
        if fixture := os.environ.get("JOCFORGE_C_FIXTURE"):
            self.assertEqual(data, Path(fixture).read_bytes())
        reordered = x[:,::-1]
        order = "FL FR FC LFE SL SR BL BR TFL TFR TBL TBR".split()[::-1]
        self.assertEqual(data, jocforge.encode_pcm(reordered, layout="7.1.4", dialnorm=-24,
                                                 channel_order=order))

    def test_validation_and_close(self):
        for kw in ({"layout":"7.1.4","sample_rate":44100}, {"layout":"7.1.4","dialnorm":0},
                   {"layout":"2.0"}, {"layout":"5.1","channel_order":["FL"]*6}):
            with self.assertRaises((ValueError, jocforge.EncoderError)):
                jocforge.Encoder(**({"dialnorm":-24} | kw))
        with jocforge.Encoder("7.1.4", dialnorm=-24) as e:
            with self.assertRaises(TypeError):
                copy.copy(e)
            with self.assertRaises(TypeError):
                e.push(np.zeros((2,12), dtype=np.float64))
            with self.assertRaises(ValueError):
                e.push(np.zeros((2,11), dtype=np.float32))
            self.assertEqual(e.push(tone(0)), [])
            self.assertEqual(e.finish(), [])
            with self.assertRaises(jocforge.EncoderError):
                e.push(tone(0))
        e.close()
        with self.assertRaises(jocforge.EncoderError):
            e.push(tone(1))
        for value in (np.nan, np.inf, 1.1):
            x = tone(9)
            x[0,0] = value
            with self.assertRaises(jocforge.EncoderError):
                jocforge.encode_pcm(x, layout="7.1.4", dialnorm=-24)

    def test_short_eof(self):
        with jocforge.Encoder("7.1.4", dialnorm=-24) as e:
            self.assertEqual(e.push(tone(1)), [])
            (au,) = e.finish()
            self.assertEqual((au.pts_samples, au.valid_samples, au.skip_samples), (0,1,256))
            self.assertIs(e.latency()["first_au_produced_after_finish"], True)

    @unittest.skipUnless(os.environ.get("JOCFORGE_ADM_FIXTURE") and os.environ.get("JOCFORGE_CLI"),
                         "set native CLI and independent synthetic ADM fixture")
    def test_adm_cli_equal(self):
        with tempfile.TemporaryDirectory() as tmp:
            # Spaces and shell metacharacters must be ordinary filenames.
            a, b = Path(tmp) / "mix & (one).ec3", Path(tmp) / "cli.ec3"
            source = os.environ["JOCFORGE_ADM_FIXTURE"]
            subprocess.run([os.environ["JOCFORGE_CLI"], "encode", source, str(b)], check=True)
            jocforge.encode_adm(source, a)
            self.assertGreater(a.stat().st_size, 0)
            self.assertEqual(a.read_bytes(), b.read_bytes())
            with self.assertRaises(subprocess.CalledProcessError):
                jocforge.encode_adm(Path(tmp)/"not present.wav", Path(tmp)/"no output.ec3")
            self.assertFalse((Path(tmp)/"no output.ec3").exists())


if __name__ == "__main__":
    unittest.main()
