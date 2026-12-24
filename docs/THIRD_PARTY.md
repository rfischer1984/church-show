# Third-party files built into Church Show

- **Noto Sans** (latin and latin-ext subsets, regular and bold) — © Google, SIL Open Font License 1.1. `src/bin/present/web/fonts/noto-sans-*.woff2`
- **Material Icons** — © Google, Apache License 2.0. `src/bin/present/web/fonts/material-icons.woff2`
- **King James Version** Bible text — public domain. `assets/bibles/kjv.json.gz`
- **WebView2Loader.dll** (Windows build only) — © Microsoft, redistributable under the Microsoft WebView2 SDK license; shipped next to Church Show.exe.
- **Microsoft Edge WebView2 Evergreen Bootstrapper** (Windows Setup.exe only) — © Microsoft. Downloaded from Microsoft's official distribution link and included without alteration. It installs the shared runtime only when missing. [Microsoft distribution documentation](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution).

## whisper.cpp (Listen)

Listen turns what it hears into words with [whisper.cpp](https://github.com/ggml-org/whisper.cpp) 1.8.3 and its
ggml library, © The ggml authors, MIT license. It's built with a small C layer (`tools/listen-engine/cs_listen.c`)
into `libcs_listen.dylib` (Mac, in `Church Show.app/Contents/Frameworks`) and `cs_listen.dll` (Windows, next to
`Church Show.exe`). The speech models Church Show downloads when asked are OpenAI's Whisper models (MIT license),
converted by the whisper.cpp project.

## libmpv and FFmpeg

Church Show plays the videos and audio the system player can't open (MKV, WebM, AVI, WMV, MPEG, OGG) with
[mpv](https://mpv.io)'s libmpv, which is built on [FFmpeg](https://ffmpeg.org). Both are licensed under the
GNU Lesser General Public License, version 2.1 or later ([text](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html)).
They're shipped unmodified as separate libraries that Church Show loads at run time, so you can replace them
with your own build: on a Mac, the `.dylib` files in `Church Show.app/Contents/Frameworks`; on Windows,
`libmpv-2.dll` next to `Church Show.exe`.

- Mac: libmpv 0.36 with FFmpeg 6.0 and the libraries they use (libass, dav1d, FreeType, HarfBuzz, FriBidi,
  uchardet, libxml2, libpng, Mbed TLS), from the
  [media-kit/libmpv-darwin-build](https://github.com/media-kit/libmpv-darwin-build) release v0.7.3
  (`macos-arm64-video-full`, and `macos-amd64-video-full` for Intel Macs). Source and build scripts are in that project.
- Windows: libmpv from mpv's development branch (commit afd386480c, built 2026-12-10), LGPL build, from
  [zhongfly/mpv-winbuild](https://github.com/zhongfly/mpv-winbuild) (based on
  [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake)). Source and build scripts
  are in those projects; mpv's own source is at [github.com/mpv-player/mpv](https://github.com/mpv-player/mpv).

## League Spartan

The native workspace bundles the regular and bold fonts from the [League Spartan project](https://github.com/theleagueof/league-spartan).

```text
Copyright 2020 The League Spartan Project Authors (https://github.com/theleagueof/league-spartan)

This Font Software is licensed under the SIL Open Font License, Version 1.1.
This license is copied below, and is also available with a FAQ at:
https://scripts.sil.org/OFL


-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded, 
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```
