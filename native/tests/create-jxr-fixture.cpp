// Disposable WIC fixture generator. Never included in the application bundle.
#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>
#include <vector>
#include <cstdlib>
using Microsoft::WRL::ComPtr;
static void check(HRESULT result) { if (FAILED(result)) std::exit(2); }
int wmain(int argc, wchar_t** argv) {
  if (argc != 4) return 2;
  UINT width = _wtoi(argv[2]), height = _wtoi(argv[3]);
  if (!width || !height || uint64_t(width)*height > 9000000) return 2;
  check(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
  ComPtr<IWICImagingFactory> factory;
  check(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory)));
  ComPtr<IWICStream> stream; check(factory->CreateStream(&stream));
  check(stream->InitializeFromFilename(argv[1], GENERIC_WRITE));
  ComPtr<IWICBitmapEncoder> encoder; check(factory->CreateEncoder(GUID_ContainerFormatWmp, nullptr, &encoder));
  check(encoder->Initialize(stream.Get(), WICBitmapEncoderNoCache));
  ComPtr<IWICBitmapFrameEncode> frame; ComPtr<IPropertyBag2> properties;
  check(encoder->CreateNewFrame(&frame, &properties));
  check(frame->Initialize(properties.Get())); check(frame->SetSize(width, height));
  GUID format = GUID_WICPixelFormat24bppRGB; check(frame->SetPixelFormat(&format));
  if (format != GUID_WICPixelFormat24bppRGB) return 2;
  std::vector<unsigned char> pixels(size_t(width)*height*3);
  for (UINT y=0; y<height; ++y) for (UINT x=0; x<width; ++x) {
    const size_t i=(size_t(y)*width+x)*3;
    pixels[i]=static_cast<unsigned char>(x/9); pixels[i+1]=static_cast<unsigned char>(y/7); pixels[i+2]=static_cast<unsigned char>((x+y)/13);
  }
  check(frame->WritePixels(height, width*3, static_cast<UINT>(pixels.size()), pixels.data()));
  check(frame->Commit()); check(encoder->Commit());
  return 0;
}
