#pragma once
#include <windows.h>
#include <string>
#include <shobjidl.h>
#include <shellapi.h>
#include <wrl/client.h>
#include <wrl/implements.h>
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "shell32.lib")
#pragma comment(lib, "uuid.lib")

constexpr DWORD guardedRecycleFlags = FOF_NO_UI | FOFX_RECYCLEONDELETE | FOFX_ADDUNDORECORD | FOFX_EARLYFAILURE;

// The caller owns the staging and output guards throughout this synchronous
// operation. Never delegate recycling to a second process or a permanent-delete
// fallback: loss of this process must also stop its shell operation.
class RecycleOnlyProgressSink final : public Microsoft::WRL::RuntimeClass<
    Microsoft::WRL::RuntimeClassFlags<Microsoft::WRL::ClassicCom>, IFileOperationProgressSink> {
 public:
  bool approved = false;
  bool completed = false;
  HRESULT itemResult = E_PENDING;
  HRESULT STDMETHODCALLTYPE PreDeleteItem(DWORD flags, IShellItem*) override {
    if (!(flags & TSF_DELETE_RECYCLE_IF_POSSIBLE)) return E_ABORT;
    approved = true;
    return S_OK;
  }
  HRESULT STDMETHODCALLTYPE PostDeleteItem(DWORD, IShellItem*, HRESULT result, IShellItem*) override {
    completed = true;
    itemResult = result;
    return S_OK;
  }
  HRESULT STDMETHODCALLTYPE StartOperations() override { return S_OK; }
  HRESULT STDMETHODCALLTYPE FinishOperations(HRESULT) override { return S_OK; }
  HRESULT STDMETHODCALLTYPE PreRenameItem(DWORD, IShellItem*, LPCWSTR) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE PostRenameItem(DWORD, IShellItem*, LPCWSTR, HRESULT, IShellItem*) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE PreMoveItem(DWORD, IShellItem*, IShellItem*, LPCWSTR) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE PostMoveItem(DWORD, IShellItem*, IShellItem*, LPCWSTR, HRESULT, IShellItem*) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE PreCopyItem(DWORD, IShellItem*, IShellItem*, LPCWSTR) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE PostCopyItem(DWORD, IShellItem*, IShellItem*, LPCWSTR, HRESULT, IShellItem*) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE PreNewItem(DWORD, IShellItem*, LPCWSTR) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE PostNewItem(DWORD, IShellItem*, LPCWSTR, LPCWSTR, DWORD, HRESULT, IShellItem*) override { return E_ABORT; }
  HRESULT STDMETHODCALLTYPE UpdateProgress(UINT, UINT) override { return S_OK; }
  HRESULT STDMETHODCALLTYPE ResetTimer() override { return S_OK; }
  HRESULT STDMETHODCALLTYPE PauseTimer() override { return S_OK; }
  HRESULT STDMETHODCALLTYPE ResumeTimer() override { return S_OK; }
};

inline HRESULT recycleGuardedFile(const std::wstring& path) {
  HRESULT initialized = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
  if (FAILED(initialized)) return initialized;
  HRESULT result = [&]() -> HRESULT {
    Microsoft::WRL::ComPtr<IFileOperation> operation;
    HRESULT hr = CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&operation));
    if (FAILED(hr)) return hr;
    hr = operation->SetOperationFlags(guardedRecycleFlags);
    if (FAILED(hr)) return hr;
    Microsoft::WRL::ComPtr<IShellItem> item;
    hr = SHCreateItemFromParsingName(path.c_str(), nullptr, IID_PPV_ARGS(&item));
    if (FAILED(hr)) return hr;
    auto sink = Microsoft::WRL::Make<RecycleOnlyProgressSink>();
    if (!sink) return E_OUTOFMEMORY;
    hr = operation->DeleteItem(item.Get(), sink.Get());
    if (FAILED(hr)) return hr;
    hr = operation->PerformOperations();
    if (FAILED(hr)) return hr;
    BOOL aborted = TRUE;
    hr = operation->GetAnyOperationsAborted(&aborted);
    if (FAILED(hr)) return hr;
    if (aborted || !sink->approved || !sink->completed) return E_ABORT;
    return sink->itemResult;
  }();
  CoUninitialize();
  return result;
}
