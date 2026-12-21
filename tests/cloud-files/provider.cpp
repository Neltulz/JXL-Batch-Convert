// Standalone integration test. No input paths, shell registration or external data.
#include <windows.h>
#include <cfapi.h>
#include <array>
#include <atomic>
#include <cstdio>
#include <filesystem>
#include <cstring>
#include <exception>
#include <fcntl.h>
#include <io.h>

namespace fs = std::filesystem;
constexpr char identity[] = "jxl-synthetic-v1";
std::array<unsigned char, 65536> bytes;
DWORD payload_size = DWORD(bytes.size());
std::atomic<unsigned> fetch_count{0};
std::atomic<bool> serve{false};
std::atomic<bool> fail_download{false};
HANDLE fetched, cancelled;

void check(HRESULT hr, const char *step)
{
    if (FAILED(hr))
    {
        fprintf(stderr, "%s: HRESULT 0x%08lx\n", step, hr);
        throw step;
    }
}

void require(bool ok, const char *step)
{
    if (!ok)
        throw step;
}

struct Handle
{
    HANDLE value;
    ~Handle()
    {
        if (value && value != INVALID_HANDLE_VALUE)
            CloseHandle(value);
    }
};

bool ours(const CF_CALLBACK_INFO *info)
{
    return info->FileIdentityLength == sizeof(identity) &&
           !memcmp(info->FileIdentity, identity, sizeof(identity));
}

void CALLBACK cancel(const CF_CALLBACK_INFO *info, const CF_CALLBACK_PARAMETERS *)
{
    if (ours(info))
        SetEvent(cancelled);
}

void CALLBACK fetch(const CF_CALLBACK_INFO *info, const CF_CALLBACK_PARAMETERS *params)
{
    if (!ours(info))
        return;
    ++fetch_count;
    SetEvent(fetched);
    if (!serve.load())
    {
        return; // Leave request pending until the client cancels.
    }
    auto range = params->FetchData;
    auto start = range.RequiredFileOffset.QuadPart;
    auto length = range.RequiredLength.QuadPart;
    if (start < 0 || length <= 0 || start > LONGLONG(payload_size) - length)
        return;
    CF_OPERATION_INFO op{};
    op.StructSize = sizeof(op);
    op.Type = CF_OPERATION_TYPE_TRANSFER_DATA;
    op.ConnectionKey = info->ConnectionKey;
    op.TransferKey = info->TransferKey;
    op.RequestKey = info->RequestKey;
    CF_OPERATION_PARAMETERS args{};
    args.ParamSize = FIELD_OFFSET(CF_OPERATION_PARAMETERS, TransferData) + sizeof(args.TransferData);
    args.TransferData.Buffer = bytes.data() + start;
    args.TransferData.Offset = range.RequiredFileOffset;
    args.TransferData.Length = range.RequiredLength;
    if (fail_download.load())
    {
        args.TransferData.Buffer = nullptr;
        args.TransferData.CompletionStatus = static_cast<NTSTATUS>(0xC000CF12L); // STATUS_CLOUD_FILE_UNSUCCESSFUL
    }
    HRESULT hr = CfExecute(&op, &args);
    if (FAILED(hr))
        fprintf(stderr, "CfExecute: 0x%08lx\n", hr);
}

void hydrate(HANDLE file, bool abort)
{
    Handle event{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
    require(event.value, "event");
    OVERLAPPED io{};
    io.hEvent = event.value;
    LARGE_INTEGER end{};
    end.QuadPart = CF_EOF;
    HRESULT hr = CfHydratePlaceholder(file, {}, end, CF_HYDRATE_FLAG_NONE, &io);
    if (hr != HRESULT_FROM_WIN32(ERROR_IO_PENDING))
    {
        check(hr, "CfHydratePlaceholder");
        require(!abort, "unexpected synchronous hydration");
        return;
    }
    // Never release OVERLAPPED or its event until the operation is drained.
    DWORD wait = WaitForSingleObject(abort ? fetched : event.value, 10000);
    BOOL requested = TRUE;
    if (abort || wait != WAIT_OBJECT_0)
        requested = CancelIoEx(file, &io);
    DWORD transferred{};
    BOOL done = GetOverlappedResult(file, &io, &transferred, TRUE);
    DWORD error = done ? ERROR_SUCCESS : GetLastError();
    printf("abort=%d wait=%lu CancelIoExRequested=%d completion=%lu\n", abort, wait, abort && requested,
           error);
    require(wait == WAIT_OBJECT_0, "timeout");
    if (abort)
    {
        require(requested && error == ERROR_OPERATION_ABORTED, "cancellation");
        require(WaitForSingleObject(cancelled, 5000) == WAIT_OBJECT_0, "no provider cancellation");
    }
    else
        check(HRESULT_FROM_WIN32(error), "hydration completion");
}

FILE_ID_INFO inspect(HANDLE file, bool offline)
{
    FILE_ATTRIBUTE_TAG_INFO tag{};
    FILE_ID_INFO id{};
    FILE_BASIC_INFO basic{};
    require(GetFileInformationByHandleEx(file, FileAttributeTagInfo, &tag, sizeof(tag)) &&
                GetFileInformationByHandleEx(file, FileIdInfo, &id, sizeof(id)) &&
                GetFileInformationByHandleEx(file, FileBasicInfo, &basic, sizeof(basic)),
            "inspect");
    printf("attributes=%08lx tag=%08lx change=%lld write=%lld\n", tag.FileAttributes, tag.ReparseTag,
           basic.ChangeTime.QuadPart, basic.LastWriteTime.QuadPart);
    require((tag.ReparseTag & ~0xf000u) == IO_REPARSE_TAG_CLOUD, "expected CLOUD tag");
    constexpr DWORD recall =
        FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN;
    require(bool(tag.FileAttributes & recall) == offline, "unexpected residency");
    return id;
}

void exercise(const fs::path &path)
{
    Handle file{CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING,
                            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OVERLAPPED, nullptr)};
    require(file.value != INVALID_HANDLE_VALUE, "open");
    auto before = inspect(file.value, true);
    hydrate(file.value, true);
    inspect(file.value, true);
    serve = true;
    hydrate(file.value, false);
    auto after = inspect(file.value, false);
    require(!memcmp(&before, &after, sizeof(before)), "file identity changed");
    require(ResetEvent(fetched), "reset fetch signal");
    std::array<unsigned char, bytes.size()> actual{};
    OVERLAPPED io{};
    DWORD count{};
    require(
        ReadFile(file.value, actual.data(), DWORD(actual.size()), &count, &io) ||
            (GetLastError() == ERROR_IO_PENDING && GetOverlappedResult(file.value, &io, &count, TRUE)),
        "read");
    require(WaitForSingleObject(fetched, 0) == WAIT_TIMEOUT, "read triggered another fetch");
    require(count == bytes.size() && actual == bytes, "content mismatch");
}

// A Rust test owns the client side. Only send the random directory name,
// never accept a path from the client. Closing stdin also releases the fixture.
void rust_client(const wchar_t *name)
{
    printf("ready=%ls\n", name);
    fflush(stdout);
    require(getchar() == 'd', "discovery");
    require(WaitForSingleObject(fetched, 0) == WAIT_TIMEOUT, "discovery triggered download");
    for (int i = 0; i < 2; ++i)
    {
        puts("pending");
        fflush(stdout);
        require(getchar() == 'c', "client cancellation");
        require(WaitForSingleObject(fetched, 5000) == WAIT_OBJECT_0, "no download");
        require(WaitForSingleObject(cancelled, 5000) == WAIT_OBJECT_0, "no cancellation");
        require(ResetEvent(fetched) && ResetEvent(cancelled), "reset");
    }
    fail_download = true;
    serve = true;
    puts("fail");
    fflush(stdout);
    require(getchar() == 'f', "provider failure");
    require(WaitForSingleObject(fetched, 0) == WAIT_OBJECT_0, "failure skipped download");
    require(ResetEvent(fetched), "reset fetch");
    fail_download = false;
    puts("retry");
    fflush(stdout);
    require(getchar() == 'v', "client verification");
    require(WaitForSingleObject(fetched, 0) == WAIT_OBJECT_0, "retry skipped download");
}

void batch_client(const wchar_t *name)
{
    printf("ready=%ls\n", name);
    fflush(stdout);
    require(getchar() == 'd', "batch discovery");
    require(fetch_count == 0, "intake triggered download");
    serve = true;
    puts("convert");
    fflush(stdout);
    require(getchar() == 'v', "batch verification");
    printf("batch fetches=%u\n", fetch_count.load());
    require(fetch_count == 1, "expected exactly one fetch across conversion and move");
}

int main(int argc, char **argv)
{
    const bool rust = argc == 2 && !strcmp(argv[1], "--rust");
    const bool batch = argc == 2 && !strcmp(argv[1], "--batch");
    Handle first{CreateEventW(nullptr, TRUE, FALSE, nullptr)},
        stop{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
    fetched = first.value;
    cancelled = stop.value;
    GUID guid{};
    wchar_t name[40]{};
    if (!fetched || !cancelled || FAILED(CoCreateGuid(&guid)) || !StringFromGUID2(guid, name, 40))
        return 1;
    auto temp = fs::temp_directory_path().lexically_normal();
    auto root = temp / (std::wstring(L"jxl-cf-") + name);
    auto path = root / L"generated.png";
    bool registered = false, connected = false, created = false, placeholder = false;
    CF_CONNECTION_KEY key{};
    int result = 1;
    try
    {
        require(temp.is_absolute() && GetDriveTypeW(temp.root_path().c_str()) == DRIVE_FIXED,
                "local temp required");
        for (auto p = temp;; p = p.parent_path())
        {
            require(!(GetFileAttributesW(p.c_str()) & FILE_ATTRIBUTE_REPARSE_POINT), "redirected temp");
            if (p == p.root_path())
                break;
        }
        require(CreateDirectoryW(root.c_str(), nullptr), "create root");
        created = true;
        if (!rust && !batch)
            printf("root=%ls\n", root.c_str());
        CF_SYNC_REGISTRATION reg{};
        reg.StructSize = sizeof(reg);
        reg.ProviderName = L"JXL Synthetic Test";
        reg.ProviderVersion = L"1";
        reg.ProviderId = guid;
        reg.SyncRootIdentity = &guid;
        reg.SyncRootIdentityLength = sizeof(guid);
        CF_SYNC_POLICIES policy{};
        policy.StructSize = sizeof(policy);
        policy.Hydration.Primary = CF_HYDRATION_POLICY_FULL;
        policy.Population.Primary = CF_POPULATION_POLICY_ALWAYS_FULL;
        check(CfRegisterSyncRoot(root.c_str(), &reg, &policy,
                                 CF_REGISTER_FLAG_DISABLE_ON_DEMAND_POPULATION_ON_ROOT),
              "register");
        registered = true;
        // Registration without UPDATE rejects overlapping roots. Confirm our nonce too.
        alignas(CF_SYNC_ROOT_STANDARD_INFO)
            BYTE buffer[sizeof(CF_SYNC_ROOT_STANDARD_INFO) + sizeof(guid)]{};
        check(CfGetSyncRootInfoByPath(root.c_str(), CF_SYNC_ROOT_INFO_STANDARD, buffer, sizeof(buffer),
                                      nullptr),
              "verify root");
        auto info = reinterpret_cast<CF_SYNC_ROOT_STANDARD_INFO *>(buffer);
        require(info->SyncRootIdentityLength == sizeof(guid) &&
                    !memcmp(info->SyncRootIdentity, &guid, sizeof(guid)),
                "wrong root identity");
        CF_CALLBACK_REGISTRATION callbacks[] = {{CF_CALLBACK_TYPE_FETCH_DATA, fetch},
                                                {CF_CALLBACK_TYPE_CANCEL_FETCH_DATA, cancel},
                                                CF_CALLBACK_REGISTRATION_END};
        if (batch)
        {
            require(_setmode(_fileno(stdin), _O_BINARY) != -1, "binary stdin");
            require(fread(&payload_size, sizeof(payload_size), 1, stdin) == 1 &&
                        payload_size && payload_size <= bytes.size() &&
                        fread(bytes.data(), 1, payload_size, stdin) == payload_size,
                    "generated PNG");
        }
        else
            for (size_t i = 0; i < bytes.size(); ++i)
                bytes[i] = static_cast<unsigned char>(i * 31 + 17);
        check(CfConnectSyncRoot(root.c_str(), callbacks, nullptr, CF_CONNECT_FLAG_NONE, &key),
              "connect");
        connected = true;
        CF_PLACEHOLDER_CREATE_INFO item{};
        item.RelativeFileName = L"generated.png";
        item.FileIdentity = identity;
        item.FileIdentityLength = sizeof(identity);
        item.FsMetadata.FileSize.QuadPart = payload_size;
        item.FsMetadata.BasicInfo.FileAttributes = FILE_ATTRIBUTE_NORMAL;
        item.Flags = CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC;
        DWORD processed{};
        HRESULT hr = CfCreatePlaceholders(root.c_str(), &item, 1, CF_CREATE_FLAG_NONE, &processed);
        placeholder = processed == 1 && SUCCEEDED(item.Result);
        check(hr, "create placeholder");
        require(placeholder, "placeholder failed");
        if (batch)
            batch_client(name);
        else if (rust)
            rust_client(name);
        else
            exercise(path);
        result = 0;
    }
    catch (const std::exception &e)
    {
        fprintf(stderr, "FAIL: %s\n", e.what());
    }
    catch (const char *step)
    {
        fprintf(stderr, "FAIL: %s\n", step);
    }
    if (batch && created)
    {
        DeleteFileW((root / L"generated.jxl").c_str());
        DeleteFileW((root / L"Moved" / L"generated.png").c_str());
        RemoveDirectoryW((root / L"Moved").c_str());
    }
    if (placeholder && !DeleteFileW(path.c_str()) && !(batch && GetLastError() == ERROR_FILE_NOT_FOUND))
    {
        fprintf(stderr, "delete: %lu\n", GetLastError());
        result = 1;
    }
    if (connected && FAILED(CfDisconnectSyncRoot(key)))
    {
        fprintf(stderr, "disconnect failed\n");
        result = 1;
    }
    if (registered && FAILED(CfUnregisterSyncRoot(root.c_str())))
    {
        fprintf(stderr, "unregister failed\n");
        result = 1;
    }
    if (created && !RemoveDirectoryW(root.c_str()))
    {
        fprintf(stderr, "remove: %lu\n", GetLastError());
        result = 1;
    }
    if (!result)
        puts(batch ? "PASS: batch verified and cleaned up" :
                     "PASS: cancelled, retried, verified bytes and file ID, cleaned up");
    return result;
}
