# Third-party notices

## OpenVR

The optional `openvr_api.dll` copied by the portable packaging script is part
of the OpenVR SDK by Valve Corporation. It is distributed under the BSD
3-Clause license. See <https://github.com/ValveSoftware/openvr>.

## Interface libraries

- Tauri and Wry: MIT / Apache-2.0
- Svelte: MIT
- shadcn-svelte: MIT
- bits-ui: MIT
- Lucide: ISC
- Sonner / svelte-sonner: MIT
- OpenVR API bindings used by this project are loaded through the official
  `openvr_api.dll` at runtime; no SDK source is redistributed.

## Fonts

The interface bundles these font files from Fontsource, all under the SIL Open
Font License 1.1:

- Inter Variable, Copyright 2016 The Inter Project Authors
  (<https://github.com/rsms/inter>)
- Noto Sans SC Variable, Copyright Google Inc.
  (<https://fonts.google.com/noto/specimen/Noto+Sans+SC>)
- JetBrains Mono Variable, Copyright 2020 The JetBrains Mono Project Authors
  (<https://github.com/JetBrains/JetBrainsMono>)

## Sound

The camera-shutter sound in `capture-countdown.wav` is
"DSLR Shutter fast 006.wav" by ristooooo1, via Freesound
(<https://freesound.org/s/539136/>), released under CC0 1.0.

## VR overlay

- The official Sherpa-ONNX Rust API and native runtime: Apache-2.0
  (<https://github.com/k2-fsa/sherpa-onnx>).
- ONNX Runtime, linked by Sherpa-ONNX: MIT
  (<https://github.com/microsoft/onnxruntime>).
- The bundled keyword-spotting model
  `sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20` is Apache-2.0, packaged by
  Moeru AI from the upstream k2-fsa/sherpa-onnx release
  (<https://huggingface.co/moeru-ai/sherpa-onnx-kws-zipformer-zh-en-3M-2025-12-20>).
  See `src-tauri/assets/kws/LICENSE` for the model license.
- pinyin-pro: MIT (<https://github.com/zh-lx/pinyin-pro>).
- PhotoSwipe: MIT (<https://photoswipe.com>).
- marked: MIT (<https://github.com/markedjs/marked>).
- DOMPurify: Apache-2.0 OR MPL-2.0
  (<https://github.com/cure53/DOMPurify>).
- The VR overlay character illustration (`src/lib/vr-overlay/character.webp`)
  was supplied by the project owner for use in this application.
