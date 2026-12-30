# UI languages

`en.json` is the source. Every other file has the same key structure; a key
missing from a translation falls back to English.

| File | Language | Origin |
|------|----------|--------|
| `en.json` | English | source |
| `nl.json` | Nederlands | written by hand |
| `ru.json` | Русский | contributed, partial |
| `de.json` | Deutsch | AI-generated |
| `es.json` | Español | AI-generated |
| `fr.json` | Français | AI-generated |
| `pt.json` | Português (Brasil) | AI-generated |
| `pl.json` | Polski | AI-generated |
| `zh.json` | 中文 | AI-generated |
| `ja.json` | 日本語 | AI-generated |

The AI-generated files were produced by machine translation from `en.json` and
have not been reviewed by a native speaker. They are a starting point for
corrections, not finished translations. When the English text changes, the
translated keys are not updated automatically and fall back to English only if
the key is removed.

To add a language, add `<code>.json` here, then register it in `index.ts`
(`LANGS`, the import and the `resources` map), in `Settings.tsx` (the language
picker) and in the launcher-language filter in `crates/core/src/session.rs`.
