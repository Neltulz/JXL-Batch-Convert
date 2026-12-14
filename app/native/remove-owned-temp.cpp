#include <windows.h>
#include <cstdint>
#include <cstdio>

// Check and delete the same exclusively opened regular file. No pathname-based
// deletion follows the identity check.
int wmain(int argc, wchar_t** argv) {
  if (argc != 5) return 2;
  HANDLE file = CreateFileW(argv[1], DELETE | FILE_READ_ATTRIBUTES, 0, nullptr, OPEN_EXISTING,
                            FILE_FLAG_OPEN_REPARSE_POINT, nullptr);
  if (file == INVALID_HANDLE_VALUE) return 3;
  BY_HANDLE_FILE_INFORMATION info{};
  bool ok = GetFileInformationByHandle(file, &info) &&
    !(info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY));
  uint64_t index = (uint64_t(info.nFileIndexHigh) << 32) | info.nFileIndexLow;
  uint64_t created = (uint64_t(info.ftCreationTime.dwHighDateTime) << 32) | info.ftCreationTime.dwLowDateTime;
  uint64_t unixMs = created / 10000 - 11644473600000ULL;
  ok = ok && uint64_t(info.dwVolumeSerialNumber) == _wcstoui64(argv[2], nullptr, 10) &&
    index == _wcstoui64(argv[3], nullptr, 10) && unixMs == _wcstoui64(argv[4], nullptr, 10);
  FILE_DISPOSITION_INFO disposition{TRUE};
  ok = ok && SetFileInformationByHandle(file, FileDispositionInfo, &disposition, sizeof(disposition));
  CloseHandle(file);
  return ok ? 0 : 4;
}
