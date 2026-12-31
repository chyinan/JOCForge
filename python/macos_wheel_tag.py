"""Derive a wheel platform tag from the two bundled native macOS binaries."""
import struct


def _deployment(stream, kind):
    header = stream.read(32)
    if len(header) != 32:
        raise ValueError("truncated Mach-O header")
    magic, cpu, subtype, actual_kind, count, size, _, _ = struct.unpack("<8I", header)
    # A thin generic 64-bit Rust target, not fat/universal or a special CPU subtype.
    arch = {(0x0100000C, 0): "arm64", (0x01000007, 3): "x86_64"}.get((cpu, subtype))
    if magic != 0xFEEDFACF or arch is None or actual_kind != kind:
        raise ValueError("unsupported Mach-O architecture or file type")
    if not 0 < count <= size // 8 or size > 1024 * 1024:
        raise ValueError("invalid Mach-O load-command table")
    commands = stream.read(size)
    if len(commands) != size:
        raise ValueError("truncated Mach-O load-command table")
    minimum = None
    offset = 0
    for _ in range(count):
        if offset + 8 > size:
            raise ValueError("truncated Mach-O load command")
        command, length = struct.unpack_from("<2I", commands, offset)
        if length < 8 or length % 8 or offset + length > size:
            raise ValueError("invalid Mach-O load command size")
        version = None
        if command == 0x32:  # LC_BUILD_VERSION
            if length < 24:
                raise ValueError("truncated LC_BUILD_VERSION")
            target, version = struct.unpack_from("<2I", commands, offset + 8)
            if target != 1:
                raise ValueError("Mach-O deployment target is not macOS")
        elif command == 0x24:  # LC_VERSION_MIN_MACOSX
            if length != 16:
                raise ValueError("invalid LC_VERSION_MIN_MACOSX")
            version, = struct.unpack_from("<I", commands, offset + 8)
        if version is not None:
            if minimum is not None:
                raise ValueError("multiple Mach-O deployment targets")
            minimum = version
        offset += length
    if offset != size or minimum is None:
        raise ValueError("missing or inconsistent Mach-O deployment target")
    major, minor, patch = minimum >> 16, minimum >> 8 & 0xFF, minimum & 0xFF
    if major < (11 if arch == "arm64" else 10):
        raise ValueError("invalid macOS deployment target")
    # Reject floors that cannot be expressed faithfully in a wheel platform tag.
    if patch or (major >= 11 and minor):
        raise ValueError("Mach-O deployment target requires an explicit conservative wheel floor")
    return arch, (major, minor)


def macos_wheel_tag(dylib, executable):
    """A wheel needs one matching architecture and the stricter of both OS floors."""
    lib_arch, lib_min = _deployment(dylib, 6)  # MH_DYLIB
    exe_arch, exe_min = _deployment(executable, 2)  # MH_EXECUTE
    if lib_arch != exe_arch:
        raise ValueError("bundled encoder library and CLI architectures disagree")
    major, minor = max(lib_min, exe_min)
    return f"macosx_{major}_{minor}_{lib_arch}"


def macos_archive_tag(archive):
    with archive.open("jocforge/_vendor/libjocforge_capi.dylib") as dylib, \
            archive.open("jocforge/_vendor/jocforge") as executable:
        return macos_wheel_tag(dylib, executable)
