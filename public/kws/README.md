# Keyword-spotting model pack

The overlay uses `@sherpaw/kws` (Sherpa-ONNX WASM) with the
`sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20` keyword-spotting model.

- Source: https://huggingface.co/moeru-ai/sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20
- Upstream: https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20.tar.bz2
- License: Apache-2.0 (see LICENSE)
- Files: `preload.data`, `preload.js.metadata` are unmodified from the pack.

The overlay requests the wake phrase `大肥鱼` with pinyin tokens:

```
d à f éi y ú @大肥鱼
```

Alternative pronunciations use the same model tokens, for example
`d à f ēi y ú @大飞鱼`. `tokens.txt` is kept for reference only.
