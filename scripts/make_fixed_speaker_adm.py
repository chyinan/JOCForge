# pattern: Imperative Shell
"""Build a synthetic ADM control from a PCM24 test WAV in declared speaker order."""

import argparse
from pathlib import Path
import struct
import xml.etree.ElementTree as ET

import numpy as np
import soundfile as sf

from check_pcm_spatial_render import LAYOUTS, RATE, channel_order


BED = dict(zip("FL FR FC LFE SL SR BL BR TML TMR".split(),
               "L R C LFE Ls Rs Lrs Rrs Ltm Rtm".split()))
# Q15 layout indices 11, 12, 13, 14, 21, 22 in the approved fixed-scene spec.
MAX_Q15 = 32767
OBJECTS = {
    "WL": (0, 5285, 0), "WR": (MAX_Q15, 5285, 0),
    "TFL": (0, 0, MAX_Q15), "TFR": (MAX_Q15, 0, MAX_Q15),
    "TBL": (0, MAX_Q15, MAX_Q15), "TBR": (MAX_Q15, MAX_Q15, MAX_Q15),
}


def chunk(name, payload):
    return name + struct.pack("<I", len(payload)) + payload + bytes(len(payload) % 2)


def make_adm(path, pcm, order):
    if len(pcm) >= RATE * 60:
        raise ValueError("use a source shorter than one minute for this test control")
    duration = f"00:00:{len(pcm) / RATE:08.5f}"
    physical = [*BED, *(key for key in OBJECTS if key in order)]
    tracks = len(physical)
    chna = bytearray(struct.pack("<HH", tracks, tracks))
    root = ET.Element("ebuCoreMain", xmlns="urn:ebu:metadata-schema:ebuCore_2017")
    child = ET.SubElement
    graph = child(child(child(root, "coreMetadata"), "format"), "audioFormatExtended")
    programme = child(graph, "audioProgramme", audioProgrammeID="APR_1001", audioProgrammeName="Spatial cues")
    child(programme, "audioContentIDRef").text = "ACO_1001"
    content = child(graph, "audioContent", audioContentID="ACO_1001", audioContentName="Spatial cues")
    packs = {}
    for index, role in enumerate(physical, 1):
        bed = role in BED
        kind = 1 if bed else 3
        typ = "DirectSpeakers" if bed else "Objects"
        pack_ordinal = 1 if bed else index - len(BED)
        pack_id = f"AP_{kind:04X}{0x1000 + pack_ordinal:04X}"
        if pack_id not in packs:
            obj_id = f"AO_{0x1000 + index:04X}"
            name = "Bed" if bed else role
            child(content, "audioObjectIDRef").text = obj_id
            obj = child(graph, "audioObject", audioObjectID=obj_id, audioObjectName=name,
                        start="00:00:00.00000", duration=duration)
            child(obj, "audioPackFormatIDRef").text = pack_id
            pack = child(graph, "audioPackFormat", audioPackFormatID=pack_id,
                         audioPackFormatName=name, typeDefinition=typ, typeLabel=f"{kind:04X}")
            packs[pack_id] = obj, pack
        obj, pack = packs[pack_id]
        ident = f"{kind:04X}{0x1000 + index:04X}"
        track, stream, chan = f"AT_{ident}_01", f"AS_{ident}", f"AC_{ident}"
        uid, name = f"ATU_{index:08X}", BED.get(role, role)
        child(obj, "audioTrackUIDRef").text = uid
        child(pack, "audioChannelFormatIDRef").text = chan
        ch = child(graph, "audioChannelFormat", audioChannelFormatID=chan,
                   audioChannelFormatName=name, typeDefinition=typ, typeLabel=f"{kind:04X}")
        block = child(ch, "audioBlockFormat", audioBlockFormatID=f"AB_{ident}_00000001",
                      rtime="00:00:00.00000", duration=duration)
        child(block, "cartesian").text = "1"
        if bed:
            child(block, "speakerLabel").text = "RC_" + name
        else:
            x, y, z = OBJECTS[role]
            for axis, value in zip("XYZ", [x / 16384 - 1, 1 - y / 16384, z / 32768]):
                child(block, "position", coordinate=axis).text = str(value)
            child(block, "jumpPosition", interpolationLength="0").text = "1"
        s = child(graph, "audioStreamFormat", audioStreamFormatID=stream, audioStreamFormatName=name,
                  formatLabel="0001", formatDefinition="PCM")
        child(s, "audioChannelFormatIDRef").text = chan
        child(s, "audioTrackFormatIDRef").text = track
        t = child(graph, "audioTrackFormat", audioTrackFormatID=track, audioTrackFormatName=name,
                  formatLabel="0001", formatDefinition="PCM")
        child(t, "audioStreamFormatIDRef").text = stream
        u = child(graph, "audioTrackUID", UID=uid, sampleRate=str(RATE), bitDepth="24")
        child(u, "audioTrackFormatIDRef").text = track
        child(u, "audioPackFormatIDRef").text = pack_id
        chna.extend(struct.pack("<H12s14s11sx", index, uid.encode(), track.encode(), pack_id.encode()))
    dbmd = bytearray(4)
    descriptor = struct.pack("<IH", 0xf8726fbd, tracks) + bytes(142 + 2 * tracks - 6)
    for section, payload in [(9, bytes(248)), (10, descriptor)]:
        size = struct.pack("<H", len(payload))
        dbmd.extend(bytes([section]) + size + payload + bytes([(-sum(size) - sum(payload)) % 256]))
    dbmd.append(0)
    samples = np.zeros((len(pcm), tracks), dtype="<i4")
    for i, key in enumerate(physical):
        if key in order:
            samples[:, i] = pcm[:, order.index(key)]
    packed = samples.view("u1").reshape(len(pcm), tracks, 4)[:, :, 1:].tobytes()
    fmt = struct.pack("<HHIIHH", 1, tracks, RATE, RATE * tracks * 3, tracks * 3, 24)
    body = b"WAVE" + chunk(b"fmt ", fmt) + chunk(b"axml", ET.tostring(root, encoding="utf-8"))
    body += chunk(b"chna", chna) + chunk(b"dbmd", dbmd) + chunk(b"data", packed)
    path.write_bytes(b"RIFF" + struct.pack("<I", len(body)) + body)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("source", type=Path)
    ap.add_argument("adm", type=Path)
    ap.add_argument("--layout", required=True, choices=LAYOUTS)
    ap.add_argument("--source-order")
    args = ap.parse_args()
    order = channel_order(args.layout, args.source_order)
    info = sf.info(args.source)
    if info.samplerate != RATE or info.channels != len(order) or info.subtype != "PCM_24":
        ap.error("the source must be a 48 kHz PCM24 WAV in the declared layout")
    pcm, _ = sf.read(args.source, dtype="int32", always_2d=True)
    make_adm(args.adm, pcm, order)


if __name__ == "__main__":
    main()
