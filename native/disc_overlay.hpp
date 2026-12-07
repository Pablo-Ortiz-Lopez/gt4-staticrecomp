#pragma once

// Fork: byte ranges laid over the disc image as the runtime reads it, so a few files of the player's own disc can be
// changed, or data of another of the player's discs added, without writing a modified copy of any image. The launcher
// writes each overlay from the player's discs and passes it in a variable whose name starts with GT4_DISC_OVERLAY (one
// per feature, for example GT4_DISC_OVERLAY for the Spec II LAN menus); every overlay given is laid at once.
//
// File layout, little-endian. Version 1:
//   "GT4DOVL1"                 8 bytes
//   disc size                  u64   (bytes; the overlay is refused for an image of another size)
//   record count               u32
//   per record:
//     offset                   u64   (byte offset in the image)
//     length                   u32
//     original FNV-1a 64       u64   (of the image's bytes at that range; refused when they differ)
//     replacement bytes        length bytes
// Version 2 ("GT4DOVL2") is version 1 followed by data added after the end of the image, read from other files:
//   source count               u32
//   per source:
//     path length              u16, then the path (UTF-8)
//     size                     u64   (bytes; refused when the file has another size)
//     check offset             u64, check length u32, check FNV-1a 64 (of the file's bytes at that range)
//   extent count               u32
//   per extent:
//     offset                   u64   (byte offset in the disc as read; at or after the end of the image)
//     length                   u64
//     source                   u32   (index into the sources)
//     source offset            u64
// The disc as read is then as long as the end of the last extent, rounded up to a 2048-byte sector; bytes after the
// image's end that no extent covers read as zero.
//
// Nothing is laid over unless every record and source matches: a different disc, a changed image or a damaged file
// leaves the image exactly as it is and says why in the log.

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <functional>
#include <string>
#include <vector>

namespace gt4::disc_overlay {

struct Record {
    std::uint64_t offset = 0;
    std::uint64_t original_hash = 0;
    std::vector<std::uint8_t> bytes;
};

struct Source {
    std::string path;
    std::uint64_t size = 0;
    std::uint64_t check_offset = 0;
    std::uint32_t check_length = 0;
    std::uint64_t check_hash = 0;
};

struct Extent {
    std::uint64_t offset = 0;
    std::uint64_t length = 0;
    std::uint32_t source = 0;
    std::uint64_t source_offset = 0;
};

struct Overlay {
    std::uint64_t disc_size = 0;
    std::vector<Record> records;
    std::vector<Source> sources;
    std::vector<Extent> extents;

    // The size of the disc as read: the image, or the end of the last extent rounded up to a sector.
    std::uint64_t read_size() const {
        std::uint64_t end = disc_size;
        for (const Extent &extent : extents) end = std::max(end, extent.offset + extent.length);
        return (end + 2047) / 2048 * 2048;
    }
};

namespace detail {

inline constexpr char kMagic1[8] = {'G', 'T', '4', 'D', 'O', 'V', 'L', '1'};
inline constexpr char kMagic2[8] = {'G', 'T', '4', 'D', 'O', 'V', 'L', '2'};

template <typename T> bool take(const std::vector<std::uint8_t> &file, std::size_t &at, T &value) {
    if (file.size() - at < sizeof value) return false;
    std::memcpy(&value, file.data() + at, sizeof value);
    at += sizeof value;
    return true;
}

}  // namespace detail

// FNV-1a 64 of the bytes (the original-bytes check of each record and source).
inline std::uint64_t fnv1a64(const std::uint8_t *data, std::size_t size) {
    std::uint64_t hash = 0xCBF29CE484222325ull;
    for (std::size_t i = 0; i < size; ++i) hash = (hash ^ data[i]) * 0x100000001B3ull;
    return hash;
}

// Checks that the records lie inside the image and do not overlap, and that the extents lie after it, name a source
// and do not overlap. Sorts both by offset.
inline bool check_layout(Overlay &out, std::string &error) {
    for (std::size_t i = 0; i < out.records.size(); ++i) {
        const Record &record = out.records[i];
        if (record.bytes.empty() || record.offset > out.disc_size || out.disc_size - record.offset < record.bytes.size()) {
            error = "record " + std::to_string(i) + " is outside the disc";
            return false;
        }
    }
    std::sort(out.records.begin(), out.records.end(), [](const Record &a, const Record &b) { return a.offset < b.offset; });
    for (std::size_t i = 1; i < out.records.size(); ++i)
        if (out.records[i - 1].offset + out.records[i - 1].bytes.size() > out.records[i].offset) {
            error = "overlapping records";
            return false;
        }
    for (std::size_t i = 0; i < out.extents.size(); ++i) {
        const Extent &extent = out.extents[i];
        if (extent.length == 0 || extent.offset < out.disc_size || extent.source >= out.sources.size() ||
            extent.source_offset > out.sources[extent.source].size ||
            out.sources[extent.source].size - extent.source_offset < extent.length) {
            error = "extent " + std::to_string(i) + " is not after the disc or not inside its source";
            return false;
        }
    }
    std::sort(out.extents.begin(), out.extents.end(), [](const Extent &a, const Extent &b) { return a.offset < b.offset; });
    for (std::size_t i = 1; i < out.extents.size(); ++i)
        if (out.extents[i - 1].offset + out.extents[i - 1].length > out.extents[i].offset) {
            error = "overlapping extents";
            return false;
        }
    return true;
}

// Parses an overlay file's bytes; false with a reason when the layout is wrong (empty, overlapping or misplaced records
// and extents included).
inline bool parse(const std::vector<std::uint8_t> &file, Overlay &out, std::string &error) {
    out = Overlay{};
    if (file.size() < sizeof detail::kMagic1) {
        error = "not an overlay file";
        return false;
    }
    const bool v2 = std::memcmp(file.data(), detail::kMagic2, sizeof detail::kMagic2) == 0;
    if (!v2 && std::memcmp(file.data(), detail::kMagic1, sizeof detail::kMagic1) != 0) {
        error = "not an overlay file";
        return false;
    }
    std::size_t at = sizeof detail::kMagic1;
    std::uint32_t count = 0;
    if (!detail::take(file, at, out.disc_size) || !detail::take(file, at, count)) {
        error = "truncated header";
        return false;
    }
    for (std::uint32_t i = 0; i < count; ++i) {
        Record record;
        std::uint32_t length = 0;
        if (!detail::take(file, at, record.offset) || !detail::take(file, at, length) || !detail::take(file, at, record.original_hash) ||
            file.size() - at < length) {
            error = "truncated record " + std::to_string(i);
            return false;
        }
        record.bytes.assign(file.begin() + static_cast<std::ptrdiff_t>(at), file.begin() + static_cast<std::ptrdiff_t>(at + length));
        at += length;
        out.records.push_back(std::move(record));
    }
    if (v2) {
        std::uint32_t sources = 0;
        if (!detail::take(file, at, sources)) {
            error = "truncated source count";
            return false;
        }
        for (std::uint32_t i = 0; i < sources; ++i) {
            Source source;
            std::uint16_t length = 0;
            if (!detail::take(file, at, length) || file.size() - at < length) {
                error = "truncated source " + std::to_string(i);
                return false;
            }
            source.path.assign(reinterpret_cast<const char *>(file.data() + at), length);
            at += length;
            if (!detail::take(file, at, source.size) || !detail::take(file, at, source.check_offset) ||
                !detail::take(file, at, source.check_length) || !detail::take(file, at, source.check_hash)) {
                error = "truncated source " + std::to_string(i);
                return false;
            }
            out.sources.push_back(std::move(source));
        }
        std::uint32_t extents = 0;
        if (!detail::take(file, at, extents)) {
            error = "truncated extent count";
            return false;
        }
        for (std::uint32_t i = 0; i < extents; ++i) {
            Extent extent;
            if (!detail::take(file, at, extent.offset) || !detail::take(file, at, extent.length) || !detail::take(file, at, extent.source) ||
                !detail::take(file, at, extent.source_offset)) {
                error = "truncated extent " + std::to_string(i);
                return false;
            }
            out.extents.push_back(extent);
        }
    }
    if (at != file.size()) {
        error = "trailing bytes";
        return false;
    }
    return check_layout(out, error);
}

// Joins several overlays of the same image into one (sources renumbered); false with a reason when they are for images
// of different sizes or their records or extents overlap.
inline bool merge(const std::vector<Overlay> &overlays, Overlay &out, std::string &error) {
    out = Overlay{};
    for (std::size_t n = 0; n < overlays.size(); ++n) {
        const Overlay &overlay = overlays[n];
        if (n && overlay.disc_size != out.disc_size) {
            error = "the overlays are for images of different sizes";
            return false;
        }
        out.disc_size = overlay.disc_size;
        const auto base = static_cast<std::uint32_t>(out.sources.size());
        out.records.insert(out.records.end(), overlay.records.begin(), overlay.records.end());
        out.sources.insert(out.sources.end(), overlay.sources.begin(), overlay.sources.end());
        for (Extent extent : overlay.extents) {
            extent.source += base;
            out.extents.push_back(extent);
        }
    }
    return check_layout(out, error);
}

// Copies the overlay's records into out, which holds the image's bytes from offset to offset + size.
inline void apply(const Overlay &overlay, std::uint64_t offset, std::uint8_t *out, std::size_t size) {
    const std::uint64_t end = offset + size;
    for (const Record &record : overlay.records) {
        const std::uint64_t record_end = record.offset + record.bytes.size();
        if (record_end <= offset || record.offset >= end) continue;
        const std::uint64_t from = std::max(offset, record.offset);
        const std::uint64_t to = std::min(end, record_end);
        std::memcpy(out + (from - offset), record.bytes.data() + (from - record.offset), static_cast<std::size_t>(to - from));
    }
}

using ImageReader = std::function<std::size_t(std::uint64_t offset, std::uint8_t *out, std::size_t size)>;
using SourceReader = std::function<std::size_t(std::uint32_t source, std::uint64_t offset, std::uint8_t *out, std::size_t size)>;

// Reads the disc as laid over: the image with its records up to the image's end, then the extents' sources, zero
// between them, up to read_size(). Returns the bytes given (fewer only at the end of the disc as read).
inline std::size_t read(const Overlay &overlay, std::uint64_t offset, std::uint8_t *out, std::size_t size,
                        const ImageReader &image, const SourceReader &source) {
    const std::uint64_t total = overlay.read_size();
    if (offset >= total) return 0;
    size = static_cast<std::size_t>(std::min<std::uint64_t>(size, total - offset));
    std::size_t done = 0;
    if (offset < overlay.disc_size) {
        const auto inside = static_cast<std::size_t>(std::min<std::uint64_t>(size, overlay.disc_size - offset));
        const std::size_t got = image(offset, out, inside);
        apply(overlay, offset, out, got);
        if (got < inside) return got;
        done = inside;
    }
    if (done == size) return size;
    const std::uint64_t from = offset + done;
    const std::uint64_t to = offset + size;
    std::memset(out + done, 0, size - done);
    for (const Extent &extent : overlay.extents) {
        const std::uint64_t extent_end = extent.offset + extent.length;
        if (extent_end <= from || extent.offset >= to) continue;
        const std::uint64_t a = std::max(from, extent.offset);
        const std::uint64_t b = std::min(to, extent_end);
        source(extent.source, extent.source_offset + (a - extent.offset), out + (a - offset), static_cast<std::size_t>(b - a));
    }
    return size;
}

// Reopens the runtime's disc image (ps2::g_options.disc_path) through every overlay in a GT4_DISC_OVERLAY* variable,
// once, before the runtime boots (the runtime then keeps the disc opened here). No variable, no image or a refused
// overlay: the image stays as the runtime opens it.
void install();

}
