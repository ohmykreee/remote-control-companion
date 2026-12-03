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
- `src-tauri/assets/kws/en.phone` is the English pronunciation lexicon shipped
  with the same model archive. It is derived from the CMU Pronouncing
  Dictionary (CMUdict), Copyright (C) 1993-2015 Carnegie Mellon University,
  distributed under the BSD-style CMUdict license reproduced below.
- pinyin-pro: MIT (<https://github.com/zh-lx/pinyin-pro>).
- PhotoSwipe: MIT (<https://photoswipe.com>).
- marked: MIT (<https://github.com/markedjs/marked>).
- DOMPurify: Apache-2.0 OR MPL-2.0
  (<https://github.com/cure53/DOMPurify>).
- The VR overlay character illustration (`src/lib/vr-overlay/character.webp`)
  was supplied by the project owner for use in this application.

## CMU Pronouncing Dictionary

Copyright (C) 1993-2015 Carnegie Mellon University. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
   The contents of this file are deemed to be source code.

2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in
   the documentation and/or other materials provided with the
   distribution.

This work was supported in part by funding from the Defense Advanced
Research Projects Agency, the Office of Naval Research and the National
Science Foundation of the United States of America, and by member
companies of the Carnegie Mellon Sphinx Speech Consortium. We acknowledge
the contributions of many volunteers to the expansion and improvement of
this dictionary.

THIS SOFTWARE IS PROVIDED BY CARNEGIE MELLON UNIVERSITY ``AS IS'' AND
ANY EXPRESSED OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL CARNEGIE MELLON UNIVERSITY
NOR ITS EMPLOYEES BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
