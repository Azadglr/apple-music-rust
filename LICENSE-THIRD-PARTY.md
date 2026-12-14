# Vendored code

## Temari — `crates/am-fairplay`

- Upstream: https://github.com/WorldObservationLog/Temari
- License: MIT (full text in `crates/am-fairplay/LICENSE-temari`)
- What was taken: the whole library, minus the C ABI module, which we do not need.
- What was changed: crate name, module visibility, a typed error for template parsing,
  a base64 encoder for tests, and `Debug` derives.

## Preshare context — `assets/prefetch_template.json`

Captured from the wrapper key service; content-independent FairPlay preshare context.
It is data, not code, and is redistributed as part of the build.

## References (no code copied)

| Project | License | Used for |
|---|---|---|
| AppleMusicDecrypt | AGPL-3.0 | architecture, manifest grammar, protocol details |
| Sidra | Blue Oak 1.0.0 | UX and desktop behaviour |

The licence text of AppleMusicDecrypt is kept in `docs/APPLEMUSICDECRYPT-LICENSE.txt`
for reference even though no source was copied.
