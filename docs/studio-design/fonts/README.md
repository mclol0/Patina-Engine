# Patina Studio fonts

These are open-licence fonts shipped with Patina Studio, per `design-system.md`. They were downloaded with the owner's approval on 2026-11-30, from the official releases only. Nothing from the archives was executed; only the files below were extracted.

| File | Bytes | SHA-256 | From archive (member) |
|---|---|---|---|
| `Inter-Regular.ttf` | 411,640 | `40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82` | `Inter-4.1.zip` (`extras/ttf/Inter-Regular.ttf`) |
| `Inter-SemiBold.ttf` | 419,744 | `78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3` | `Inter-4.1.zip` (`extras/ttf/Inter-SemiBold.ttf`) |
| `OFL-Inter.txt` | 4,380 | `262481e844521b326f5ecd053e59b98c8b2da78c8ee1bdbb6e8174305e54935a` | `Inter-4.1.zip` (`LICENSE.txt`) |
| `JetBrainsMono-Regular.ttf` | 273,900 | `a0bf60ef0f83c5ed4d7a75d45838548b1f6873372dfac88f71804491898d138f` | `JetBrainsMono-2.304.zip` (`fonts/ttf/JetBrainsMono-Regular.ttf`) |
| `OFL-JetBrainsMono.txt` | 4,399 | `30f0c136e3c88e422d0791acd97238870f9054a9729bc34cf2ff0d4ed8cac4ad` | `JetBrainsMono-2.304.zip` (`OFL.txt`) |

## Sources

- **Inter v4.1 (2024-11-16)**: https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip  
  archive SHA-256 `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`
- **JetBrains Mono v2.304 (2023-01-14)**: https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip  
  archive SHA-256 `6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf`

## Licences

- Inter is licensed under the SIL Open Font License 1.1 (`OFL-Inter.txt`).
- JetBrains Mono is licensed under the SIL Open Font License 1.1 (`OFL-JetBrainsMono.txt`).

Use: load them into egui `FontDefinitions`. Inter (Regular and SemiBold) is the UI face; JetBrains Mono is the code face. The type scale is in `design-system.md`.
