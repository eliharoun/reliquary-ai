"""Inert GGUF importance matrices for local shrink checks."""
import struct

from fit import text


def matrix(name="weights", width=64, *, value=1.0, count=8.0, chunks=1, size=8, dataset="secret-corpus"):
    header = struct.pack("<4sIQQ", b"GGUF", 3, 2, 4)
    header += text("general.type") + struct.pack("<I", 8) + text("imatrix")
    header += text("imatrix.datasets") + struct.pack("<IIQ", 9, 8, 1) + text(dataset)
    header += text("imatrix.chunk_count") + struct.pack("<II", 4, chunks)
    header += text("imatrix.chunk_size") + struct.pack("<II", 4, size)
    body = b""
    for suffix, length, sample in [(".in_sum2", width, value), (".counts", 1, count)]:
        header += text(name + suffix) + struct.pack("<IQIQ", 1, length, 0, len(body))
        body += struct.pack("<f", sample) * length
        body += bytes(-len(body) % 32)
    return header + bytes(-len(header) % 32) + body
