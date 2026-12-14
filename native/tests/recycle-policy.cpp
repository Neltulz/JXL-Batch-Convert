#include "../recycle-operation.h"

// No filesystem or shell operation: exercise the same progress sink Windows
// calls before it can remove any file, including on a non-recyclable volume.
int main() {
  auto sink = Microsoft::WRL::Make<RecycleOnlyProgressSink>();
  if (!sink || sink->approved || sink->completed) return 1;
  if (sink->PreDeleteItem(0, nullptr) != E_ABORT || sink->approved) return 2;
  if (sink->PreDeleteItem(TSF_NORMAL, nullptr) != E_ABORT || sink->approved) return 3;
  if (sink->PreDeleteItem(TSF_DELETE_RECYCLE_IF_POSSIBLE, nullptr) != S_OK || !sink->approved) return 4;
  if (sink->PostDeleteItem(0, nullptr, E_ACCESSDENIED, nullptr) != S_OK || !sink->completed || sink->itemResult != E_ACCESSDENIED) return 5;
  if ((guardedRecycleFlags & FOF_NO_UI) != FOF_NO_UI || (guardedRecycleFlags & FOFX_SHOWELEVATIONPROMPT)) return 6;
  return 0;
}
