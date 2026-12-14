#pragma once
#include <cstdint>
#include <vector>
#include <string>

// EXR convention is associated alpha. Never divide RGB by alpha, including at zero.
void write_float_jxl(const wchar_t* path, uint32_t width, uint32_t height,
                     const std::vector<float>& rgba, const std::string& color_space);
void verify_float_jxl(const wchar_t* path, uint32_t width, uint32_t height,
                      const std::vector<float>& rgba, bool exact_rgb, bool exact_alpha);
