"""Remux the 20 mono Ogg Opus recordings for bounded Web Audio decoding.

The SDK decodes one complete stream per call. Each cartridge track is a chain
of half-second Ogg streams. The sidecar gives the end byte and playable frame
count of each link. Copy 80 ms of Opus packets before each interior cut.
Expose the last 5 ms of that pre-roll for a crossfade in music.h. Only
count the shared samples once in the index.
"""
import struct
import zlib

PACKET_BYTES = 320  # 128 kbit/s CBR, 20 ms
LACING = bytes((255, PACKET_BYTES - 255))
TOC = b"\xf8"       # One fullband, mono 20 ms frame per packet
FRAMES = 960        # 48 kHz
PREROLL = 4
OVERLAP = 240  # 5 ms at 48 kHz
REVERSE = bytes(int(f"{v:08b}"[::-1], 2) for v in range(256))


def checksum(page):
    # Ogg and zlib use opposite bit orders and different initial/final XORs.
    crc = zlib.crc32(page.translate(REVERSE), 0xffffffff) ^ 0xffffffff
    return crc.to_bytes(4, "big").translate(REVERSE)


def page(serial, number, flags, granule, lacing, payload):
    header = struct.pack("<4sBBQII4xB", b"OggS", 0, flags, granule, serial, number, len(lacing))
    data = bytearray(header + lacing + payload)
    data[22:26] = checksum(data)
    return data


def pages(src):
    with src.open("rb") as f:
        sequence = 0
        while True:
            header = f.read(27)
            if (len(header) != 27 or header[:5] != b"OggS\0" or
                    int.from_bytes(header[18:22], "little") != sequence):
                raise ValueError(f"bad Ogg page {sequence} in {src}")
            lacing = f.read(header[26])
            payload = f.read(sum(lacing))
            if checksum(header[:22] + bytes(4) + header[26:] + lacing + payload) != header[22:26]:
                raise ValueError(f"Ogg checksum mismatch in {src}")
            yield int.from_bytes(header[6:14], "little"), lacing, payload
            if header[5] & 4:
                if f.read(1):
                    raise ValueError(f"trailing data in {src}")
                break
            sequence += 1


def remux(src, dest):
    chunks = pages(src)
    _, _, head = next(chunks)
    _, _, tags = next(chunks)
    if (len(head) != 19 or not head.startswith(b"OpusHead\x01\x01") or
            head[12:] != struct.pack("<IhB", 48000, 0, 0) or not tags.startswith(b"OpusTags")):
        raise ValueError(f"expected mono 48 kHz Opus in {src}")
    skip = int.from_bytes(head[10:12], "little")
    tags = b"OpusTags" + bytes(8)
    previous = b""
    samples = 0
    with dest.open("wb") as track, dest.with_suffix(".idx").open("wb") as index:
        for serial, (end, lacing, packets) in enumerate(chunks, 1):
            count, extra = divmod(len(packets), PACKET_BYTES)
            if (extra or not 1 <= count <= 25 or lacing != LACING * count or
                    packets[::PACKET_BYTES] != TOC * count or
                    not (count - 1) * FRAMES < end - samples <= count * FRAMES):
                raise ValueError(f"expected 128 kbps mono Opus in 20 ms packets on page {serial} of {src}")
            lead = PREROLL * FRAMES if previous else skip
            frames = end - samples - (0 if previous else skip)
            if frames <= 0:
                raise ValueError(f"invalid Opus duration in {src}")
            discard = lead - OVERLAP if previous else skip
            header = head[:10] + struct.pack("<H", discard) + head[12:]
            track.write(page(serial, 0, 2, 0, bytes([len(header)]), header))
            track.write(page(serial, 1, 0, 0, bytes([len(tags)]), tags))
            table = (LACING * PREROLL if previous else b"") + lacing
            track.write(page(serial, 2, 4, lead + frames, table, previous + packets))
            index.write(struct.pack("<II", track.tell(), frames))
            previous = packets[-PREROLL * PACKET_BYTES:]
            samples = end
    if not samples:
        raise ValueError(f"no audio in {src}")


def pack_music(source, target):
    expected = [source / f"{n:02}-{take}.opus" for n in range(1, 11) for take in "ab"]
    if sorted(source.glob("*.opus")) != expected:
        raise ValueError("expected both takes of all ten Chopper 2 themes")
    for track in expected:
        remux(track, target / track.name)
