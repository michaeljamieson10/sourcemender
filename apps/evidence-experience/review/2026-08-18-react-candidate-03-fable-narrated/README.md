# React evidence experience · review candidate 03 — narrated finishing pass

This candidate pairs a restrained UI refinement pass with the first **narrated**
walkthrough. Candidates 01 and 02 remain preserved byte-for-byte beside it;
nothing here overwrites or replaces them, and the capture script refuses to run
into an existing directory.

## What changed since candidate 02

- The chronology heading renders its measured figure as a spaced, green,
  tabular span — "180.1 seconds" can no longer read as glued together.
- A legibility pass raised thirty-plus micro-copy sizes and lifted the dim
  secondary ink from ~4.4:1 to ~5.6:1 contrast (same hue): hero proof-window
  captions, stage-rail eyebrows/titles/timestamps, stage-panel details,
  chronology legend, drawer copy, field keys/values, and the proof trail.
- The proof trail relaxed into two wider columns with taller rows and
  16-character hash prefixes.
- Disabled controls (drawer paging, stage Previous/Next) hold a readable
  0.55–0.6 opacity floor while staying properly disabled to assistive tech.
- The walkthrough now has a **voiceover in the established narrator voice**,
  generated with the typed Fish Audio S2.1 hosted service
  (`fish_s21_hosted`, model `s2.1-pro-free`, the operator's existing
  reference voice and decode profile). Three takes were synthesized and
  ASR-verified word-by-word; take 1 was selected at 100% authored-token
  coverage with zero insertions. See `narration/synthesis-receipt.json`
  and `narration/asr/`.

## How the narrated walkthrough was made

The browser journey is driven by Playwright on an absolute beat clock
(`scripts/capture-review-03.mjs` + `timing.json`): every click, keyboard
step, and scroll is scheduled at the moment its narration sentence begins,
recorded silent, then muxed with the selected take at the measured offset
(narration starts 3.23 s into the video; head trim 0.108 s). Spot frames at
five sentence anchors confirm the picture matches the words. The story the
narration tells is exactly the page's own: SourceMender detects, names,
bounds, and verifies; Bright Data is the retrieval layer whose rebuilt
collector re-ran against the live page and returned source excerpts; a
person approved before anything was applied.

## Review

Play `narrated-walkthrough-1440x900.mp4` (H.264 + AAC, 104.2 s). The WebM
variant carries the same picture with Opus audio. `media-receipt.json`
holds ffprobe stream shapes, full-decode results, and SHA-256 hashes for
every file; `walkthrough-silent-1440x900.webm` is the unmixed source
recording.

| Artifact | SHA-256 |
|---|---|
| `narrated-walkthrough-1440x900.mp4` | `7181dbb4887e1431136b6f6fbf0257057847a4fb1e324560978d560188bdc570` |
| `narrated-walkthrough-1440x900.webm` | `6302d55444e2a6cf5c89e83673acbe6091be3a416693c24912904a41545a1f6a` |
| `walkthrough-silent-1440x900.webm` | `a386e6ef2cf243b8868d2de018e46ff5b33f97ac1b781c5ad736aadad4d31c01` |
| `narration/take1.flac` (selected, lossless) | `b349051d93bdd512277dd54a56a84b56095416daecf35101fe92f3a675837367` |
| `narration/take2.flac` (preserved) | `36aa19cdd11eedd67287e0830db6b9350964fd5cf266790f47dff40b479c1000` |
| `narration/take3.flac` (preserved) | `3ee12f3b294580c6c6a8cf8e25baabe196a241088f2727d5a08b04a89358dc11` |
| `narration/script.txt` | `c0d1ac5e7b0659853e4e977260876d69f098285e60618ac6f233ea2aa02f2ea4` |
| `01-desktop-hero.png` | `d3a4a06ef300c09fb5cc180436245a16eeb0e1a7fb2b0eb97bc9987fe5fe827e` |
| `02-desktop-chronology.png` | `cb7b561269dafa6415605af47a84f78811f5c00d5269f031c8a6d7fde3de5f2d` |
| `03-desktop-stage-rail.png` | `f24745cbbf295dc3826199084ade1e067174e324d067e27f71d1160da1812822` |
| `04-desktop-drawer-paging.png` | `6a64ff375403f7204440ac933f1cfa3897c1364fdf2e79586908993cb642225a` |
| `05-desktop-proof-trail.png` | `94e26e96274890b2c869097fab6eb77563d8be5924bba51da42e4e5dbb164e0b` |
| `06-mobile-hero.png` | `855dcb26d84d0c1f93e9ff4a6df17609c405f6266134163bdfa85dd8ce19a974` |
| `07-mobile-chronology.png` | `cc9054d515fabf06e22aaaf9a6681358cb26f8b34f84ee46428149601696a730` |
| `08-mobile-drawer-sheet.png` | `e0641cfbd904ac995d3f4701ac1e788d09a876e8a13f90a36d599f80459256b2` |

Verification state at capture: 32 Playwright checks across desktop and
mobile projects (31 passed + 1 intentional desktop-only skip), production
build clean, dependency audit clean at the high level, document-level
horizontal overflow zero at both viewports, and the narrated MP4 confirmed
to contain both an H.264 video stream and an AAC audio stream with a clean
full decode.
