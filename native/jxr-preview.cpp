// Private SDR JPEG XR preview protocol. Binary PNG goes to stdout; metadata to stderr.
// A caller must hold an identity-checked read pin and impose a process memory limit.
#include <windows.h>
#include <wincodec.h>
#include <wrl/client.h>
#include <io.h>
#include <fcntl.h>
#include <cstdio>
#include <stdexcept>
#include <algorithm>
#include <cstdint>
using Microsoft::WRL::ComPtr;
static void check(HRESULT hr) { if (FAILED(hr)) throw std::runtime_error("Unsupported or invalid JPEG XR"); }
// Reject orientation and nested metadata rather than displaying an unrotated
// image as if it were correct. The caller pins the source during this read.
static void check_orientation_metadata(const wchar_t* path) {
  FILE* file = nullptr; _wfopen_s(&file, path, L"rb");
  if (!file) throw std::runtime_error("Cannot read JPEG XR metadata");
  try {
    unsigned char header[8];
    if (fread(header,1,8,file)!=8 || header[0]!='I' || header[1]!='I' || header[2]!=0xbc || header[3]!=1) throw std::runtime_error("Unsupported JPEG XR container");
    uint32_t offset = uint32_t(header[4]) | uint32_t(header[5])<<8 | uint32_t(header[6])<<16 | uint32_t(header[7])<<24;
    if (offset<8 || offset>1024*1024 || fseek(file,long(offset),SEEK_SET)) throw std::runtime_error("Unsupported JPEG XR directory");
    unsigned char count_bytes[2]; if (fread(count_bytes,1,2,file)!=2) throw std::runtime_error("Truncated JPEG XR directory");
    unsigned count=unsigned(count_bytes[0]) | unsigned(count_bytes[1])<<8;
    if (count>1024) throw std::runtime_error("JPEG XR metadata exceeds limit");
    for (unsigned i=0;i<count;i++) {
      unsigned char entry[12]; if (fread(entry,1,12,file)!=12) throw std::runtime_error("Truncated JPEG XR metadata");
      unsigned tag=unsigned(entry[0]) | unsigned(entry[1])<<8;
      if (tag==0x0112 || tag==0x8769 || tag==0x8825 || tag==0x02bc) throw std::runtime_error("JPEG XR orientation or nested metadata requires review");
    }
    unsigned char next[4]; if (fread(next,1,4,file)!=4 || next[0] || next[1] || next[2] || next[3]) throw std::runtime_error("Additional JPEG XR metadata requires review");
    fclose(file);
  } catch (...) { fclose(file); throw; }
}
int wmain(int argc, wchar_t** argv) {
 try {
  const bool profileFull = argc == 3 && wcscmp(argv[2], L"--full-icc") == 0;
  const bool full = profileFull || (argc == 3 && wcscmp(argv[2], L"--full-srgb") == 0);
  if (argc != 3 || (!full && wcscmp(argv[2], L"--assume-srgb") != 0)) throw std::runtime_error("Explicit sRGB assumption required");
  check_orientation_metadata(argv[1]);
  check(CoInitializeEx(nullptr, COINIT_MULTITHREADED));
  ComPtr<IWICImagingFactory> f; check(CoCreateInstance(CLSID_WICImagingFactory,nullptr,CLSCTX_INPROC_SERVER,IID_PPV_ARGS(&f)));
  ComPtr<IWICBitmapDecoder> decoder; check(f->CreateDecoderFromFilename(argv[1],nullptr,GENERIC_READ,WICDecodeMetadataCacheOnDemand,&decoder));
  GUID container; check(decoder->GetContainerFormat(&container)); if (container != GUID_ContainerFormatWmp) throw std::runtime_error("Not JPEG XR");
  UINT count; check(decoder->GetFrameCount(&count)); if (count != 1) throw std::runtime_error("Multiframe unsupported");
  ComPtr<IWICBitmapFrameDecode> frame; check(decoder->GetFrame(0,&frame));
  UINT w,h; check(frame->GetSize(&w,&h)); if (!w || !h || w>8192 || h>8192 || uint64_t(w)*h>16000000) throw std::runtime_error("Dimensions exceed preview limit");
  GUID format; check(frame->GetPixelFormat(&format));
  if (format != GUID_WICPixelFormat24bppRGB && format != GUID_WICPixelFormat24bppBGR && format != GUID_WICPixelFormat32bppBGR && format != GUID_WICPixelFormat32bppBGRA && format != GUID_WICPixelFormat32bppPBGRA) throw std::runtime_error("Unsupported SDR pixel format");
  if (full && (uint64_t(w)*h > 8388608 || format == GUID_WICPixelFormat32bppBGRA || format == GUID_WICPixelFormat32bppPBGRA)) throw std::runtime_error("Full decode supports only bounded opaque SDR images");
  check(frame->GetColorContexts(0,nullptr,&count));
  if (full && !profileFull && count != 0) throw std::runtime_error("Full decode does not support embedded color profiles");
  if (profileFull && count != 1) throw std::runtime_error("Full decode requires one embedded color profile");
  if (count > 1) throw std::runtime_error("Ambiguous JPEG XR color contexts");
  ComPtr<IWICBitmapSource> colorSource=frame;
  ComPtr<IWICColorContext> sourceProfile, displayProfile;
  ComPtr<IWICColorTransform> colorTransform;
  if (count == 1) {
    if (format == GUID_WICPixelFormat32bppBGRA || format == GUID_WICPixelFormat32bppPBGRA) throw std::runtime_error("Profiled JPEG XR alpha is unsupported");
    check(f->CreateColorContext(&sourceProfile));
    IWICColorContext* contexts[] = {sourceProfile.Get()}; UINT actual=0;
    check(frame->GetColorContexts(1,contexts,&actual));
    if (actual != 1) throw std::runtime_error("Ambiguous JPEG XR profile");
    WICColorContextType type; check(sourceProfile->GetType(&type));
    if (type != WICColorContextProfile) throw std::runtime_error("Unsupported JPEG XR color context");
    UINT profileSize=0; check(sourceProfile->GetProfileBytes(0,nullptr,&profileSize));
    if (!profileSize || profileSize > 1024*1024) throw std::runtime_error("Invalid JPEG XR color profile size");
    if (!profileFull) {
      check(f->CreateColorContext(&displayProfile)); check(displayProfile->InitializeFromExifColorSpace(1));
      check(f->CreateColorTransformer(&colorTransform));
      check(colorTransform->Initialize(frame.Get(),sourceProfile.Get(),displayProfile.Get(),GUID_WICPixelFormat24bppRGB));
      colorSource=colorTransform;
    }
  }
  const double scale = full ? 1.0 : (std::min)(1.0, 192.0/(std::max)(w,h));
  const UINT ow=(std::max)(1u,UINT(w*scale)), oh=(std::max)(1u,UINT(h*scale));
  ComPtr<IWICFormatConverter> converted; check(f->CreateFormatConverter(&converted));
  check(converted->Initialize(colorSource.Get(),GUID_WICPixelFormat32bppRGBA,WICBitmapDitherTypeNone,nullptr,0,WICBitmapPaletteTypeCustom));
  ComPtr<IWICBitmapScaler> scaler; check(f->CreateBitmapScaler(&scaler)); check(scaler->Initialize(converted.Get(),ow,oh,WICBitmapInterpolationModeFant));
  ComPtr<IStream> stream; check(CreateStreamOnHGlobal(nullptr,TRUE,&stream));
  ComPtr<IWICBitmapEncoder> encoder; check(f->CreateEncoder(GUID_ContainerFormatPng,nullptr,&encoder)); check(encoder->Initialize(stream.Get(),WICBitmapEncoderNoCache));
  ComPtr<IWICBitmapFrameEncode> target; check(encoder->CreateNewFrame(&target,nullptr)); check(target->Initialize(nullptr)); check(target->SetSize(ow,oh));
  GUID pngfmt=GUID_WICPixelFormat32bppBGRA; check(target->SetPixelFormat(&pngfmt)); if (pngfmt!=GUID_WICPixelFormat32bppBGRA) throw std::runtime_error("PNG format unavailable");
  if (profileFull) { IWICColorContext* contexts[] = {sourceProfile.Get()}; check(target->SetColorContexts(1,contexts)); }
  IWICBitmapSource* outputSource = full ? static_cast<IWICBitmapSource*>(converted.Get()) : static_cast<IWICBitmapSource*>(scaler.Get());
  check(target->WriteSource(outputSource,nullptr)); check(target->Commit()); check(encoder->Commit());
  STATSTG stat{}; check(stream->Stat(&stat,STATFLAG_NONAME)); if (!stat.cbSize.QuadPart || stat.cbSize.QuadPart>(full ? 40ull*1024*1024 : 1024ull*1024)) throw std::runtime_error("PNG exceeds output limit");
  LARGE_INTEGER pos{}; check(stream->Seek(pos,STREAM_SEEK_SET,nullptr));
  if (_setmode(_fileno(stdout),_O_BINARY)==-1) throw std::runtime_error("Cannot set binary output");
  unsigned char buf[16384]; ULONGLONG remaining=stat.cbSize.QuadPart; while (remaining) { ULONG n=0; ULONG requested=static_cast<ULONG>((std::min)(remaining,static_cast<ULONGLONG>(sizeof(buf)))); check(stream->Read(buf,requested,&n)); if (!n || fwrite(buf,1,n,stdout)!=n) throw std::runtime_error("Cannot write preview"); remaining-=n; }
  if (fflush(stdout)) throw std::runtime_error("Cannot finish preview");
  fprintf(stderr,"{\"width\":%u,\"height\":%u,\"sourceWidth\":%u,\"sourceHeight\":%u,\"colorMode\":\"%s\"}\n",ow,oh,w,h,count == 1 ? "embedded-icc" : "assumed-srgb");
  return 0;
 } catch(const std::exception& e) { fprintf(stderr,"%s\n",e.what()); return 1; }
}
