# React evidence experience · review candidate 04 — the functional demo

Candidate 04 changes what the experience *is*: the primary surface is now a
**working replay of the preserved live run**, and the recording shows a
visible pointer operating it — Run, the approval decision, a source excerpt,
and verification — rather than touring a report. Candidates 01, 02, and 03
remain preserved byte-for-byte beside this set; the capture script refuses to
run into an existing directory.

## What the demo is (and honestly is not)

The page replays run `run-20260817-182340` from the checked-in evidence:
every value, field name, fingerprint, timestamp, and duration is read from
the imported run JSON. The interface labels it exactly that way — “Replay
verified live run”, “replay · compressed clock”, and “No new Bright Data
call is made by this page.” The replay clock is compressed; the measured
live durations (2.6 s collect, 175.6 s heal, 1.9 s approve, 2.7 s
re-collect, 180.1 s recovery) are printed beside every step and spoken in
the narration as receipt figures.

It is a real state machine, proven by ten dedicated browser checks: no
repair affordances exist before the run; time alone cannot pass the
approval boundary; the recorded click on **Approve repair** is what advances
it; source excerpts open only after the repaired record returns; explicit
verification lands at 14/14; reset returns to idle; the gate is keyboard
operable with managed focus; reduced motion stays fully usable; and the
finished replay leaves zero horizontal overflow on desktop and mobile.

## The recording

`narrated-demo-1440x900.mp4` (H.264 + AAC 48 kHz stereo, **75.2 s**, clean
full decode) — a Playwright-driven journey on the narration beat clock, with
the actor’s pointer visualized as a dot. Every click lands on its spoken
word (Approve completes during “Approving now”; “nine of nine” lands as the
record fills; “fourteen of fourteen” lands as verification finishes). The
narration is the same established narrator voice as candidate 03
(`fish_s21_hosted`, `s2.1-pro-free`, operator reference voice and decode
profile); three takes were synthesized, all ASR-verified at 100%
authored-token coverage with zero insertions, and take 1 was selected. The
silent source recording, timing log, per-take FLACs with verified lossless
round-trips, sanitized synthesis receipt, and ASR receipts are all included.

## Preferred cut

`narrated-demo-1440x900.trim1.5s-1.15x.mp4` (**64.1 s**, H.264 1440×900 +
AAC 48 kHz stereo, clean full decode) is the preferred headline cut: the
original recording with the first 1.5 s of idle trimmed and a
pitch-preserving 1.15× speed treatment, so narration begins at ~1.0 s and
every click stays on its spoken word. The original 75.2 s MP4, WebM, silent
source, and all three Fish takes remain unchanged beside it. A convenience
MP3 of the cut's synchronized audio is included as
`narrated-demo-audio.trim1.5s-1.15x.mp3` (48 kHz stereo, 64.0 s) — a
derivative only; the lossless FLAC takes stay authoritative. Byte-identical
copies of the preferred cut, a poster still, and sentence captions are
served locally by the app from `apps/evidence-experience/public/media/`
(see `sourcemender-functional-walkthrough-64s.provenance.json` there).

| Artifact | SHA-256 |
|---|---|
| `narrated-demo-1440x900.trim1.5s-1.15x.mp4` (preferred) | `566b3ea71cdc2f27f9f68430d0b08a18011acbc9f3d5bf81abe6c91620ae010f` |
| `narrated-demo-audio.trim1.5s-1.15x.mp3` (derivative) | `723da8a71d6e240e3b3e0535611be1570964cfea84715d07eb4a96801aded4de` |
| `narrated-demo-1440x900.mp4` | `0f9ca13947d8e89b94a06db5b391aa3c179b54a5bd8c0eb9faf522e824b8ae06` |
| `narrated-demo-1440x900.webm` | `27923096755760dd58665c6cd50c509c6884851ef7986906730e9218ee78595c` |
| `walkthrough-silent-1440x900.webm` | `17c2b90484033833225b99ed6324abf659654e53f73331472d5b7372775fd710` |
| `narration/take1.flac` (selected) | `294d5eee6c3b1f418561702b3d744ef960fde5ea5d5a35b48550aa4d6994625e` |
| `narration/take2.flac` (preserved) | `0e36f61011c816f139a237c8edf23284d45233f3f1cc751900ba8a192e8b0d2e` |
| `narration/take3.flac` (preserved) | `47679f85b6fb25068e47e4148173d5fb2b7d3e89f585b78144e795d742a0b69a` |
| `narration/script.txt` | `8e69226fc14d994f47ff3005ace2f11abbf561678566d8b8bc5e3fae9d04f22a` |
| `01-desktop-idle.png` | `ac61cad09150036ba18c27d1cc28fa9f929d6e0c206858e5a7a8287247accf13` |
| `02-desktop-rejected.png` | `187c854f833df65a8d9b7f8735c7f73c8a69fad63e162daa5525d46b0f51fbb6` |
| `03-desktop-approval-gate.png` | `091978fc450aa1da4aaad5b51683753dc83ed64c0127b494800ee34952fe98fd` |
| `04-desktop-accepted.png` | `3fc661cb2bddfd11f17777b39fccdea8a47695efe83480ae91f727958f6dc61a` |
| `05-desktop-verified.png` | `0284c3799f0b77b24cc07ed8905d598f9333da4631dd91cae3ed0c9da9f65449` |
| `06-mobile-idle.png` | `cbaf10ef6ea58cf11d5d638fe13bb06a37e8b058c357eb22043ff14d8bff5489` |
| `07-mobile-approval-gate.png` | `d93c864daa1e6367ddffd1a00a4cc3e2af7ec7337b9778e3604a27e9b345c8d8` |
| `08-mobile-verified.png` | `a67a19264c1619fc1b11656923f1229f4f879e46cb57ba0ca16234e3ecfdefab` |

`media-receipt.json` carries ffprobe stream shapes, durations, full-decode
results, the measured 2.656 s narration offset (confirmed by silencedetect),
and hashes for every file above.

## Verification state at capture

Production build clean, dependency audit clean at the high level, and the
full Playwright suite green with no stale server: 52 checks across desktop
and mobile projects (51 passed + 1 intentional desktop-only skip), including
the ten demo state-machine checks. The prior report-tour sections (story,
field diff, chronology, roles, verification, proof trail, claim limits)
remain available below the demo as inspection material.
