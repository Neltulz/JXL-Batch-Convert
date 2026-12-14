// Headless JPEG XR decoding through the Windows Imaging Component.
// Pixels travel as float32 PFM, never through an integer HDR intermediate.
#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>
#include <cstdio>
#include <cmath>
#include <stdexcept>
#include <vector>
#include <algorithm>
using Microsoft::WRL::ComPtr;
static void check(HRESULT hr) {
  if (FAILED(hr)) throw std::runtime_error("Windows JPEG XR decoder failed (unsupported or invalid image).");
}
int wmain(int argc, wchar_t** argv) {
  try {
    const bool preview = argc == 5 && wcscmp(argv[4], L"--preview") == 0;
    if (argc != 2 && argc != 4 && !preview) throw std::runtime_error("Usage: jxr-decode INPUT [OUTPUT OUTPUT.icc [--preview]]");
    check(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
    ComPtr<IWICImagingFactory> factory;
    check(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory)));
    ComPtr<IWICBitmapDecoder> decoder;
    check(factory->CreateDecoderFromFilename(argv[1], nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, &decoder));
    GUID container; check(decoder->GetContainerFormat(&container));
    if (container != GUID_ContainerFormatWmp) throw std::runtime_error("Input is not JPEG XR.");
    UINT frames; check(decoder->GetFrameCount(&frames));
    if (frames != 1) throw std::runtime_error("Multi-frame JPEG XR is unsupported; no frames were discarded.");
    ComPtr<IWICBitmapFrameDecode> frame; check(decoder->GetFrame(0, &frame));
    UINT width, height; check(frame->GetSize(&width, &height));
    if (!width || !height || width > 65535 || height > 65535 || uint64_t(width) * height > 268435456)
      throw std::runtime_error("JPEG XR dimensions exceed the decoder safety limit.");
    GUID format; check(frame->GetPixelFormat(&format));
    ComPtr<IWICComponentInfo> component; check(factory->CreateComponentInfo(format, &component));
    ComPtr<IWICPixelFormatInfo2> pixel; check(component.As(&pixel));
    BOOL hasAlpha = FALSE; check(pixel->SupportsTransparency(&hasAlpha));
    UINT bits, channels; check(pixel->GetBitsPerPixel(&bits)); check(pixel->GetChannelCount(&channels));
    UINT depth = 0;
    for (UINT channel = 0; channel < channels; ++channel) {
      UINT size = 0; check(pixel->GetChannelMask(channel, 0, nullptr, &size));
      std::vector<BYTE> mask(size); check(pixel->GetChannelMask(channel, size, mask.data(), &size));
      UINT used = 0;
      for (BYTE byte : mask) for (; byte; byte >>= 1) used += byte & 1;
      depth = (std::max)(depth, used);
    }
    WICPixelFormatNumericRepresentation numeric; check(pixel->GetNumericRepresentation(&numeric));
    const bool linear = numeric == WICPixelFormatNumericRepresentationFloat || numeric == WICPixelFormatNumericRepresentationFixed;
    if (!linear && depth > 16) throw std::runtime_error("Integer JPEG XR above 16 bits per channel is unsupported; precision was not reduced.");
    // Only RGB/gray inputs are supported: CMYK needs an explicit color transform.
    if (format == GUID_WICPixelFormat32bppCMYK || format == GUID_WICPixelFormat64bppCMYK || channels > 4)
      throw std::runtime_error("CMYK/multichannel JPEG XR is unsupported.");
    UINT count = 0; check(frame->GetColorContexts(0, nullptr, &count));
    std::vector<BYTE> profile;
    if (count) {
      std::vector<ComPtr<IWICColorContext>> contexts(count);
      std::vector<IWICColorContext*> pointers;
      for (auto& context : contexts) { check(factory->CreateColorContext(&context)); pointers.push_back(context.Get()); }
      check(frame->GetColorContexts(count, pointers.data(), &count));
      for (auto& context : contexts) {
        WICColorContextType type; check(context->GetType(&type));
        if (type == WICColorContextProfile) {
          UINT size = 0; check(context->GetProfileBytes(0, nullptr, &size));
          if (size > 16 * 1024 * 1024) throw std::runtime_error("JPEG XR color profile is too large.");
          profile.resize(size); check(context->GetProfileBytes(size, profile.data(), &size)); break;
        }
        if (type == WICColorContextExifColorSpace) {
          UINT space; check(context->GetExifColorSpace(&space));
          if (space != 1) throw std::runtime_error("JPEG XR has an unsupported EXIF color space.");
        }
      }
    }
    printf("{\"width\":%u,\"height\":%u,\"bitDepth\":%u,\"linear\":%s,\"hasIcc\":%s}\n", width, height, depth, linear ? "true" : "false", profile.empty() ? "false" : "true");
    if (argc == 2) return 0;
    ComPtr<IWICBitmapSource> source = frame;
    if (preview && (width > 192 || height > 192)) {
      const double scale = 192.0 / (std::max)(width, height);
      const UINT targetWidth = (std::max)(1u, UINT(width * scale));
      const UINT targetHeight = (std::max)(1u, UINT(height * scale));
      // JPEG XR supports decoding at reduced resolutions. Request that before
      // the final resize, so a thumbnail never needs a full-size PFM/JXL.
      ComPtr<IWICBitmapSourceTransform> transform;
      if (SUCCEEDED(frame.As(&transform))) {
        UINT reducedWidth = targetWidth, reducedHeight = targetHeight;
        GUID reducedFormat = format;
        if (SUCCEEDED(transform->GetClosestSize(&reducedWidth, &reducedHeight)) &&
            SUCCEEDED(transform->GetClosestPixelFormat(&reducedFormat)) && reducedFormat == format &&
            reducedWidth <= width && reducedHeight <= height && uint64_t(reducedWidth) * reducedHeight <= 1048576) {
          const UINT stride = (reducedWidth * bits + 7) / 8;
          std::vector<BYTE> data(size_t(stride) * reducedHeight);
          if (SUCCEEDED(transform->CopyPixels(nullptr, reducedWidth, reducedHeight, &reducedFormat,
                WICBitmapTransformRotate0, stride, UINT(data.size()), data.data()))) {
            ComPtr<IWICBitmap> bitmap;
            check(factory->CreateBitmapFromMemory(reducedWidth, reducedHeight, reducedFormat, stride, UINT(data.size()), data.data(), &bitmap));
            source = bitmap;
          }
        }
      }
      // Convert before scaling: the scaler must see float samples for HDR,
      // rather than a fixed-point format that might be quantized internally.
      ComPtr<IWICFormatConverter> previewPixels; check(factory->CreateFormatConverter(&previewPixels));
      check(previewPixels->Initialize(source.Get(), linear ? GUID_WICPixelFormat128bppRGBAFloat : GUID_WICPixelFormat64bppRGBA,
        WICBitmapDitherTypeNone, nullptr, 0, WICBitmapPaletteTypeCustom));
      ComPtr<IWICBitmapScaler> scaler; check(factory->CreateBitmapScaler(&scaler));
      check(scaler->Initialize(previewPixels.Get(), targetWidth, targetHeight, WICBitmapInterpolationModeFant));
      source = scaler;
      width = targetWidth; height = targetHeight;
    }
    if (!linear) {
      // Integer sources keep alpha and native precision in a 16-bit PNG.
      ComPtr<IWICStream> stream; check(factory->CreateStream(&stream));
      check(stream->InitializeFromFilename(argv[2], GENERIC_WRITE));
      ComPtr<IWICBitmapEncoder> encoder; check(factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, &encoder));
      check(encoder->Initialize(stream.Get(), WICBitmapEncoderNoCache));
      ComPtr<IWICBitmapFrameEncode> target; check(encoder->CreateNewFrame(&target, nullptr));
      check(target->Initialize(nullptr)); check(target->SetSize(width, height));
      GUID targetFormat = GUID_WICPixelFormat64bppRGBA;
      check(target->SetPixelFormat(&targetFormat));
      if (targetFormat != GUID_WICPixelFormat64bppRGBA) throw std::runtime_error("PNG encoder did not retain 16-bit RGBA.");
      if (!profile.empty()) {
        ComPtr<IWICColorContext> context; check(factory->CreateColorContext(&context));
        check(context->InitializeFromMemory(profile.data(), UINT(profile.size())));
        IWICColorContext* pointer = context.Get(); check(target->SetColorContexts(1, &pointer));
      }
      check(target->WriteSource(source.Get(), nullptr)); check(target->Commit()); check(encoder->Commit());
      return 0;
    }
    ComPtr<IWICFormatConverter> converted; check(factory->CreateFormatConverter(&converted));
    check(converted->Initialize(source.Get(), GUID_WICPixelFormat128bppRGBAFloat, WICBitmapDitherTypeNone, nullptr, 0, WICBitmapPaletteTypeCustom));
    FILE* output = nullptr; _wfopen_s(&output, argv[2], L"wb");
    if (!output) throw std::runtime_error("Cannot create JPEG XR intermediate.");
    try {
      fprintf(output, "PF\n%u %u\n-1.0\n", width, height);
      std::vector<float> rgba(size_t(width) * 4), rgb(size_t(width) * 3);
      for (UINT row = height; row-- > 0;) {
        WICRect rect{0, int(row), int(width), 1};
        check(converted->CopyPixels(&rect, width * 16, width * 16, reinterpret_cast<BYTE*>(rgba.data())));
        for (UINT x = 0; x < width; ++x) {
          if (hasAlpha && (!std::isfinite(rgba[x * 4 + 3]) || std::abs(rgba[x * 4 + 3] - 1.0f) > (preview ? 0.000001f : 0.0f)))
            throw std::runtime_error("Transparent JPEG XR is unsupported; alpha was not discarded.");
          for (UINT c = 0; c < 3; ++c) {
            float value = rgba[x * 4 + c];
            if (!std::isfinite(value)) throw std::runtime_error("JPEG XR contains non-finite samples.");
            rgb[x * 3 + c] = value;
          }
        }
        if (fwrite(rgb.data(), sizeof(float), rgb.size(), output) != rgb.size()) throw std::runtime_error("Cannot write JPEG XR intermediate.");
      }
      if (fclose(output)) { output = nullptr; throw std::runtime_error("Cannot finish JPEG XR intermediate."); } output = nullptr;
    } catch (...) { if (output) fclose(output); throw; }
    if (!profile.empty()) {
      FILE* icc = nullptr; _wfopen_s(&icc, argv[3], L"wb");
      if (!icc) throw std::runtime_error("Cannot create JPEG XR color profile.");
      const bool written = fwrite(profile.data(), 1, profile.size(), icc) == profile.size();
      const int closed = fclose(icc);
      if (!written || closed) throw std::runtime_error("Cannot write JPEG XR color profile.");
    }
    return 0;
  } catch (const std::exception& error) { fprintf(stderr, "%s\n", error.what()); return 1; }
}
