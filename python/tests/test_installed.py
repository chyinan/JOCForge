"""Run against an installed wheel, from outside the Python package source tree.

Optional independent baselines: set JOCFORGE_CLI to the separately built CLI and
JOCFORGE_C_FIXTURE/JOCFORGE_ADM_FIXTURE to the outputs of the checked-in C/Rust examples.
"""
import copy
import json
import os
import subprocess
import shutil
import tempfile
import unittest
import wave
from pathlib import Path
from xml.sax.saxutils import escape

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

    @unittest.skipUnless(os.environ.get("JOCFORGE_ADM_FIXTURE") and os.environ.get("JOCFORGE_CLI"),
                         "set native CLI and independent synthetic ADM fixture")
    def test_adm_advanced_options(self):
        cli = os.environ["JOCFORGE_CLI"]
        source = os.environ["JOCFORGE_ADM_FIXTURE"]
        # Include the separate container defaults and a representative native option set.
        cases = [
            ("out.ec3", {"joc_objects":12, "joc_layout":"idx3", "bitrate_kbps":384,
                          "emdf_profile":"deployed"},
             ["--joc-objects","12","--joc-layout","idx3","--data-rate","384","--emdf-profile","deployed"]),
            ("out.candidate.ec3", {"joc_layout":"flat7x", "total_rate_kbps":1664, "surround_ex":2},
             ["--joc-layout","flat7x","--total-rate","1664","--surround-ex","2"]),
            ("out.mp4", {"container":"cmaf", "joc_layout":4},
             ["--container","cmaf","--joc-layout","idx4"]),
            ("out.mp4", {"container":"cmaf", "joc_layout":4, "total_rate_kbps":1664,
                          "etsi_strict":True, "carriage":"auxdata", "dependent_count":1,
                          "block_partition":"6", "lfe_owner":"replace-independent"},
             ["--container","cmaf","--joc-layout","idx4","--total-rate","1664","--etsi-strict",
              "--carriage","auxdata","--dependent-count","1","--block-partition","6",
              "--lfe-owner","replace-independent"]),
            ("out.ec3", {"joc_layout":3, "bitrate_kbps":640, "block_partition":"3+3",
                          "dependent_count":1, "carriage":"auxdata", "lfe_owner":"independent"},
             ["--joc-layout","idx3","--data-rate","640","--block-partition","3+3",
              "--dependent-count","1","--carriage","auxdata","--lfe-owner","independent"]),
        ]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for index, (filename, kwargs, flags) in enumerate(cases):
                with self.subTest(kwargs=kwargs):
                    a, b = root/f"py-{index}"/filename, root/f"cli-{index}"/filename
                    a.parent.mkdir()
                    b.parent.mkdir()
                    subprocess.run([cli,"encode",source,str(b),*flags], check=True)
                    jocforge.encode_adm(source,a,**kwargs)
                    self.assertGreater(a.stat().st_size,0)
                    self.assertEqual(a.read_bytes(),b.read_bytes())
            bad = root/"invalid.ec3"
            with self.assertRaises(subprocess.CalledProcessError):
                jocforge.encode_adm(source,bad,bitrate_kbps=640,total_rate_kbps=1280)
            self.assertFalse(bad.exists())
            with self.assertRaises(ValueError):
                jocforge.encode_adm(source,bad,preflight_only=True)

    @unittest.skipUnless(os.environ.get("JOCFORGE_ADM_FIXTURE") and os.environ.get("JOCFORGE_CLI"),
                         "set native CLI and independent synthetic ADM fixture")
    def test_adm_xml_job(self):
        # Reuse the checked-in, sanitized XML-vector configuration. The synthetic
        # ADM generated by smoke_wheel is the actual source file.
        repo = Path(__file__).resolve().parents[2]
        vectors = json.loads((repo/"crates/jocforge-domain/tests/fixtures/job_configuration/job-configuration-vectors.json").read_text())
        template = vectors["config_cases"][0]["input_xml"]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            shutil.copyfile(os.environ["JOCFORGE_ADM_FIXTURE"],root/"input.wav")
            xml = template.replace(">fixture<",f">{escape(str(root))}<")
            xml = xml.replace("<line_mode_drc_profile>none<","<line_mode_drc_profile>film_light<")
            a, b = root/"python.xml", root/"cli.xml"
            a.write_text(xml,encoding="utf-8")
            b.write_text(xml.replace(">out.ec3<",">cli.ec3<"),encoding="utf-8")
            jocforge.encode_adm(job_xml=a,preflight_only=True)
            self.assertFalse((root/"out.ec3").exists())
            subprocess.run([os.environ["JOCFORGE_CLI"],"encode","--job-xml",str(b)],check=True)
            jocforge.encode_adm(job_xml=a)
            self.assertGreater((root/"out.ec3").stat().st_size,0)
            self.assertEqual((root/"out.ec3").read_bytes(),(root/"cli.ec3").read_bytes())
            with self.assertRaises(ValueError):
                jocforge.encode_adm(root/"input.wav",root/"bad.ec3",job_xml=a)

    @unittest.skipUnless(os.environ.get("JOCFORGE_CLI"), "set native CLI")
    def test_pcm_file_advanced_options(self):
        cli = os.environ["JOCFORGE_CLI"]
        x = tone(8193)
        order = "FL FR FC LFE SL SR BL BR TFL TFR TBL TBR".split()[::-1]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # Same source samples, reversed physical storage and explicit channel order.
            raw = root/"source.pcm"
            raw.write_bytes(x[:,::-1].astype("<f4",copy=False).tobytes())
            a,b = root/"a.ec3",root/"b.ec3"
            flags = ["--input-format","f32le","--sample-rate","48000",
                     "--channel-layout","7.1.4","--channel-order",",".join(order),
                     "--joc-layout","idx3","--joc-objects","15","--data-rate","640",
                     "--custom-dialnorm=-24","--line-mode-drc-profile","music_light",
                     "--rf-mode-drc-profile","none"]
            subprocess.run([cli,"encode-pcm",str(raw),str(b),*flags],check=True)
            jocforge.encode_pcm_file(raw,a,input_format="f32le",sample_rate=48000,
                                     channel_layout="7.1.4",channel_order=order,joc_layout=3,
                                     joc_objects=15,bitrate_kbps=640,custom_dialnorm=-24,
                                     line_mode_drc_profile="music_light",rf_mode_drc_profile="none")
            self.assertGreater(a.stat().st_size,0)
            self.assertEqual(a.read_bytes(),b.read_bytes())
            self.assertEqual(a.read_bytes(),jocforge.encode_pcm(x,layout="7.1.4",dialnorm=-24,
                                                              bitrate_kbps=640,line_drc="music_light"))
            # Offline WAVE metering must remain the default when custom dialnorm is omitted.
            wav = root/"input.wav"
            with wave.open(str(wav),"wb") as f:
                f.setparams((12,2,48000,0,"NONE","not compressed"))
                f.writeframes((x*32768).astype("<i2").tobytes())
            a,b = root/"offline-a.ec3",root/"offline-b.ec3"
            subprocess.run([cli,"encode-pcm",str(wav),str(b),"--channel-layout","7.1.4"],check=True)
            jocforge.encode_pcm_file(wav,a,channel_layout="7.1.4")
            self.assertGreater(a.stat().st_size,0)
            self.assertEqual(a.read_bytes(),b.read_bytes())
            # Experimental native one-pass Flat7x opt-in and aggregate rate remain available.
            a,b = root/"flat7-a"/"out.candidate.ec3",root/"flat7-b"/"out.candidate.ec3"
            a.parent.mkdir()
            b.parent.mkdir()
            flags = ["--channel-layout","7.1.4","--joc-layout","flat7x",
                     "--total-rate","1664","--custom-dialnorm=-24","--experimental-flat7x"]
            subprocess.run([cli,"encode-pcm",str(wav),str(b),*flags],check=True)
            jocforge.encode_pcm_file(wav,a,channel_layout="7.1.4",joc_layout="flat7x",
                                     total_rate_kbps=1664,custom_dialnorm=-24,experimental_flat7x=True)
            self.assertGreater(a.stat().st_size,0)
            self.assertEqual(a.read_bytes(),b.read_bytes())


if __name__ == "__main__":
    unittest.main()
