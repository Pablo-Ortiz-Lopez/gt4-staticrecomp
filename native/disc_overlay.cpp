// Fork: byte ranges laid over the disc image as it is read, and data of other discs added after it. See
// disc_overlay.hpp.

#include "disc_overlay.hpp"

#include "ps2/disc.hpp"
#include "ps2/system.hpp"

#include <cstdio>
#include <cstdlib>
#include <memory>
#include <mutex>

namespace gt4::disc_overlay {

namespace {

void log(const std::string &text) { std::fprintf(stderr, "[disc-overlay] %s\n", text.c_str()); }

bool read_file(const std::string &path, std::vector<std::uint8_t> &out) {
    std::FILE *f = std::fopen(path.c_str(), "rb");
    if (!f) return false;
    std::uint8_t buffer[65536];
    for (std::size_t n; (n = std::fread(buffer, 1, sizeof buffer, f)) > 0;) out.insert(out.end(), buffer, buffer + n);
    std::fclose(f);
    return true;
}

std::uint64_t file_size(std::FILE *file) {
    _fseeki64(file, 0, SEEK_END);
    return static_cast<std::uint64_t>(_ftelli64(file));
}

bool hash_matches(std::FILE *file, std::uint64_t offset, std::size_t length, std::uint64_t expected) {
    std::vector<std::uint8_t> bytes(length);
    _fseeki64(file, static_cast<long long>(offset), SEEK_SET);
    return std::fread(bytes.data(), 1, length, file) == length && fnv1a64(bytes.data(), length) == expected;
}

// The paths in every GT4_DISC_OVERLAY* variable, sorted by variable name so the order does not depend on the
// environment block.
std::vector<std::pair<std::string, std::string>> overlay_variables() {
    std::vector<std::pair<std::string, std::string>> found;
    for (char **entry = _environ; entry && *entry; ++entry) {
        const std::string text = *entry;
        const auto equals = text.find('=');
        if (equals == std::string::npos || text.rfind("GT4_DISC_OVERLAY", 0) != 0) continue;
        const std::string value = text.substr(equals + 1);
        if (!value.empty()) found.emplace_back(text.substr(0, equals), value);
    }
    std::sort(found.begin(), found.end());
    return found;
}

}  // namespace

void install() {
    static bool installed = false;
    if (installed) return;
    installed = true;
    const auto variables = overlay_variables();
    if (variables.empty()) return;
    const std::string disc_path = ps2::g_options.disc_path;
    if (disc_path.empty()) {
        log("no disc image to lay the overlays over");
        return;
    }
    std::vector<Overlay> overlays;
    for (const auto &[name, path] : variables) {
        std::vector<std::uint8_t> file;
        Overlay overlay;
        std::string error;
        if (!read_file(path, file)) {
            log(name + ": cannot read " + path + "; the disc is read as it is");
            return;
        }
        if (!parse(file, overlay, error)) {
            log(name + ": " + path + ": " + error + "; the disc is read as it is");
            return;
        }
        overlays.push_back(std::move(overlay));
    }
    auto overlay = std::make_shared<Overlay>();
    std::string error;
    if (!merge(overlays, *overlay, error)) {
        log(error + "; the disc is read as it is");
        return;
    }
    std::FILE *image = std::fopen(disc_path.c_str(), "rb");
    if (!image) {
        log("cannot open " + disc_path);
        return;
    }
    const std::uint64_t size = file_size(image);
    if (size != overlay->disc_size) {
        log("the overlays are for an image of " + std::to_string(overlay->disc_size) + " bytes, this one has " +
            std::to_string(size) + "; the disc is read as it is");
        std::fclose(image);
        return;
    }
    for (const Record &record : overlay->records)
        if (!hash_matches(image, record.offset, record.bytes.size(), record.original_hash)) {
            log("the image differs at byte " + std::to_string(record.offset) + "; the disc is read as it is");
            std::fclose(image);
            return;
        }
    std::vector<std::FILE *> sources;
    for (const Source &source : overlay->sources) {
        std::FILE *file = std::fopen(source.path.c_str(), "rb");
        const bool good = file && file_size(file) == source.size &&
                          hash_matches(file, source.check_offset, source.check_length, source.check_hash);
        if (!good) {
            log("the disc image " + source.path + (file ? " is not the one the overlay was made from" : " cannot be opened") +
                "; the disc is read as it is");
            if (file) std::fclose(file);
            for (std::FILE *open : sources) std::fclose(open);
            std::fclose(image);
            return;
        }
        sources.push_back(file);
    }
    auto lock = std::make_shared<std::mutex>();
    const auto read_image = [image](std::uint64_t offset, std::uint8_t *out, std::size_t bytes) {
        _fseeki64(image, static_cast<long long>(offset), SEEK_SET);
        return std::fread(out, 1, bytes, image);
    };
    const auto read_source = [sources](std::uint32_t index, std::uint64_t offset, std::uint8_t *out, std::size_t bytes) {
        _fseeki64(sources[index], static_cast<long long>(offset), SEEK_SET);
        return std::fread(out, 1, bytes, sources[index]);
    };
    const bool opened = ps2::disc::open(disc_path, overlay->read_size(), [=](std::uint64_t offset, void *out, std::size_t bytes) {
        std::lock_guard<std::mutex> guard(*lock);
        return read(*overlay, offset, static_cast<std::uint8_t *>(out), bytes, read_image, read_source);
    });
    if (opened) {
        // The runtime's boot opens ps2::g_options.disc_path itself; with it empty it keeps the disc opened here.
        ps2::g_options.disc_path.clear();
    }
    log(std::string(opened ? "laid " : "could not lay ") + std::to_string(overlay->records.size()) + " range(s) and " +
        std::to_string(overlay->extents.size()) + " added extent(s) from " + std::to_string(variables.size()) +
        " overlay(s) over the disc (" + std::to_string(overlay->read_size() / 2048) + " sectors)");
}

}  // namespace gt4::disc_overlay
