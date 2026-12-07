// Fork: checks of the disc overlay format (native/disc_overlay.hpp): parsing both versions, refusals, laying bytes over
// a read that covers a record fully, partly or not at all, data added after the image from another file, and several
// overlays joined into one.

#include "disc_overlay.hpp"

#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

namespace {

int g_failures = 0;

void check(bool condition, const char *what) {
    if (!condition) {
        std::fprintf(stderr, "FAIL: %s\n", what);
        ++g_failures;
    }
}

template <typename T> void put(std::vector<std::uint8_t> &out, T value) {
    const auto *bytes = reinterpret_cast<const std::uint8_t *>(&value);
    out.insert(out.end(), bytes, bytes + sizeof value);
}

struct Spec {
    std::uint64_t offset;
    std::vector<std::uint8_t> bytes;
    std::uint64_t hash;
};

struct SourceSpec {
    std::string path;
    std::uint64_t size;
};

struct ExtentSpec {
    std::uint64_t offset, length;
    std::uint32_t source;
    std::uint64_t source_offset;
};

std::vector<std::uint8_t> overlay_file(std::uint64_t disc_size, const std::vector<Spec> &records) {
    std::vector<std::uint8_t> out = {'G', 'T', '4', 'D', 'O', 'V', 'L', '1'};
    put<std::uint64_t>(out, disc_size);
    put<std::uint32_t>(out, static_cast<std::uint32_t>(records.size()));
    for (const Spec &record : records) {
        put<std::uint64_t>(out, record.offset);
        put<std::uint32_t>(out, static_cast<std::uint32_t>(record.bytes.size()));
        put<std::uint64_t>(out, record.hash);
        out.insert(out.end(), record.bytes.begin(), record.bytes.end());
    }
    return out;
}

std::vector<std::uint8_t> overlay_file_v2(std::uint64_t disc_size, const std::vector<Spec> &records,
                                          const std::vector<SourceSpec> &sources, const std::vector<ExtentSpec> &extents) {
    std::vector<std::uint8_t> out = overlay_file(disc_size, records);
    out[7] = '2';
    put<std::uint32_t>(out, static_cast<std::uint32_t>(sources.size()));
    for (const SourceSpec &source : sources) {
        put<std::uint16_t>(out, static_cast<std::uint16_t>(source.path.size()));
        out.insert(out.end(), source.path.begin(), source.path.end());
        put<std::uint64_t>(out, source.size);
        put<std::uint64_t>(out, 0);   // check offset
        put<std::uint32_t>(out, 4);   // check length
        put<std::uint64_t>(out, 123); // check hash
    }
    put<std::uint32_t>(out, static_cast<std::uint32_t>(extents.size()));
    for (const ExtentSpec &extent : extents) {
        put<std::uint64_t>(out, extent.offset);
        put<std::uint64_t>(out, extent.length);
        put<std::uint32_t>(out, extent.source);
        put<std::uint64_t>(out, extent.source_offset);
    }
    return out;
}

}  // namespace

int main() {
    using namespace gt4::disc_overlay;

    // FNV-1a 64 reference values.
    check(fnv1a64(nullptr, 0) == 0xCBF29CE484222325ull, "FNV-1a 64 of nothing");
    const std::uint8_t a = 'a';
    check(fnv1a64(&a, 1) == 0xAF63DC4C8601EC8Cull, "FNV-1a 64 of \"a\"");

    // A good version 1 file with two records, given out of order.
    Overlay overlay;
    std::string error;
    const auto good = overlay_file(100, {{40, {9, 9}, 7}, {10, {1, 2, 3, 4}, 5}});
    check(parse(good, overlay, error), "a good file parses");
    check(overlay.disc_size == 100 && overlay.records.size() == 2, "size and record count");
    check(overlay.records[0].offset == 10 && overlay.records[0].original_hash == 5, "records sorted by offset");
    check(overlay.sources.empty() && overlay.extents.empty() && overlay.read_size() == 2048,
          "version 1 adds nothing after the image (the size read is the image rounded up to a sector)");

    // Reads over the image: fully inside, partly before, partly after, and outside.
    std::vector<std::uint8_t> read_bytes(20, 0);
    apply(overlay, 8, read_bytes.data(), read_bytes.size());  // bytes 8..27
    const std::vector<std::uint8_t> expected = {0, 0, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0};
    check(read_bytes == expected, "a read covering a whole record");
    std::vector<std::uint8_t> head(2, 0);
    apply(overlay, 12, head.data(), head.size());  // bytes 12..13
    check(head[0] == 3 && head[1] == 4, "a read starting inside a record");
    std::vector<std::uint8_t> tail(3, 0);
    apply(overlay, 39, tail.data(), tail.size());  // bytes 39..41
    check(tail[0] == 0 && tail[1] == 9 && tail[2] == 9, "a read ending inside a record");
    std::vector<std::uint8_t> away(5, 0xEE);
    apply(overlay, 60, away.data(), away.size());
    check(away == std::vector<std::uint8_t>(5, 0xEE), "a read away from every record is untouched");

    // Refusals.
    check(!parse({'n', 'o', 'p', 'e'}, overlay, error), "a file without the magic");
    auto truncated = good;
    truncated.pop_back();
    check(!parse(truncated, overlay, error), "a truncated record");
    auto trailing = good;
    trailing.push_back(0);
    check(!parse(trailing, overlay, error), "trailing bytes");
    check(!parse(overlay_file(100, {{98, {1, 2, 3}, 0}}), overlay, error), "a record past the end of the disc");
    check(!parse(overlay_file(100, {{10, {}, 0}}), overlay, error), "an empty record");
    check(!parse(overlay_file(100, {{10, {1, 2, 3}, 0}, {12, {4}, 0}}), overlay, error), "overlapping records");

    // Version 2: an image of 4096 bytes, one record in it, two extents after it from one source of 10000 bytes (a gap
    // of zeros between them).
    const auto v2 = overlay_file_v2(4096, {{4094, {7, 7}, 0}}, {{"C:/discs/other.iso", 10000}},
                                    {{6144, 100, 0, 500}, {4096, 1000, 0, 2000}});
    check(parse(v2, overlay, error), "a good version 2 file parses");
    check(overlay.sources.size() == 1 && overlay.sources[0].path == "C:/discs/other.iso" && overlay.sources[0].size == 10000 &&
              overlay.sources[0].check_length == 4 && overlay.sources[0].check_hash == 123,
          "the source's path, size and check");
    check(overlay.extents.size() == 2 && overlay.extents[0].offset == 4096 && overlay.extents[1].source_offset == 500,
          "extents sorted by offset");
    check(overlay.read_size() == 8192, "the disc as read ends after the last extent, rounded up to a sector");

    const auto image = [](std::uint64_t offset, std::uint8_t *out, std::size_t size) {
        for (std::size_t i = 0; i < size; ++i) out[i] = static_cast<std::uint8_t>(0x10 + (offset + i) % 7);
        return size;
    };
    const auto source = [](std::uint32_t index, std::uint64_t offset, std::uint8_t *out, std::size_t size) {
        for (std::size_t i = 0; i < size; ++i) out[i] = static_cast<std::uint8_t>(0x80 + index + (offset + i) % 5);
        return size;
    };
    std::vector<std::uint8_t> across(8, 0xEE);
    check(read(overlay, 4092, across.data(), across.size(), image, source) == 8, "a read across the image's end is whole");
    check(across[0] == 0x10 + 4092 % 7 && across[1] == 0x10 + 4093 % 7, "image bytes before the record");
    check(across[2] == 7 && across[3] == 7, "the record laid over the image's last bytes");
    check(across[4] == 0x80 + 2000 % 5 && across[7] == 0x80 + 2003 % 5, "the first extent starts right after the image");
    std::vector<std::uint8_t> gap(4, 0xEE);
    read(overlay, 5200, gap.data(), gap.size(), image, source);
    check(gap == std::vector<std::uint8_t>(4, 0), "bytes no extent covers read as zero");
    std::vector<std::uint8_t> second(2, 0);
    read(overlay, 6144 + 99, second.data(), second.size(), image, source);
    check(second[0] == 0x80 + 599 % 5 && second[1] == 0, "the second extent ends where its length says");
    std::vector<std::uint8_t> end(16, 0xEE);
    check(read(overlay, 8192 - 4, end.data(), end.size(), image, source) == 4, "a read past the disc as read is cut");
    check(read(overlay, 9000, end.data(), end.size(), image, source) == 0, "a read after the disc as read gives nothing");

    check(!parse(overlay_file_v2(4096, {}, {{"x", 100}}, {{4000, 10, 0, 0}}), overlay, error), "an extent inside the image");
    check(!parse(overlay_file_v2(4096, {}, {{"x", 100}}, {{4096, 10, 1, 0}}), overlay, error), "an extent naming no source");
    check(!parse(overlay_file_v2(4096, {}, {{"x", 100}}, {{4096, 10, 0, 95}}), overlay, error), "an extent past its source");
    check(!parse(overlay_file_v2(4096, {}, {{"x", 100}}, {{4096, 10, 0, 0}, {4100, 10, 0, 0}}), overlay, error),
          "overlapping extents");
    auto cut = v2;
    cut.pop_back();
    check(!parse(cut, overlay, error), "a truncated extent");

    // Several overlays of one image joined: records and extents kept, sources renumbered; different images or overlaps
    // refused.
    Overlay menus, movies, joined;
    check(parse(overlay_file(4096, {{100, {1}, 0}}), menus, error), "a version 1 overlay to join");
    check(parse(v2, movies, error), "a version 2 overlay to join");
    check(merge({menus, movies}, joined, error), "two overlays of one image join");
    check(joined.records.size() == 2 && joined.extents.size() == 2 && joined.sources.size() == 1, "the joined contents");
    Overlay second_source;
    check(parse(overlay_file_v2(4096, {}, {{"y", 50}}, {{8192, 10, 0, 0}}), second_source, error), "an overlay with another source");
    check(merge({movies, second_source}, joined, error) && joined.sources.size() == 2 && joined.extents.back().source == 1,
          "a joined overlay's sources are renumbered");
    Overlay other_image;
    check(parse(overlay_file(5000, {{0, {1}, 0}}), other_image, error), "an overlay of another image");
    check(!merge({menus, other_image}, joined, error), "overlays of images of different sizes are refused");
    check(!merge({movies, movies}, joined, error), "overlapping overlays are refused");

    if (g_failures) return 1;
    std::puts("disc overlay: all checks passed");
    return 0;
}
