# Keyword-spotting model pack

The desktop app runs keyword spotting in the Rust process with the official
Sherpa-ONNX Rust API. The model files are bundled in `preload.data` and
unpacked to `Data/Cache/KwsModel` on first use.

- Source: https://huggingface.co/moeru-ai/sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20
- Upstream: https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20.tar.bz2
- License: Apache-2.0 (see LICENSE)
- Files: `preload.data`, `preload.js.metadata` are unmodified from the pack.
- `en.phone` comes from the same upstream archive. It maps one English word to
  one ARPAbet pronunciation; the settings page uses it to build English
  keywords. It is derived from the CMU Pronouncing Dictionary (see
  `THIRD_PARTY_NOTICES.md`).

The default wake phrase is `大肥鱼`:

```
d à f éi y ú @大肥鱼
```

The settings page builds the same token sequence for a custom wake word from
1–5 Chinese characters and/or English words. `tokens.txt` is used to validate
initial/final and ARPAbet tokens and to build the Chinese tone choices shown in
settings.
