#include <windows.h>
#include <bcrypt.h>
#include <cstdio>
#include <cstdint>
#include <cstddef>
#include <cerrno>
#include <string>
#include <vector>
#include <sddl.h>
#include <aclapi.h>
#include "recycle-operation.h"
#pragma comment(lib, "bcrypt.lib")
#pragma comment(lib, "advapi32.lib")

struct FileHandle {
  HANDLE value = INVALID_HANDLE_VALUE;
  ~FileHandle() { if (value != INVALID_HANDLE_VALUE) CloseHandle(value); }
};

// Both files remain locked against writes/replacement throughout source removal.
// Verification and deletion use the same handles, rather than checked pathnames.
bool verifyFile(HANDLE file, wchar_t** identity, const wchar_t* label) {
  BY_HANDLE_FILE_INFORMATION info{};
  if (!GetFileInformationByHandle(file, &info) || (info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY))) {
    fwprintf(stderr, L"Cannot verify %ls file identity.", label); return false;
  }
  uint64_t index = (uint64_t(info.nFileIndexHigh) << 32) | info.nFileIndexLow;
  uint64_t size = (uint64_t(info.nFileSizeHigh) << 32) | info.nFileSizeLow;
  uint64_t device = _wcstoui64(identity[0], nullptr, 10);
  if ((device != 0 && uint64_t(info.dwVolumeSerialNumber) != device) || index != _wcstoui64(identity[1], nullptr, 10) || size != _wcstoui64(identity[2], nullptr, 10)) {
    fwprintf(stderr, L"%ls identity changed; original retained.", label); return false;
  }
  BCRYPT_ALG_HANDLE alg = nullptr; BCRYPT_HASH_HANDLE hash = nullptr; DWORD objectSize = 0, got = 0;
  if (BCryptOpenAlgorithmProvider(&alg, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0 ||
      BCryptGetProperty(alg, BCRYPT_OBJECT_LENGTH, (PUCHAR)&objectSize, sizeof(objectSize), &got, 0) < 0) {
    if (alg) BCryptCloseAlgorithmProvider(alg, 0); return false;
  }
  std::vector<unsigned char> object(objectSize), buffer(262144); unsigned char digest[32];
  bool ok = BCryptCreateHash(alg, &hash, object.data(), objectSize, nullptr, 0, 0) >= 0;
  DWORD n = 0; uint64_t total = 0;
  while (ok) {
    if (!ReadFile(file, buffer.data(), (DWORD)buffer.size(), &n, nullptr)) { ok = false; break; }
    if (!n) break; total += n; ok = BCryptHashData(hash, buffer.data(), n, 0) >= 0;
  }
  ok = ok && total == size && BCryptFinishHash(hash, digest, sizeof(digest), 0) >= 0;
  if (hash) BCryptDestroyHash(hash); BCryptCloseAlgorithmProvider(alg, 0);
  wchar_t text[65]{}; for (int i = 0; i < 32 && ok; i++) swprintf_s(text + i * 2, 3, L"%02x", digest[i]);
  if (!ok || _wcsicmp(text, identity[3]) != 0) { fwprintf(stderr, L"%ls contents changed; original retained.", label); return false; }
  return true;
}

// Archiving the ordinary file stream must not silently discard NTFS alternate streams.
bool hasOnlyDefaultStream(HANDLE file) {
  std::vector<unsigned char> buffer(4096);
  while (!GetFileInformationByHandleEx(file, FileStreamInfo, buffer.data(), (DWORD)buffer.size())) {
    if (GetLastError() != ERROR_MORE_DATA || buffer.size() >= 1024 * 1024) {
      fwprintf(stderr, L"Cannot inspect source streams; original retained."); return false;
    }
    buffer.resize(buffer.size() * 2);
  }
  size_t offset = 0;
  for (;;) {
    if (offset + offsetof(FILE_STREAM_INFO, StreamName) > buffer.size()) return false;
    auto* info = reinterpret_cast<FILE_STREAM_INFO*>(buffer.data() + offset);
    if (info->StreamNameLength % sizeof(wchar_t) ||
        info->StreamNameLength > buffer.size() - offset - offsetof(FILE_STREAM_INFO, StreamName)) return false;
    std::wstring name(info->StreamName, info->StreamNameLength / sizeof(wchar_t));
    if (_wcsicmp(name.c_str(), L"::$DATA") != 0) {
      fwprintf(stderr, L"Source has additional file streams; original retained."); return false;
    }
    if (!info->NextEntryOffset) return true;
    if (info->NextEntryOffset > buffer.size() - offset) return false;
    offset += info->NextEntryOffset;
  }
}

struct NamedStream { std::wstring name; uint64_t size; };
bool listStreams(HANDLE file, std::vector<NamedStream>& streams) {
  std::vector<unsigned char> buffer(4096);
  while (!GetFileInformationByHandleEx(file, FileStreamInfo, buffer.data(), (DWORD)buffer.size())) {
    if (GetLastError() != ERROR_MORE_DATA || buffer.size() >= 1024 * 1024) return false;
    buffer.resize(buffer.size() * 2);
  }
  size_t offset = 0;
  for (;;) {
    if (offset + offsetof(FILE_STREAM_INFO, StreamName) > buffer.size()) return false;
    const auto* info = reinterpret_cast<const FILE_STREAM_INFO*>(buffer.data() + offset);
    if (info->StreamNameLength % sizeof(wchar_t) || info->StreamNameLength > buffer.size() - offset - offsetof(FILE_STREAM_INFO, StreamName) || info->StreamSize.QuadPart < 0) return false;
    std::wstring name(info->StreamName, info->StreamNameLength / sizeof(wchar_t));
    if (name.empty() || name[0] != L':' || name.find(L'\\') != std::wstring::npos || name.find(L'/') != std::wstring::npos) return false;
    for (const auto& stream : streams) if (_wcsicmp(stream.name.c_str(), name.c_str()) == 0) return false;
    streams.push_back({name, static_cast<uint64_t>(info->StreamSize.QuadPart)});
    if (!info->NextEntryOffset) return true;
    if (info->NextEntryOffset > buffer.size() - offset) return false;
    offset += info->NextEntryOffset;
  }
}

// The base file handles deny writes and replacement while every copied stream is compared.
bool verifyCopiedStreams(HANDLE source, HANDLE copy, const wchar_t* sourcePath, const wchar_t* copyPath) {
  std::vector<NamedStream> from, to;
  if (!listStreams(source, from) || !listStreams(copy, to) || from.size() != to.size()) {
    fwprintf(stderr, L"Could not verify all copied file streams; original retained."); return false;
  }
  std::vector<unsigned char> a(65536), b(65536);
  for (const auto& item : from) {
    const NamedStream* match = nullptr;
    for (const auto& candidate : to) if (_wcsicmp(item.name.c_str(), candidate.name.c_str()) == 0) { match = &candidate; break; }
    if (!match || item.size != match->size) { fwprintf(stderr, L"Copied file streams differ; original retained."); return false; }
    if (_wcsicmp(item.name.c_str(), L"::$DATA") == 0) continue; // Already verified by SHA-256.
    FileHandle left, right;
    const std::wstring leftPath = std::wstring(sourcePath) + item.name;
    const std::wstring rightPath = std::wstring(copyPath) + item.name;
    left.value = CreateFileW(leftPath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    right.value = CreateFileW(rightPath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    if (left.value == INVALID_HANDLE_VALUE || right.value == INVALID_HANDLE_VALUE) { fwprintf(stderr, L"Cannot read copied file streams; original retained (%lu).", GetLastError()); return false; }
    uint64_t total = 0;
    for (;;) {
      DWORD n = 0, m = 0;
      if (!ReadFile(left.value, a.data(), (DWORD)a.size(), &n, nullptr) || !ReadFile(right.value, b.data(), (DWORD)b.size(), &m, nullptr) || n != m || memcmp(a.data(), b.data(), n) != 0) { fwprintf(stderr, L"Copied file streams differ; original retained."); return false; }
      if (!n) break;
      total += n;
    }
    if (total != item.size) { fwprintf(stderr, L"Copied file stream size changed; original retained."); return false; }
  }
  return true;
}

// Preserve the source's creation and last-write times before its guarded removal.
bool preserveCopiedTimes(HANDLE source, HANDLE copy) {
  FILETIME created{}, modified{}, copiedCreated{}, copiedModified{};
  if (!GetFileTime(source, &created, nullptr, &modified) ||
      !SetFileTime(copy, &created, nullptr, &modified) ||
      !GetFileTime(copy, &copiedCreated, nullptr, &copiedModified) ||
      CompareFileTime(&created, &copiedCreated) != 0 ||
      CompareFileTime(&modified, &copiedModified) != 0) {
    fwprintf(stderr, L"Could not preserve original creation and modification times; original retained.");
    return false;
  }
  return true;
}

// Read the named archive entry while the archive and source handles are locked.
// Killing this guard closes its job and terminates the decompressor before deletion.
bool verifyArchiveEntry(const wchar_t* tool, const wchar_t* archive, const wchar_t* source,
                        const wchar_t* expectedSize, const wchar_t* expectedHash) {
  std::wstring name(source);
  const auto separator = name.find_last_of(L"\\/");
  if (separator != std::wstring::npos) name = name.substr(separator + 1);
  if (name.empty() || name.find(L'"') != std::wstring::npos || wcschr(tool, L'"') || wcschr(archive, L'"')) return false;
  SECURITY_ATTRIBUTES security{sizeof(security), nullptr, TRUE};
  HANDLE readPipe = INVALID_HANDLE_VALUE, writePipe = INVALID_HANDLE_VALUE;
  if (!CreatePipe(&readPipe, &writePipe, &security, 0)) return false;
  FileHandle inputPipe, outputPipe, nullDevice, job;
  inputPipe.value = readPipe; outputPipe.value = writePipe;
  if (!SetHandleInformation(inputPipe.value, HANDLE_FLAG_INHERIT, 0)) return false;
  nullDevice.value = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                                 &security, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (nullDevice.value == INVALID_HANDLE_VALUE) return false;
  job.value = CreateJobObjectW(nullptr, nullptr);
  if (!job.value) { job.value = INVALID_HANDLE_VALUE; return false; }
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
  limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
  if (!SetInformationJobObject(job.value, JobObjectExtendedLimitInformation, &limits, sizeof(limits))) return false;
  std::wstring command = L"\"" + std::wstring(tool) + L"\" e -so -bd -y -spd -- \"" +
                         archive + L"\" \"" + name + L"\"";
  STARTUPINFOW startup{}; startup.cb = sizeof(startup); startup.dwFlags = STARTF_USESTDHANDLES;
  startup.hStdInput = nullDevice.value; startup.hStdOutput = outputPipe.value; startup.hStdError = nullDevice.value;
  PROCESS_INFORMATION process{};
  if (!CreateProcessW(tool, command.data(), nullptr, nullptr, TRUE, CREATE_NO_WINDOW | CREATE_SUSPENDED,
                      nullptr, nullptr, &startup, &process)) return false;
  FileHandle child, thread; child.value = process.hProcess; thread.value = process.hThread;
  if (!AssignProcessToJobObject(job.value, child.value)) { TerminateProcess(child.value, 1); return false; }
  if (ResumeThread(thread.value) == DWORD(-1)) { TerminateJobObject(job.value, 1); return false; }
  CloseHandle(outputPipe.value); outputPipe.value = INVALID_HANDLE_VALUE;
  BCRYPT_ALG_HANDLE alg = nullptr; BCRYPT_HASH_HANDLE hash = nullptr; DWORD objectSize = 0, got = 0;
  bool ok = BCryptOpenAlgorithmProvider(&alg, BCRYPT_SHA256_ALGORITHM, nullptr, 0) >= 0 &&
            BCryptGetProperty(alg, BCRYPT_OBJECT_LENGTH, (PUCHAR)&objectSize, sizeof(objectSize), &got, 0) >= 0;
  std::vector<unsigned char> object(objectSize), bytes(262144); unsigned char digest[32]{};
  if (ok) ok = BCryptCreateHash(alg, &hash, object.data(), objectSize, nullptr, 0, 0) >= 0;
  uint64_t total = 0, maximum = _wcstoui64(expectedSize, nullptr, 10); DWORD count = 0;
  while (ok && ReadFile(inputPipe.value, bytes.data(), (DWORD)bytes.size(), &count, nullptr) && count) {
    total += count;
    if (total > maximum || BCryptHashData(hash, bytes.data(), count, 0) < 0) { ok = false; break; }
  }
  if (!ok) TerminateJobObject(job.value, 1);
  WaitForSingleObject(child.value, INFINITE);
  DWORD exitCode = 1; GetExitCodeProcess(child.value, &exitCode);
  ok = ok && exitCode == 0 && total == maximum && BCryptFinishHash(hash, digest, sizeof(digest), 0) >= 0;
  if (hash) BCryptDestroyHash(hash); if (alg) BCryptCloseAlgorithmProvider(alg, 0);
  wchar_t text[65]{}; for (int i = 0; i < 32 && ok; i++) swprintf_s(text + i * 2, 3, L"%02x", digest[i]);
  if (!ok || _wcsicmp(text, expectedHash) != 0) {
    fwprintf(stderr, L"Archive entry did not match the original; original retained."); return false;
  }
  return true;
}

bool restoreArchiveTimes(HANDLE archive, const wchar_t* accessNs, const wchar_t* modifiedNs) {
  wchar_t *endA = nullptr, *endM = nullptr;
  errno = 0; const long long a = _wcstoi64(accessNs, &endA, 10); const bool invalidA = errno == ERANGE;
  errno = 0; const long long m = _wcstoi64(modifiedNs, &endM, 10); const bool invalidM = errno == ERANGE;
  if (invalidA || invalidM || endA == accessNs || *endA || endM == modifiedNs || *endM) return false;
  const long long epoch = 116444736000000000LL;
  if (a / 100 < -epoch || m / 100 < -epoch) return false;
  ULARGE_INTEGER access{}, modified{}; access.QuadPart = epoch + a / 100; modified.QuadPart = epoch + m / 100;
  FILETIME at{access.LowPart, access.HighPart}, mt{modified.LowPart, modified.HighPart};
  if (!SetFileTime(archive, nullptr, &at, &mt)) {
    fwprintf(stderr, L"Cannot set archive timestamps; original retained."); return false;
  }
  return true;
}

bool stagingSecurity(HANDLE directory, const std::wstring& sid, bool sealed) {
  // Once populated, forbid adding entries. Together with the live directory
  // and file handles this prevents pathname replacement during shell recycling.
  std::wstring rights = sealed ? L"0x001300A9" : L"FA";
  std::wstring text = L"D:P(A;;" + rights + L";;;SY)(A;;" + rights + L";;;" + sid + L")";
  PSECURITY_DESCRIPTOR descriptor = nullptr;
  if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(text.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) return false;
  bool ok = SetKernelObjectSecurity(directory, DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, descriptor) != 0;
  LocalFree(descriptor); return ok;
}

bool validStagingName(const std::wstring& name) {
  if (name.rfind(L".jxl-recycle-", 0) != 0 || name.size() != 49) return false;
  for (size_t i = 13; i < name.size(); ++i) {
    size_t offset = i - 13;
    if (offset == 8 || offset == 13 || offset == 18 || offset == 23) {
      if (name[i] != L'-') return false;
    } else if (!((name[i] >= L'0' && name[i] <= L'9') || (name[i] >= L'a' && name[i] <= L'f') || (name[i] >= L'A' && name[i] <= L'F'))) return false;
  }
  return true;
}

bool stagingMarker(const std::wstring& path, const BY_HANDLE_FILE_INFORMATION& info, bool create) {
  uint64_t index = (uint64_t(info.nFileIndexHigh) << 32) | info.nFileIndexLow;
  std::string expected = "jxl-recycle-v1|" + std::to_string(info.dwVolumeSerialNumber) + "|" + std::to_string(index);
  FileHandle marker;
  marker.value = CreateFileW((path + L"\\.jxl-recycle-owned").c_str(), create ? GENERIC_WRITE : GENERIC_READ,
                             FILE_SHARE_READ, nullptr, create ? CREATE_NEW : OPEN_EXISTING,
                             FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  if (marker.value == INVALID_HANDLE_VALUE) return false;
  BY_HANDLE_FILE_INFORMATION markerInfo{};
  if (!GetFileInformationByHandle(marker.value, &markerInfo) ||
      (markerInfo.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT))) return false;
  DWORD count = 0;
  if (create) return WriteFile(marker.value, expected.data(), (DWORD)expected.size(), &count, nullptr) && count == expected.size() && FlushFileBuffers(marker.value);
  char buffer[128]{};
  return ReadFile(marker.value, buffer, sizeof(buffer), &count, nullptr) && count == expected.size() && expected == std::string(buffer, count);
}

int recoverStagingDirectory(const std::wstring& path) {
  if (!validStagingName(path.substr(path.find_last_of(L"\\/") + 1))) return 2;
  FileHandle directory;
  // DELETE access conflicts with a live guard's no-share-delete directory handle.
  // Recovery therefore cannot unseal a directory during an active shell action.
  directory.value = CreateFileW(path.c_str(), DELETE | READ_CONTROL | WRITE_DAC,
                               FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
                               FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  BY_HANDLE_FILE_INFORMATION info{};
  if (directory.value == INVALID_HANDLE_VALUE || !GetFileInformationByHandle(directory.value, &info) ||
      !(info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) || (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) return 3;
  // Reject junctions or other aliases in any ancestor, as well as the leaf.
  std::vector<wchar_t> finalPath(32768), requested(32768);
  DWORD finalLength = GetFinalPathNameByHandleW(directory.value, finalPath.data(), (DWORD)finalPath.size(), FILE_NAME_NORMALIZED);
  DWORD requestedLength = GetFullPathNameW(path.c_str(), (DWORD)requested.size(), requested.data(), nullptr);
  if (!finalLength || finalLength >= finalPath.size() || !requestedLength || requestedLength >= requested.size()) return 3;
  auto normalize = [](std::wstring value) {
    if (value.rfind(L"\\\\?\\UNC\\", 0) == 0) return L"\\\\" + value.substr(8);
    return value.rfind(L"\\\\?\\", 0) == 0 ? value.substr(4) : value;
  };
  if (_wcsicmp(normalize(finalPath.data()).c_str(), normalize(requested.data()).c_str()) != 0) return 3;
  HANDLE token = nullptr; DWORD needed = 0;
  if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return 3;
  GetTokenInformation(token, TokenUser, nullptr, 0, &needed);
  std::vector<unsigned char> user(needed);
  bool tokenOk = GetTokenInformation(token, TokenUser, user.data(), needed, &needed) != 0;
  CloseHandle(token); if (!tokenOk) return 3;
  PSID owner = nullptr; PSECURITY_DESCRIPTOR security = nullptr;
  DWORD result = GetSecurityInfo(directory.value, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, &owner, nullptr, nullptr, nullptr, &security);
  bool owned = result == ERROR_SUCCESS && EqualSid(owner, ((TOKEN_USER*)user.data())->User.Sid);
  if (security) LocalFree(security);
  if (!owned || !stagingMarker(path, info, false)) return 4;
  LPWSTR sidText = nullptr;
  if (!ConvertSidToStringSidW(((TOKEN_USER*)user.data())->User.Sid, &sidText)) return 3;
  std::wstring sid = sidText; LocalFree(sidText);
  if (!stagingSecurity(directory.value, sid, false)) return 5;
  return 0;
}

int stageOriginal(int argc, wchar_t** argv) {
  if (argc != 13) return 2;
  bool existing = wcscmp(argv[1], L"--guard-stage") == 0;
  std::wstring target = argv[12], sourcePath = argv[2];
  size_t slash = target.find_last_of(L"\\/");
  if (slash == std::wstring::npos) return 2;
  std::wstring directoryPath = target.substr(0, slash), filename = target.substr(slash + 1);
  size_t parentSlash = directoryPath.find_last_of(L"\\/");
  std::wstring directoryName = directoryPath.substr(parentSlash + 1);
  if (!validStagingName(directoryName) || filename.empty()) return 2;
  HANDLE token = nullptr; DWORD needed = 0;
  if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return 3;
  GetTokenInformation(token, TokenUser, nullptr, 0, &needed);
  std::vector<unsigned char> user(needed);
  bool tokenOk = GetTokenInformation(token, TokenUser, user.data(), needed, &needed) != 0;
  CloseHandle(token); if (!tokenOk) return 3;
  LPWSTR sidText = nullptr;
  if (!ConvertSidToStringSidW(((TOKEN_USER*)user.data())->User.Sid, &sidText)) return 3;
  std::wstring sid = sidText; LocalFree(sidText);
  PSECURITY_DESCRIPTOR descriptor = nullptr;
  std::wstring acl = L"D:P(A;;FA;;;SY)(A;;FA;;;" + sid + L")";
  if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(acl.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) return 3;
  SECURITY_ATTRIBUTES attributes{sizeof(SECURITY_ATTRIBUTES), descriptor, FALSE};
  bool created = existing || CreateDirectoryW(directoryPath.c_str(), &attributes) != 0;
  LocalFree(descriptor);
  if (!created) { fwprintf(stderr, L"Cannot create private recycle staging directory (%lu).", GetLastError()); return 3; }
  FileHandle directory;
  directory.value = CreateFileW(directoryPath.c_str(), FILE_LIST_DIRECTORY | READ_CONTROL | WRITE_DAC,
                               FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
                               FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  BY_HANDLE_FILE_INFORMATION directoryInfo{};
  if (directory.value == INVALID_HANDLE_VALUE || !GetFileInformationByHandle(directory.value, &directoryInfo) ||
      !(directoryInfo.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) || (directoryInfo.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) return 3;
  if (existing) {
    PSID owner = nullptr; PSECURITY_DESCRIPTOR current = nullptr;
    DWORD result = GetSecurityInfo(directory.value, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, &owner, nullptr, nullptr, nullptr, &current);
    bool owned = result == ERROR_SUCCESS && EqualSid(owner, ((TOKEN_USER*)user.data())->User.Sid);
    if (current) LocalFree(current);
    if (!owned || sourcePath != target) return 3;
  }
  if (!stagingMarker(directoryPath, directoryInfo, !existing)) {
    fwprintf(stderr, L"Cannot verify recycle staging ownership marker."); return 3;
  }
  FileHandle output;
  output.value = CreateFileW(argv[7], GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING,
                            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
  if (output.value == INVALID_HANDLE_VALUE || !verifyFile(output.value, argv + 8, L"Verified output")) return 4;
  FileHandle source;
  source.value = CreateFileW(argv[2], GENERIC_READ | (existing ? 0 : DELETE), FILE_SHARE_READ | FILE_SHARE_DELETE,
                            nullptr, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
  if (source.value == INVALID_HANDLE_VALUE || !verifyFile(source.value, argv + 3, L"Source")) return 5;
  BY_HANDLE_FILE_INFORMATION sourceInfo{};
  if (!GetFileInformationByHandle(source.value, &sourceInfo) || sourceInfo.dwVolumeSerialNumber != directoryInfo.dwVolumeSerialNumber) return 5;
  if (!existing) {
    size_t bytes = target.size() * sizeof(wchar_t);
    std::vector<unsigned char> storage(sizeof(FILE_RENAME_INFO) + bytes);
    auto rename = (FILE_RENAME_INFO*)storage.data();
    rename->ReplaceIfExists = FALSE; rename->RootDirectory = nullptr;
    rename->FileNameLength = (DWORD)bytes; memcpy(rename->FileName, target.data(), bytes);
    if (!SetFileInformationByHandle(source.value, FileRenameInfo, rename, (DWORD)storage.size())) {
      fwprintf(stderr, L"Cannot stage original without overwriting (%lu).", GetLastError()); return 6;
    }
  }
  if (!stagingSecurity(directory.value, sid, true)) { fwprintf(stderr, L"Cannot seal recycle staging directory."); return 7; }
  // Keep these handles alive until the parent has durably journaled the staged
  // identity and explicitly authorizes recycling. The shell operation runs in
  // this same process, so a crashed guard cannot leave the application recycling an
  // unguarded pathname. EOF and every command except R preserve the original.
  printf("STAGED\n"); fflush(stdout);
  char finish = 0; DWORD count = 0;
  ReadFile(GetStdHandle(STD_INPUT_HANDLE), &finish, 1, &count, nullptr);
  HRESULT recycled = S_OK;
  if (count && finish == 'R') {
    recycled = recycleGuardedFile(target);
    if (SUCCEEDED(recycled)) { printf("RECYCLED\n"); fflush(stdout); }
    else fwprintf(stderr, L"Recycle Bin operation failed or was refused (0x%08lx); no permanent-deletion fallback was used.", (unsigned long)recycled);
  }
  // A successful shell recycle leaves this private directory in place so the
  // Windows Restore command can put the item back at its recorded staging path.
  if (count && !stagingSecurity(directory.value, sid, false)) {
    fwprintf(stderr, L"Could not enable manual recovery or Restore into staging."); return 9;
  }
  return FAILED(recycled) ? 10 : 0;
}

int wmain(int argc, wchar_t** argv) {
  if (argc == 13 && wcscmp(argv[1], L"--copy-output-times") == 0) {
    const bool copyCreation = wcscmp(argv[12], L"creation") == 0 || wcscmp(argv[12], L"both") == 0;
    const bool copyModified = wcscmp(argv[12], L"modified") == 0 || wcscmp(argv[12], L"both") == 0;
    if (!copyCreation && !copyModified) return 2;
    FileHandle source, output;
    source.value = CreateFileW(argv[2], GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    if (source.value == INVALID_HANDLE_VALUE) { fwprintf(stderr, L"Cannot open source for dates (%lu).", GetLastError()); return 3; }
    if (!verifyFile(source.value, argv + 3, L"Source")) return 3;
    output.value = CreateFileW(argv[7], GENERIC_READ | FILE_WRITE_ATTRIBUTES, FILE_SHARE_READ, nullptr, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    if (output.value == INVALID_HANDLE_VALUE) { fwprintf(stderr, L"Cannot open output for dates (%lu).", GetLastError()); return 4; }
    if (!verifyFile(output.value, argv + 8, L"Output")) return 4;
    FILETIME created{}, modified{}, outCreated{}, outModified{};
    if (!GetFileTime(source.value, &created, nullptr, &modified) ||
        !SetFileTime(output.value, copyCreation ? &created : nullptr, nullptr, copyModified ? &modified : nullptr) ||
        !GetFileTime(output.value, &outCreated, nullptr, &outModified) ||
        (copyCreation && CompareFileTime(&created, &outCreated) != 0) ||
        (copyModified && CompareFileTime(&modified, &outModified) != 0)) {
      fwprintf(stderr, L"Cannot copy or verify output file dates; original retained."); return 5;
    }
    return 0;
  }
  if (argc == 3 && wcscmp(argv[1], L"--recover-recycle-directory") == 0) return recoverStagingDirectory(argv[2]);
  if (argc > 1 && (wcscmp(argv[1], L"--stage-recycle") == 0 || wcscmp(argv[1], L"--guard-stage") == 0)) return stageOriginal(argc, argv);
  if (argc == 8 && wcscmp(argv[1], L"--restore") == 0) {
    // Lock the verified recovery copy while linking it back. A pathname check
    // followed by a link would allow an external replacement between the two.
    FileHandle backup;
    backup.value = CreateFileW(argv[2], GENERIC_READ, FILE_SHARE_READ, nullptr,
                              OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    if (backup.value == INVALID_HANDLE_VALUE) { fwprintf(stderr, L"Cannot open recovery copy (%lu).", GetLastError()); return 3; }
    if (!verifyFile(backup.value, argv + 3, L"Recovery copy")) return 4;
    // CreateHardLink never replaces an occupied destination. Keep the recovery
    // copy even after restoration so interruption remains reviewable.
    if (!CreateHardLinkW(argv[7], argv[2], nullptr)) {
      fwprintf(stderr, L"Cannot restore previous output (%lu).", GetLastError()); return 8;
    }
    return 0;
  }
  const bool archiveMode = argc == 20 && wcscmp(argv[16], L"--verified-archive") == 0;
  if (argc != 11 && argc != 16 && !archiveMode) return 2;
  // Declare output first so its lock outlives the source handle and actual deletion.
  FileHandle output;
  output.value = CreateFileW(argv[6], GENERIC_READ, FILE_SHARE_READ, nullptr,
                            OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
  if (output.value == INVALID_HANDLE_VALUE) { fwprintf(stderr, L"Cannot exclusively open verified output (%lu).", GetLastError()); return 3; }
  if (!verifyFile(output.value, argv + 7, L"Verified output")) return 4;
  FileHandle preserved;
  if (argc == 16 || archiveMode) {
    preserved.value = CreateFileW(argv[11], GENERIC_READ | FILE_WRITE_ATTRIBUTES, FILE_SHARE_READ, nullptr,
                              OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    if (preserved.value == INVALID_HANDLE_VALUE) { fwprintf(stderr, L"Cannot exclusively open preserved original (%lu).", GetLastError()); return 3; }
    if (!verifyFile(preserved.value, argv + 12, L"Preserved original")) return 4;
  }
  FileHandle source;
  source.value = CreateFileW(argv[1], GENERIC_READ | DELETE, FILE_SHARE_READ, nullptr,
                            OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
  if (source.value == INVALID_HANDLE_VALUE) { fwprintf(stderr, L"Cannot exclusively open source (%lu).", GetLastError()); return 3; }
  if (!verifyFile(source.value, argv + 2, L"Source")) return 5;
  if (argc == 16 && (!verifyCopiedStreams(source.value, preserved.value, argv[1], argv[11]) || !preserveCopiedTimes(source.value, preserved.value))) return 6;
  if (archiveMode && !hasOnlyDefaultStream(source.value)) return 6;
  if (archiveMode && (
      !verifyArchiveEntry(argv[17], argv[11], argv[1], argv[4], argv[5]) ||
      !restoreArchiveTimes(preserved.value, argv[18], argv[19]))) return 6;
  FILE_DISPOSITION_INFO disposition{TRUE};
  if (!SetFileInformationByHandle(source.value, FileDispositionInfo, &disposition, sizeof(disposition))) {
    DWORD error = GetLastError(); fwprintf(stderr, L"Cannot remove original (%lu).", error); return 8;
  }
  return 0;
}
