# Diktant

## Dictation quality

- Let the editing model interpret speech, including self-corrections, false starts, punctuation, and switches between languages. Improve the general instructions, model choice, or recognition quality when it fails.
- Do not add code, regular expressions, word lists, or prompt exceptions that recognize particular dictations and construct their intended answers. Keep examples in regression tests. Anonymize personal details.
- Use deterministic code for mechanical formatting, user-defined dictionary entries, general validation, timing, and fallback. Checks may reject unsupported changes, but must never invent a correction. Keep the original available.
- Evaluate changes on new wording and unrelated topics in both Russian and English. Include cases that should remain unchanged. Report successful corrections separately from unchanged replies, rejections, and timeouts. Keep the one-second target from Stop in view.

## Configuration

- Expose a setting only when users need to make a meaningful choice. Keep implementation details internal.
- Ask the user for approval before hiding or removing an existing configuration option. Explain what will change and what happens to saved preferences.
