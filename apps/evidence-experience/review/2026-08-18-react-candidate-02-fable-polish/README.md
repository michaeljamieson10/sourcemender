# React evidence experience · review candidate 02 — Fable polish

Captured from the production Vite build at 1440×1000/1440×900 and 390×844 by
`scripts/capture-review-02.mjs`. This candidate sits beside — and never
touches — the preserved baseline set in `review/2026-08-18-react-candidate-01/`.

The walkthrough is a **real recorded Playwright interaction journey** (hero →
stage tabs by click and arrow key → measured chronology → field filter →
excerpt paging by keyboard → verification filter → expand all → proof trail →
claim limits), not an animated still.

| File | Purpose | SHA-256 |
|---|---|---|
| `01-desktop-hero.png` | Hero with derived 180.1 s recovery figure and section nav | `6b964650ca745e73f0c020072450051a66bec3da0faecf7b81a471b8d69d9247` |
| `02-desktop-chronology.png` | New receipt-scale chronology (“Where the 180.1 seconds went”) | `131241a09aab79ff0baac8f6420599653823d460ab23b7bcc9cb6421b2fae9ec` |
| `03-desktop-play-mode.png` | Auto-play with the per-stage progress fill | `884f68449d0323e6e5d3597617e8e716ce4007cfdf59b9171dd1152fdbf2508d` |
| `04-desktop-drawer-paging.png` | Evidence drawer paging (“excerpt 2 of 6”) | `ffca997bc0ecf36c000ff35f47dfcebebe48a00c4298f024231d708afd3fe266` |
| `05-desktop-proof-trail.png` | New “bytes behind this page” provenance trail | `d3446bafd52cfc5d4930e71192607da8140269f50232ad5e6fec434463cde000` |
| `06-mobile-hero.png` | 390 px hero with run id retained in the header | `762a58dd7e084999f435004e87525a2724e0186395e559ba5f6ccaac54dd5e92` |
| `07-mobile-chronology.png` | 390 px chronology stack | `cb8f59aa7998ac2b607dfdcef0bd6195ecf56fbcd8bcc8997e9a5fd5fd72b313` |
| `08-mobile-drawer-sheet.png` | Mobile bottom-sheet drawer with grab handle and paging | `e3af9ca9be8ffba369c28d542865badd14c5492a8f39e8f0242ce71f1ce64c05` |
| `walkthrough-1440x900.mp4` | Recorded interaction walkthrough (H.264, 39.6 s) | `4b221d6325426bb0257ce61d4d235ad98f17365e04424792cc594c1bf2d7d98f` |
| `walkthrough-1440x900.webm` | Playwright’s original recording of the same journey | `07d7150f9634ca371b09680e5e1f4c57abd02781497164167f6a9c277f251a5e` |

Visual review passed: no clipping or overlap at either viewport, the drawer’s
bottom-sheet variant keeps its focus trap and paging, the chronology bar keeps
the heal span dominant with legible slivers, and the header nav highlights the
section in view throughout the walkthrough. Automated coverage: 30 Playwright
tests (15 scenarios × desktop/mobile, one desktop-only nav scenario skipped on
mobile) including the document-level horizontal-overflow gate on both
viewports.
