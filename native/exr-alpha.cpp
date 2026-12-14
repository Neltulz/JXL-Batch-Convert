#include <OpenEXR/ImfInputFile.h>
#include <OpenEXR/ImfFrameBuffer.h>
#include <OpenEXR/ImfHeader.h>
#include <OpenEXR/ImfChannelList.h>
#include <OpenEXR/ImfIO.h>
#include <windows.h>
#include <cstdio>
#include <stdexcept>
#include <vector>
#include <cstdint>
#include <cmath>
#include <string>
#include <limits>
#include <cctype>
#include "exr-jxl.h"

class WideInput : public OPENEXR_IMF_NAMESPACE::IStream {
  HANDLE file = INVALID_HANDLE_VALUE;
  int64_t length = 0;
public:
  explicit WideInput(const wchar_t* path) : IStream("EXR input") {
    file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (file == INVALID_HANDLE_VALUE) throw std::runtime_error("Cannot open EXR source.");
    LARGE_INTEGER s;
    if (!GetFileSizeEx(file, &s)) { CloseHandle(file); file = INVALID_HANDLE_VALUE; throw std::runtime_error("Cannot inspect EXR source."); }
    length = s.QuadPart;
  }
  ~WideInput() override { if (file != INVALID_HANDLE_VALUE) CloseHandle(file); }
  bool read(char* dst, int count) override {
    DWORD got = 0;
    if (count < 0 || !ReadFile(file, dst, static_cast<DWORD>(count), &got, nullptr) || got != static_cast<DWORD>(count))
      throw std::runtime_error("Truncated EXR source.");
    return tellg() < static_cast<uint64_t>(length);
  }
  uint64_t tellg() override { LARGE_INTEGER zero{}, pos; if (!SetFilePointerEx(file, zero, &pos, FILE_CURRENT)) throw std::runtime_error("EXR read failed."); return pos.QuadPart; }
  void seekg(uint64_t offset) override { LARGE_INTEGER pos; pos.QuadPart = offset; if (!SetFilePointerEx(file, pos, nullptr, FILE_BEGIN)) throw std::runtime_error("EXR seek failed."); }
  int64_t size() override { return length; }
};

int wmain(int argc, wchar_t** argv) {
  try {
    if (argc < 2) throw std::runtime_error("Expected one EXR source path.");
    std::string prefix;
    std::string color_space = "linear-srgb";
    const wchar_t* output = nullptr;
    const wchar_t* verify = nullptr;
    bool exact_rgb = false, exact_alpha = true, single_channel = false, stdout_jxl = false, stdout_rgb = false;
    for (int i = 2; i < argc; ++i) {
      const std::wstring option(argv[i]);
      if (option == L"--layer" && i + 1 < argc) {
        const std::wstring layer(argv[++i]);
        for (wchar_t value : layer)
          if (value < 32 || value > 126 || value == L',' || value == L'{' || value == L'}' || value == L'=')
            throw std::runtime_error("Unsupported EXR layer name.");
        prefix.clear();
        for (wchar_t value : layer) prefix.push_back(static_cast<char>(value));
        if (!prefix.empty()) prefix += '.';
      } else if (option == L"--color" && i + 1 < argc) {
        color_space.clear();
        for (wchar_t value : std::wstring(argv[++i])) {
          if (value < 32 || value > 126) throw std::runtime_error("Invalid EXR color encoding.");
          color_space.push_back(static_cast<char>(value));
        }
      } else if (option == L"--output-jxl" && i + 1 < argc) output = argv[++i];
      else if (option == L"--stdout-jxl") stdout_jxl = true;
      else if (option == L"--stdout-rgb-jxl") stdout_rgb = true;
      else if (option == L"--verify-jxl" && i + 1 < argc) verify = argv[++i];
      else if (option == L"--exact-rgb") exact_rgb = true;
      else if (option == L"--lossy-alpha") exact_alpha = false;
      else if (option == L"--single-channel") single_channel = true;
      else throw std::runtime_error("Invalid EXR helper option.");
    }
    WideInput input(argv[1]);
    OPENEXR_IMF_NAMESPACE::InputFile image(input, 1);
    const auto& header = image.header();
    const auto& box = header.dataWindow();
    const auto* alpha = header.channels().findChannel((prefix + "A").c_str());
    if (alpha) {
      for (auto attribute = header.begin(); attribute != header.end(); ++attribute) {
        std::string name(attribute.name());
        for (char& value : name) value = static_cast<char>(std::tolower(static_cast<unsigned char>(value)));
        if (name.find("alpha") != std::string::npos || name.find("premult") != std::string::npos ||
            name.find("unassociated") != std::string::npos)
          throw std::runtime_error("EXR alpha association metadata is unsupported; associated alpha cannot be assumed.");
      }
    }
    if (box.min.x != 0 || box.min.y != 0 || box.max.x < 0 || box.max.y < 0 || box.max.x >= 33554432)
      throw std::runtime_error("Unsupported EXR geometry.");
    const char* names[] = {"R", "G", "B", "A"};
    std::vector<float> rows[4];
    OPENEXR_IMF_NAMESPACE::FrameBuffer frame;
    for (int i = 0; i < 4; ++i) {
      if (single_channel && i > 0) continue;
      const auto name = prefix + names[i];
      const auto* channel = header.channels().findChannel(name.c_str());
      if (!channel && i == 3) continue;
      if (!channel || channel->xSampling != 1 || channel->ySampling != 1 ||
          (channel->type != OPENEXR_IMF_NAMESPACE::HALF && channel->type != OPENEXR_IMF_NAMESPACE::FLOAT))
        throw std::runtime_error("Unsupported EXR channel geometry or type.");
      rows[i].resize(static_cast<size_t>(box.max.x) + 1);
      frame.insert(name, OPENEXR_IMF_NAMESPACE::Slice(OPENEXR_IMF_NAMESPACE::FLOAT,
        reinterpret_cast<char*>(rows[i].data()), sizeof(float), 0));
    }
    image.setFrameBuffer(frame);
    const auto width = static_cast<size_t>(box.max.x) + 1;
    const auto height = static_cast<size_t>(box.max.y) + 1;
    std::vector<float> rgba;
    if ((stdout_jxl || stdout_rgb) && (output || verify || (stdout_jxl && stdout_rgb))) throw std::runtime_error("Conflicting EXR output modes.");
    if (stdout_rgb && (alpha || single_channel)) throw std::runtime_error("RGB stdout requires exactly RGB without alpha.");
    if ((alpha && (output || verify || stdout_jxl)) || stdout_rgb) {
      if (width > SIZE_MAX / height / 4 / sizeof(float)) throw std::runtime_error("EXR image is too large.");
      if ((stdout_jxl || stdout_rgb) && width * height * 4 * sizeof(float) > 256ull * 1024 * 1024)
        throw std::runtime_error("EXR stdout image exceeds memory limit.");
      rgba.resize(width * height * (stdout_rgb ? 3 : 4));
    }
    bool clamped_alpha = false;
    for (int64_t y = 0; y <= box.max.y; ++y) {
      image.readPixels(static_cast<int>(y));
      for (int i = 0; i < (single_channel ? 1 : 3); ++i)
        for (float value : rows[i]) if (!std::isfinite(value)) throw std::runtime_error("EXR contains non-finite RGB samples.");
      if (alpha) for (float& value : rows[3]) {
        if (!std::isfinite(value) || value < -0.0001f || value > 1.0001f)
          throw std::runtime_error("EXR alpha must be finite and in the range 0 to 1.");
        if (value < 0 || value > 1) { value = value < 0 ? 0 : 1; clamped_alpha = true; }
      }
      if (!rgba.empty())
        for (size_t x = 0; x < width; ++x)
          for (size_t c = 0; c < (stdout_rgb ? 3u : 4u); ++c) rgba[(static_cast<size_t>(y) * width + x) * (stdout_rgb ? 3 : 4) + c] = rows[c][x];
    }
    if (output) {
      if (!alpha) throw std::runtime_error("EXR float RGBA intermediate requires alpha.");
      write_float_jxl(output, static_cast<uint32_t>(width), static_cast<uint32_t>(height), rgba, color_space);
      verify_float_jxl(output, static_cast<uint32_t>(width), static_cast<uint32_t>(height), rgba, true, true);
    }
    if (stdout_jxl) {
      if (!alpha) throw std::runtime_error("EXR float RGBA intermediate requires alpha.");
      if (clamped_alpha) throw std::runtime_error("EXR stdout mode refuses alpha that requires clamping.");
      write_float_jxl_stdout(static_cast<uint32_t>(width), static_cast<uint32_t>(height), rgba, color_space, 16 * 1024 * 1024);
    }
    if (stdout_rgb) write_float_rgb_jxl_stdout(static_cast<uint32_t>(width), static_cast<uint32_t>(height), rgba, color_space, 16 * 1024 * 1024);
    if (verify) {
      if (!alpha) throw std::runtime_error("EXR RGBA verification requires source alpha.");
      verify_float_jxl(verify, static_cast<uint32_t>(width), static_cast<uint32_t>(height), rgba, exact_rgb, exact_alpha);
    }
    if (clamped_alpha) { if (stdout_jxl) std::fputs("EXR_ALPHA_CLAMPED\n", stderr); else std::puts("EXR_ALPHA_CLAMPED"); }
    return 0;
  } catch (const std::exception& error) { std::fprintf(stderr, "%s\n", error.what()); return 1; }
}
