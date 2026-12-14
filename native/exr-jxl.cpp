#include "exr-jxl.h"
#include <jxl/encode.h>
#include <jxl/decode.h>
#include <jxl/color_encoding.h>
#include <algorithm>
#include <cstdio>
#include <cmath>
#include <memory>
#include <stdexcept>
#include <string>
#include <cstring>
#include <io.h>
#include <fcntl.h>

namespace {
void require(bool success, const char* message) {
  if (!success) throw std::runtime_error(message);
}
using File = std::unique_ptr<FILE, decltype(&std::fclose)>;
using Encoder = std::unique_ptr<JxlEncoder, decltype(&JxlEncoderDestroy)>;
using Decoder = std::unique_ptr<JxlDecoder, decltype(&JxlDecoderDestroy)>;
}

static void encode_float_jxl(const wchar_t* path, uint32_t width, uint32_t height,
                     const std::vector<float>& rgba, const std::string& color_space,
                     std::vector<uint8_t>* memory, size_t max_bytes, bool alpha) {
  const JxlPixelFormat format{alpha ? 4u : 3u, JXL_TYPE_FLOAT, JXL_NATIVE_ENDIAN, 0};
  Encoder encoder(JxlEncoderCreate(nullptr), JxlEncoderDestroy);
  require(!!encoder, "Cannot allocate EXR float encoder.");
  require(JxlEncoderSetCodestreamLevel(encoder.get(), 10) == JXL_ENC_SUCCESS,
          "Cannot configure floating-point JXL codestream level.");
  JxlBasicInfo info;
  JxlEncoderInitBasicInfo(&info);
  info.xsize = width;
  info.ysize = height;
  info.bits_per_sample = 32;
  info.exponent_bits_per_sample = 8;
  info.num_color_channels = 3;
  info.num_extra_channels = alpha ? 1 : 0;
  if (alpha) { info.alpha_bits = 32; info.alpha_exponent_bits = 8; info.alpha_premultiplied = JXL_TRUE; }
  info.uses_original_profile = JXL_TRUE;
  info.intensity_target = 80;
  require(JxlEncoderSetBasicInfo(encoder.get(), &info) == JXL_ENC_SUCCESS,
          "Cannot set EXR floating-point image information.");
  JxlColorEncoding color;
  JxlColorEncodingSetToLinearSRGB(&color, JXL_FALSE);
  if (color_space == "acescg") {
    color.white_point = JXL_WHITE_POINT_CUSTOM;
    color.white_point_xy[0] = 0.32168; color.white_point_xy[1] = 0.33767;
    color.primaries = JXL_PRIMARIES_CUSTOM;
    color.primaries_red_xy[0] = 0.713; color.primaries_red_xy[1] = 0.293;
    color.primaries_green_xy[0] = 0.165; color.primaries_green_xy[1] = 0.830;
    color.primaries_blue_xy[0] = 0.128; color.primaries_blue_xy[1] = 0.044;
  } else if (color_space == "linear-rec2020") color.primaries = JXL_PRIMARIES_2100;
  else if (color_space == "linear-p3") color.primaries = JXL_PRIMARIES_P3;
  else require(color_space == "linear-srgb", "Unsupported EXR float intermediate color encoding.");
  require(JxlEncoderSetColorEncoding(encoder.get(), &color) == JXL_ENC_SUCCESS,
          "Cannot set EXR linear RGB color encoding.");
  auto* frame = JxlEncoderFrameSettingsCreate(encoder.get(), nullptr);
  require(frame && JxlEncoderSetFrameLossless(frame, JXL_TRUE) == JXL_ENC_SUCCESS &&
          JxlEncoderFrameSettingsSetOption(frame, JXL_ENC_FRAME_SETTING_EFFORT, 4) == JXL_ENC_SUCCESS &&
          JxlEncoderFrameSettingsSetOption(frame, JXL_ENC_FRAME_SETTING_MODULAR_COLOR_SPACE, 0) == JXL_ENC_SUCCESS &&
          JxlEncoderFrameSettingsSetOption(frame, JXL_ENC_FRAME_SETTING_MODULAR_PREDICTOR, 0) == JXL_ENC_SUCCESS &&
          JxlEncoderFrameSettingsSetOption(frame, JXL_ENC_FRAME_SETTING_PALETTE_COLORS, 0) == JXL_ENC_SUCCESS &&
          JxlEncoderFrameSettingsSetFloatOption(frame, JXL_ENC_FRAME_SETTING_MODULAR_MA_TREE_LEARNING_PERCENT, 0) == JXL_ENC_SUCCESS &&
          JxlEncoderFrameSettingsSetOption(frame, JXL_ENC_FRAME_SETTING_KEEP_INVISIBLE, 1) == JXL_ENC_SUCCESS,
          "Cannot configure lossless EXR float intermediate.");
  require(JxlEncoderAddImageFrame(frame, &format, rgba.data(), rgba.size() * sizeof(float)) == JXL_ENC_SUCCESS,
          "Cannot encode EXR floating-point RGBA.");
  JxlEncoderCloseInput(encoder.get());
  File output(memory ? nullptr : _wfopen(path, L"wbx"), std::fclose);
  require(memory || !!output, "Cannot create EXR float intermediate.");
  std::vector<uint8_t> buffer(256 * 1024);
  JxlEncoderStatus status;
  do {
    uint8_t* next = buffer.data();
    size_t available = buffer.size();
    status = JxlEncoderProcessOutput(encoder.get(), &next, &available);
    if (status != JXL_ENC_SUCCESS && status != JXL_ENC_NEED_MORE_OUTPUT)
      throw std::runtime_error("EXR float intermediate encoding failed (libjxl error " +
                               std::to_string(JxlEncoderGetError(encoder.get())) + ").");
    const size_t count = buffer.size() - available;
    if (memory) {
      require(memory->size() <= max_bytes && count <= max_bytes - memory->size(), "EXR float intermediate exceeds stdout limit.");
      memory->insert(memory->end(), buffer.begin(), buffer.begin() + count);
    } else require(std::fwrite(buffer.data(), 1, count, output.get()) == count,
                   "Cannot write EXR float intermediate.");
  } while (status == JXL_ENC_NEED_MORE_OUTPUT);
  if (!memory) require(std::fflush(output.get()) == 0, "Cannot flush EXR float intermediate.");
}

void write_float_jxl(const wchar_t* path, uint32_t width, uint32_t height,
                     const std::vector<float>& rgba, const std::string& color_space) {
  encode_float_jxl(path, width, height, rgba, color_space, nullptr, 0, true);
}

static void verify_float_jxl_bytes(const std::vector<uint8_t>& bytes, uint32_t width, uint32_t height,
                      const std::vector<float>& rgba, bool exact_rgb, bool exact_alpha, bool alpha) {
  const JxlPixelFormat format{alpha ? 4u : 3u, JXL_TYPE_FLOAT, JXL_NATIVE_ENDIAN, 0};
  Decoder decoder(JxlDecoderCreate(nullptr), JxlDecoderDestroy);
  require(!!decoder && JxlDecoderSubscribeEvents(decoder.get(), JXL_DEC_BASIC_INFO | JXL_DEC_FULL_IMAGE) == JXL_DEC_SUCCESS,
          "Cannot configure EXR JXL verification.");
  require(JxlDecoderSetUnpremultiplyAlpha(decoder.get(), JXL_FALSE) == JXL_DEC_SUCCESS,
          "Cannot preserve EXR associated alpha during verification.");
  require(JxlDecoderSetKeepOrientation(decoder.get(), JXL_TRUE) == JXL_DEC_SUCCESS,
          "Cannot preserve EXR orientation during verification.");
  require(JxlDecoderSetInput(decoder.get(), bytes.data(), bytes.size()) == JXL_DEC_SUCCESS,
          "Cannot read EXR JXL verification input.");
  JxlDecoderCloseInput(decoder.get());
  std::vector<float> decoded;
  bool saw_info = false, saw_image = false;
  while (true) {
    const auto status = JxlDecoderProcessInput(decoder.get());
    if (status == JXL_DEC_BASIC_INFO) {
      JxlBasicInfo info;
      require(JxlDecoderGetBasicInfo(decoder.get(), &info) == JXL_DEC_SUCCESS &&
              info.xsize == width && info.ysize == height && info.num_color_channels == 3 &&
              info.bits_per_sample == 32 && info.exponent_bits_per_sample == 8 &&
              (alpha ? (info.num_extra_channels == 1 && info.alpha_bits == 32 &&
              info.alpha_exponent_bits == 8 && info.alpha_premultiplied) : info.num_extra_channels == 0) && !info.have_animation,
              "EXR JXL floating-point RGBA or associated alpha was not preserved.");
      saw_info = true;
    } else if (status == JXL_DEC_NEED_IMAGE_OUT_BUFFER) {
      size_t size = 0;
      require(saw_info && JxlDecoderImageOutBufferSize(decoder.get(), &format, &size) == JXL_DEC_SUCCESS &&
              size == rgba.size() * sizeof(float), "Invalid EXR JXL decoded size.");
      decoded.resize(rgba.size());
      require(JxlDecoderSetImageOutBuffer(decoder.get(), &format, decoded.data(), size) == JXL_DEC_SUCCESS,
              "Cannot decode EXR JXL pixels.");
    } else if (status == JXL_DEC_FULL_IMAGE) {
      require(!saw_image, "EXR JXL has unexpected additional frames.");
      saw_image = true;
      for (size_t i = 0; i < decoded.size(); ++i) {
        require(std::isfinite(decoded[i]), "EXR JXL contains non-finite samples.");
        if (alpha && i % 4 == 3)
          require(decoded[i] >= 0 && decoded[i] <= 1, "EXR JXL alpha is outside the range 0 to 1.");
        if ((alpha && i % 4 == 3 ? exact_alpha : exact_rgb) &&
            std::memcmp(&decoded[i], &rgba[i], sizeof(float)) != 0)
          throw std::runtime_error(alpha && i % 4 == 3 ? "EXR alpha samples changed during encoding." :
                                             "EXR RGB samples changed during lossless encoding.");
      }
    } else if (status == JXL_DEC_SUCCESS) {
      require(saw_info && saw_image, "EXR JXL verification was incomplete.");
      return;
    } else {
      throw std::runtime_error("EXR JXL verification decode failed.");
    }
  }
}

void verify_float_jxl(const wchar_t* path, uint32_t width, uint32_t height,
                      const std::vector<float>& rgba, bool exact_rgb, bool exact_alpha) {
  File input(_wfopen(path, L"rb"), std::fclose);
  require(!!input, "Cannot read EXR JXL verification input.");
  require(_fseeki64(input.get(), 0, SEEK_END) == 0, "Cannot inspect EXR JXL size.");
  const auto length = _ftelli64(input.get());
  require(length > 0 && static_cast<uint64_t>(length) <= SIZE_MAX, "Invalid EXR JXL size.");
  require(_fseeki64(input.get(), 0, SEEK_SET) == 0, "Cannot seek EXR JXL.");
  std::vector<uint8_t> bytes(static_cast<size_t>(length));
  require(std::fread(bytes.data(), 1, bytes.size(), input.get()) == bytes.size(), "Truncated EXR JXL.");
  verify_float_jxl_bytes(bytes, width, height, rgba, exact_rgb, exact_alpha, true);
}

void write_float_jxl_stdout(uint32_t width, uint32_t height,
                            const std::vector<float>& rgba, const std::string& color_space,
                            size_t max_bytes) {
  require(max_bytes > 0 && max_bytes <= 16 * 1024 * 1024, "Invalid EXR stdout byte limit.");
  std::vector<uint8_t> bytes;
  encode_float_jxl(nullptr, width, height, rgba, color_space, &bytes, max_bytes, true);
  verify_float_jxl_bytes(bytes, width, height, rgba, true, true, true);
  require(_setmode(_fileno(stdout), _O_BINARY) != -1, "Cannot set binary stdout.");
  require(std::fwrite(bytes.data(), 1, bytes.size(), stdout) == bytes.size(), "Cannot write EXR stdout.");
  require(std::fflush(stdout) == 0, "Cannot flush EXR stdout.");
}

void write_float_rgb_jxl_stdout(uint32_t width, uint32_t height,
                                const std::vector<float>& rgb, const std::string& color_space,
                                size_t max_bytes) {
  require(max_bytes > 0 && max_bytes <= 16 * 1024 * 1024, "Invalid EXR stdout byte limit.");
  std::vector<uint8_t> bytes;
  encode_float_jxl(nullptr, width, height, rgb, color_space, &bytes, max_bytes, false);
  verify_float_jxl_bytes(bytes, width, height, rgb, true, false, false);
  require(_setmode(_fileno(stdout), _O_BINARY) != -1, "Cannot set binary stdout.");
  require(std::fwrite(bytes.data(), 1, bytes.size(), stdout) == bytes.size(), "Cannot write EXR stdout.");
  require(std::fflush(stdout) == 0, "Cannot flush EXR stdout.");
}
